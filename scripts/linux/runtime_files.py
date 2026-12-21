#!/usr/bin/env python3
import argparse
import collections
import hashlib
import json
import lzma
import mmap
import os
import pathlib
import platform
import posixpath
import re
import shutil
import signal
import stat
import struct
import subprocess
import sys
import tarfile

REQUIRED = ('chrome', 'chrome_crashpad_handler', 'icudtl.dat', 'resources.pak', 'chrome_100_percent.pak', 'chrome_200_percent.pak', 'locales', 'v8_context_snapshot.bin')
OPTIONAL = ('snapshot_blob.bin', 'libEGL.so', 'libGLESv2.so', 'libvk_swiftshader.so', 'vk_swiftshader_icd.json', 'libvulkan.so.1', 'libwayland-client.so.0', 'libqt5_shim.so', 'libqt6_shim.so', 'chrome_sandbox', 'manifest.json')
NEVER_STRIPPED = ('chrome_sandbox',)
LOCALE_BUILD_FILES = ('*.info',)
ARCHIVE_ROOT = 'ardiacore-linux-x64'
SYMBOLS_ROOT = 'ardiacore-linux-x64-symbols'
MANIFEST_FORMAT = 2
TARGET_OS = 'linux'
TARGET_CPU = 'x64'
ELF_MACHINES = {'x64': 62, 'arm64': 183}
VALID_CPUS = tuple(ELF_MACHINES)
LARGEST_PAGE_SIZES = {'x64': 0x1000, 'arm64': 0x10000}
PT_LOAD = 1
LoadSegment = collections.namedtuple('LoadSegment', 'kind offset vaddr align')
ELF_LAYOUTS = {
    1: ('HHIIIIIHHH', 'IIIIIIII', (4, 8, 9)),
    2: ('HHIQQQIHHH', 'IIQQQQQQ', (4, 8, 9)),
}
ELF_SEGMENT_FIELDS = {
    1: lambda kind, offset, vaddr, _paddr, _filesz, _memsz, _flags, align: LoadSegment(kind, offset, vaddr, align),
    2: lambda kind, _flags, offset, vaddr, _paddr, _filesz, _memsz, align: LoadSegment(kind, offset, vaddr, align),
}
ELF_BYTE_ORDERS = {1: '<', 2: '>'}
HEX40 = re.compile(r'^[0-9a-f]{40}$')
HEX64 = re.compile(r'^[0-9a-f]{64}$')
HERE = pathlib.Path(__file__).resolve().parent
SHARED_WAYLAND = 'libwayland-client.so.0'
SHARED_WAYLAND_ABI = ('wl_display_connect', 'wl_proxy_marshal_flags', 'wl_proxy_set_tag', 'wl_proxy_get_tag', 'wl_display_prepare_read_queue',
                      'wl_display_dispatch_queue_pending', 'wl_display_create_queue', 'wl_proxy_create_wrapper')
SHARED_WAYLAND_PROBE = HERE / 'wayland_dispatch_probe.py'
SHARED_WAYLAND_PROBE_SECONDS = 60
HOST_ELF_MACHINES = {'x86_64': 62, 'aarch64': 183}
SHARED_WAYLAND_GLIBC_ADVICE = 'build the engine against Chromium\'s Debian sysroot so its libwayland-client keeps to glibc 2.28'
ORIGIN_ENTRIES = ('$ORIGIN', '$ORIGIN/.')
ELF_SECTION = struct.Struct('<IIQQQQIIQQ')
DYNAMIC_ENTRY = struct.Struct('<qQ')
DYNAMIC_SYMBOL = struct.Struct('<IBBHQQ')
SHT_STRTAB = 3
SHT_DYNAMIC = 6
SHT_DYNSYM = 11
DT_NULL = 0
DT_NEEDED = 1
DT_SONAME = 14
DT_RPATH = 15
DT_RUNPATH = 29
SHN_UNDEF = 0
EXPORTED_BINDINGS = (1, 2)
EXPORTED_VISIBILITIES = (0, 3)
Linking = collections.namedtuple('Linking', 'needed soname runpath rpath exports')


class MalformedElf(ValueError):
    pass


def check_cpu(cpu):
    if cpu not in VALID_CPUS:
        raise ValueError(f'unsupported Linux CPU: {cpu}')
    return cpu


def archive_root(cpu=TARGET_CPU):
    return f'ardiacore-linux-{cpu}'


def symbols_root(cpu=TARGET_CPU):
    return f'ardiacore-linux-{cpu}-symbols'


def archive_name(key, cpu=TARGET_CPU):
    return f'ArdiaCore-{key[:12]}-linux-{cpu}.tar.xz'


def symbols_name(key, cpu=TARGET_CPU):
    return f'ArdiaCore-{key[:12]}-linux-{cpu}-symbols.tar.xz'


def release_tag(key):
    return f'engine-{key[:12]}'


def row_built_key(fields, key):
    if len(fields) < 3 or fields[0] != key:
        return None
    return fields[3] if len(fields) > 3 and fields[3] else key


def built_key(table, key):
    lines = table.read_text().splitlines() if table.is_file() else []
    for fields in (line.split('\t') for line in lines):
        if fields[0] == key:
            return row_built_key(fields, key)
    return None


def valid_tag(tag, built):
    if not re.fullmatch(r'[A-Za-z0-9._-]+', tag):
        return False
    return not tag.startswith('engine-') or tag == release_tag(built)


def fetched_built_key(directory, key):
    complete = directory / '.complete'
    if directory.name != key[:12] or not complete.is_file():
        return None
    lines = complete.read_text().split('\n')
    if len(lines) < 2 or not HEX64.match(lines[0]):
        return None
    fields = lines[1].split('\t')
    if len(fields) != 4 or fields[0] != key or fields[2] != lines[0] or not HEX40.match(fields[3]) or not valid_tag(fields[1], fields[3]):
        return None
    return fields[3]


def sha256_of(path):
    digest = hashlib.sha256()
    with path.open('rb') as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b''):
            digest.update(chunk)
    return digest.hexdigest()


def serves(directory, key, table, cpu=TARGET_CPU):
    path = directory / 'manifest.json'
    if not HEX40.match(key) or not path.is_file():
        return False
    try:
        manifest = json.loads(path.read_text())
    except (ValueError, OSError):
        return False
    if not isinstance(manifest, dict):
        return False
    expected = {'format': MANIFEST_FORMAT, 'target_os': TARGET_OS, 'target_cpu': check_cpu(cpu)}
    if any(manifest.get(name) != value for name, value in expected.items()):
        return False
    engine_key, chrome_sha256 = manifest.get('engine_key'), manifest.get('chrome_sha256')
    if not isinstance(engine_key, str) or not HEX40.match(engine_key) or not isinstance(chrome_sha256, str) or not HEX64.match(chrome_sha256):
        return False
    if engine_key != key:
        listed = built_key(table, key)
        expected_key = listed if listed is not None else fetched_built_key(directory, key)
        if expected_key != engine_key:
            return False
    return not runtime_problems(directory) and sha256_of(directory / 'chrome') == chrome_sha256


def runtime_problems(directory):
    problems = []
    for name in REQUIRED:
        path = directory / name
        if not (path.is_dir() if name == 'locales' else path.is_file()):
            problems.append(name)
    if not problems and not os.access(directory / 'chrome', os.X_OK):
        problems.append('chrome is not executable')
    if not problems:
        problems.extend(shared_wayland_contract_problems(directory))
    return problems


def _inside(start, length, total):
    if start + length > total:
        raise MalformedElf(f'{length} bytes at {start} run past the end of the file')


def _string_table(data, sections, link):
    if link >= len(sections) or sections[link][1] != SHT_STRTAB:
        raise MalformedElf(f'section {link} is not a string table')
    start, size = sections[link][4], sections[link][5]
    _inside(start, size, len(data))

    def text(offset):
        if offset >= size:
            raise MalformedElf(f'string offset {offset} is past the {size}-byte string table')
        end = data.find(b'\x00', start + offset, start + size)
        if end < 0:
            raise MalformedElf(f'the string at {offset} runs past the end of its string table')
        return data[start + offset:end].decode('utf-8', 'replace')
    return text


def _linking(data):
    shoff, = struct.unpack_from('<Q', data, 0x28)
    shentsize, shnum = struct.unpack_from('<HH', data, 0x3a)
    if shnum == 0 or shentsize < ELF_SECTION.size:
        raise MalformedElf('it has no section headers of the 64-bit size')
    _inside(shoff, shnum * shentsize, len(data))
    sections = [ELF_SECTION.unpack_from(data, shoff + index * shentsize) for index in range(shnum)]
    needed, soname, runpath, rpath, exports = [], None, [], [], set()
    for _, kind, _, _, offset, size, link, _, _, _ in sections:
        if kind == SHT_DYNAMIC:
            _inside(offset, size, len(data))
            text = _string_table(data, sections, link)
            for at in range(offset, offset + size - size % DYNAMIC_ENTRY.size, DYNAMIC_ENTRY.size):
                tag, value = DYNAMIC_ENTRY.unpack_from(data, at)
                if tag == DT_NULL:
                    break
                if tag == DT_NEEDED:
                    needed.append(text(value))
                elif tag == DT_SONAME:
                    soname = text(value)
                elif tag == DT_RUNPATH:
                    runpath.extend(text(value).split(':'))
                elif tag == DT_RPATH:
                    rpath.extend(text(value).split(':'))
        elif kind == SHT_DYNSYM:
            _inside(offset, size, len(data))
            text = _string_table(data, sections, link)
            for at in range(offset + DYNAMIC_SYMBOL.size, offset + size - size % DYNAMIC_SYMBOL.size, DYNAMIC_SYMBOL.size):
                name, info, other, shndx, _, _ = DYNAMIC_SYMBOL.unpack_from(data, at)
                if shndx != SHN_UNDEF and info >> 4 in EXPORTED_BINDINGS and other & 3 in EXPORTED_VISIBILITIES:
                    exports.add(text(name))
    return Linking(needed, soname, runpath, rpath, exports)


def linking(path):
    with path.open('rb') as handle:
        if os.fstat(handle.fileno()).st_size < 64:
            raise ValueError(f'{path} is not a 64-bit little-endian ELF file')
        with mmap.mmap(handle.fileno(), 0, access=mmap.ACCESS_READ) as data:
            if data[:4] != b'\x7fELF' or data[4] != 2 or data[5] != 1:
                raise ValueError(f'{path} is not a 64-bit little-endian ELF file')
            try:
                return _linking(data)
            except (struct.error, MalformedElf) as problem:
                raise ValueError(f'{path} has a malformed ELF dynamic section: {problem}') from problem


def search_path(facts):
    return facts.runpath or facts.rpath


def is_origin_entry(entry):
    return entry.replace('${ORIGIN}', '$ORIGIN').rstrip('/') in ORIGIN_ENTRIES


def finds_beside_itself(facts):
    entries = search_path(facts)
    return bool(entries) and is_origin_entry(entries[0])


def shared_wayland_problems(directory):
    chrome = directory / 'chrome'
    library = directory / SHARED_WAYLAND
    shipped = library.exists() or library.is_symlink()
    if not is_elf(chrome):
        return [f'{SHARED_WAYLAND} ships beside a chrome that is not an ELF file'] if shipped else []
    try:
        facts = linking(chrome)
    except ValueError as problem:
        return [str(problem)]
    if SHARED_WAYLAND not in facts.needed:
        if shipped:
            return [f'{SHARED_WAYLAND} ships, but chrome does not link it, so pages and the app would each load their own libwayland']
        return []
    problems = []
    if not finds_beside_itself(facts):
        found = ':'.join(search_path(facts)) or 'none'
        problems.append(f'chrome needs {SHARED_WAYLAND}, but its RUNPATH/RPATH ({found}) does not search $ORIGIN first, so it would load the system libwayland')
    if not library.is_file():
        problems.append(f'chrome needs {SHARED_WAYLAND}, which is missing, so Ardia could not start even on X11')
        return problems
    try:
        shared = linking(library)
    except ValueError as problem:
        return problems + [str(problem)]
    if shared.soname != SHARED_WAYLAND:
        problems.append(f'{SHARED_WAYLAND} has the SONAME {shared.soname!r}, not {SHARED_WAYLAND!r}')
    absent = [name for name in SHARED_WAYLAND_ABI if name not in shared.exports]
    if absent:
        problems.append(f'{SHARED_WAYLAND} does not export {", ".join(absent)}, which the GPUI app needs')
    if str(HERE) not in sys.path:
        sys.path.insert(0, str(HERE))
    import glibc_baseline
    try:
        glibc_baseline.check(library, advice=SHARED_WAYLAND_GLIBC_ADVICE)
    except ValueError as problem:
        problems.append(str(problem))
    return problems


def loadable_here(path):
    with path.open('rb') as handle:
        header = handle.read(64)
    if len(header) < 64 or header[:4] != b'\x7fELF' or header[4] != 2 or header[5] != 1:
        return False
    machine, = struct.unpack_from('<H', header, 18)
    program_headers, = struct.unpack_from('<H', header, 56)
    return sys.platform == 'linux' and program_headers > 0 and machine == HOST_ELF_MACHINES.get(platform.machine())


def dispatch_problems(library):
    if not library.is_file() or not loadable_here(library):
        return []
    try:
        result = subprocess.run([sys.executable, '-I', str(SHARED_WAYLAND_PROBE), str(library.resolve())], capture_output=True, text=True,
                                timeout=SHARED_WAYLAND_PROBE_SECONDS)
    except subprocess.TimeoutExpired:
        return [f'{SHARED_WAYLAND} handed no event to a wl_proxy dispatcher within {SHARED_WAYLAND_PROBE_SECONDS} s']
    if result.returncode == 0:
        return []
    if result.returncode < 0:
        name = signal.Signals(-result.returncode).name
        return [f'{SHARED_WAYLAND} dies with {name} when it hands an event to a wl_proxy dispatcher, which the GPUI app\'s wayland-backend '
                'gives every proxy: build it with //build/config/sanitizers:cfi_icall_disable']
    detail = (result.stderr or result.stdout).strip()[-300:]
    return [f'{SHARED_WAYLAND} did not hand an event to a wl_proxy dispatcher ({detail})']


def shared_wayland_contract_problems(directory):
    return shared_wayland_problems(directory) or dispatch_problems(directory / SHARED_WAYLAND)


def check_shared_wayland(directory):
    problems = shared_wayland_contract_problems(directory)
    if problems:
        raise ValueError(f'the engine in {directory} breaks the shared libwayland contract: ' + '; '.join(problems))


def missing(directory):
    return [name for name in REQUIRED if not (directory / name).exists()]


def select(directory):
    absent = missing(directory)
    if absent:
        raise ValueError(f'missing Linux build outputs in {directory}: ' + ', '.join(absent))
    if not (directory / 'locales').is_dir():
        raise ValueError(f'{directory}/locales is not a directory')
    if not os.access(directory / 'chrome', os.X_OK):
        raise ValueError('chrome is not executable')
    check_shared_wayland(directory)
    return list(REQUIRED) + [name for name in OPTIONAL if (directory / name).exists()]


def copy(source, destination):
    names = select(source)
    destination.mkdir(parents=True, exist_ok=True)
    for name in names:
        path = source / name
        if path.is_dir():
            shutil.copytree(path, destination / name, ignore=shutil.ignore_patterns(*LOCALE_BUILD_FILES))
        else:
            shutil.copy2(path, destination / name)
    return names


def is_elf(path):
    if path.is_symlink() or not path.is_file():
        return False
    with path.open('rb') as handle:
        return handle.read(4) == b'\x7fELF'


def elf_machine(path):
    with path.open('rb') as handle:
        header = handle.read(20)
    if len(header) < 20 or header[:4] != b'\x7fELF':
        return None
    return int.from_bytes(header[18:20], 'little' if header[5] == 1 else 'big')


def strippable(directory):
    return [directory / name for name in REQUIRED + OPTIONAL if name not in NEVER_STRIPPED and is_elf(directory / name)]


def elf_files(directory):
    return sorted(path for path in directory.rglob('*') if is_elf(path))


def load_segments(path):
    with path.open('rb') as handle:
        return read_load_segments(handle)


def read_load_segments(handle):
    ident = handle.read(16)
    if len(ident) < 16 or ident[:4] != b'\x7fELF' or ident[4] not in ELF_LAYOUTS or ident[5] not in ELF_BYTE_ORDERS:
        return None
    header_format, segment_format, fields = ELF_LAYOUTS[ident[4]]
    order = ELF_BYTE_ORDERS[ident[5]]
    header = handle.read(struct.calcsize(order + header_format))
    if len(header) < struct.calcsize(order + header_format):
        return None
    phoff, phentsize, phnum = (struct.unpack(order + header_format, header)[index] for index in fields)
    size = struct.calcsize(order + segment_format)
    if phnum and phentsize != size:
        return None
    handle.seek(phoff)
    table = handle.read(phnum * size)
    if len(table) < phnum * size:
        return None
    segments = (ELF_SEGMENT_FIELDS[ident[4]](*struct.unpack_from(order + segment_format, table, index * size)) for index in range(phnum))
    return [segment for segment in segments if segment.kind == PT_LOAD]


SHT_NOTE = 7
NT_GNU_BUILD_ID = 3
ELF_SECTION_LAYOUTS = {1: (0x20, 0x2e, 'IIIIIIIIII'), 2: (0x28, 0x3a, 'IIQQQQIIQQ')}


def build_id(path):
    with pathlib.Path(path).open('rb') as handle:
        ident = handle.read(16)
        if len(ident) < 16 or ident[:4] != b'\x7fELF' or ident[4] not in ELF_SECTION_LAYOUTS or ident[5] not in ELF_BYTE_ORDERS:
            return None
        table_at, sizes_at, section_format = ELF_SECTION_LAYOUTS[ident[4]]
        order = ELF_BYTE_ORDERS[ident[5]]
        offset_format = order + ('Q' if ident[4] == 2 else 'I')
        handle.seek(table_at)
        header = handle.read(struct.calcsize(offset_format))
        handle.seek(sizes_at)
        sizes = handle.read(4)
        if len(sizes) < 4 or len(header) < struct.calcsize(offset_format):
            return None
        shoff, = struct.unpack(offset_format, header)
        shentsize, shnum = struct.unpack(order + 'HH', sizes)
        if shentsize != struct.calcsize(order + section_format):
            return None
        handle.seek(shoff)
        table = handle.read(shentsize * shnum)
        if len(table) < shentsize * shnum:
            return None
        for index in range(shnum):
            fields = struct.unpack_from(order + section_format, table, index * shentsize)
            if fields[1] != SHT_NOTE:
                continue
            handle.seek(fields[4])
            found = _gnu_build_id(handle.read(fields[5]), order)
            if found:
                return found
    return None


def _gnu_build_id(notes, order):
    at = 0
    while at + 12 <= len(notes):
        name_size, desc_size, kind = struct.unpack_from(order + 'III', notes, at)
        name_at = at + 12
        desc_at = name_at + (name_size + 3 & ~3)
        end = desc_at + (desc_size + 3 & ~3)
        if desc_at + desc_size > len(notes):
            return None
        if kind == NT_GNU_BUILD_ID and notes[name_at:name_at + name_size] == b'GNU\0' and desc_size:
            return notes[desc_at:desc_at + desc_size].hex()
        at = end
    return None


def segments_problem(segments, cpu=TARGET_CPU):
    page = LARGEST_PAGE_SIZES[check_cpu(cpu)]
    if segments is None:
        return 'has no readable program headers'
    for segment in segments:
        if segment.align < page:
            return f'aligns a loadable segment to {segment.align:#x} bytes'
        if (segment.vaddr - segment.offset) % page:
            return f'maps a loadable segment at {segment.vaddr:#x} from offset {segment.offset:#x}, which differ modulo {page:#x}'
    return None


def page_size_problem(path, cpu=TARGET_CPU):
    return segments_problem(load_segments(path), cpu)


def packed_page_size_problem(packed, member, cpu=TARGET_CPU):
    if not member.isfile():
        return None
    handle = packed.extractfile(member)
    if handle.read(4) != b'\x7fELF':
        return None
    handle.seek(0)
    return segments_problem(read_load_segments(handle), cpu)


def refuse_page_size_problems(problems, cpu=TARGET_CPU):
    page = LARGEST_PAGE_SIZES[check_cpu(cpu)]
    if problems:
        raise ValueError(f'these would not load on {cpu} kernels with {page // 1024}K pages; link them with -z max-page-size={page:#x}: '
                         + '; '.join(problems))


def check_page_sizes(paths, cpu=TARGET_CPU):
    refuse_page_size_problems([f'{path} {problem}' for path in paths if (problem := page_size_problem(path, cpu))], cpu)


def check_manifest(directory, key, cpu=TARGET_CPU):
    path = directory / 'manifest.json'
    if not path.is_file():
        raise ValueError('the engine archive holds no manifest.json')
    manifest = json.loads(path.read_text())
    expected = {'format': MANIFEST_FORMAT, 'engine_key': key, 'target_os': TARGET_OS, 'target_cpu': check_cpu(cpu)}
    wrong = [f'{key} is {manifest.get(key)!r}, not {value!r}' for key, value in expected.items() if manifest.get(key) != value]
    if wrong:
        raise ValueError('the engine manifest does not match: ' + '; '.join(wrong))
    return manifest


def check_member(member, root):
    name = member.name
    parts = name.split('/')
    if name.startswith('/') or '\\' in name or '..' in parts or (parts[0] != root) or '' in parts[1:-1]:
        raise ValueError(f'unsafe archive entry {name!r}')
    if member.isdir() or member.isreg():
        return
    if member.issym() or member.islnk():
        target = member.linkname
        if target.startswith('/'):
            raise ValueError(f'archive link {name!r} points outside the engine')
        anchor = posixpath.dirname(name) if member.issym() else ''
        resolved = posixpath.normpath(posixpath.join(anchor, target))
        if resolved != root and not resolved.startswith(root + '/'):
            raise ValueError(f'archive link {name!r} points outside the engine')
        return
    raise ValueError(f'archive entry {name!r} is not a file, directory or link')


def unpack(archive, into, key, cpu=TARGET_CPU):
    root = archive_root(cpu)
    into.mkdir(parents=True, exist_ok=False)
    extract_filter = getattr(tarfile, 'data_filter', None)
    with tarfile.open(archive, 'r|xz') as packed:
        for member in packed:
            check_member(member, root)
            if extract_filter is not None:
                packed.extract(member, into, filter='data')
            else:
                member.mode &= ~(stat.S_ISUID | stat.S_ISGID)
                packed.extract(member, into)
    engine = into / root
    if not engine.is_dir():
        raise ValueError(f'the engine archive holds no {root}/ directory')
    check_manifest(engine, key, cpu)
    select(engine)
    return engine


def main():
    parser = argparse.ArgumentParser(description='Selects, copies and checks the Chromium runtime files Ardia ships on Linux.')
    commands = parser.add_subparsers(dest='command', required=True)
    listing = commands.add_parser('list', help='print the runtime files present in a Chromium out dir or engine dir')
    listing.add_argument('directory', type=pathlib.Path)
    copying = commands.add_parser('copy', help='copy the runtime files of a Chromium out dir or engine dir')
    copying.add_argument('source', type=pathlib.Path)
    copying.add_argument('destination', type=pathlib.Path)
    unpacking = commands.add_parser('unpack', help='safely unpack and check an engine archive')
    unpacking.add_argument('--archive', type=pathlib.Path, required=True)
    unpacking.add_argument('--into', type=pathlib.Path, required=True)
    unpacking.add_argument('--key', required=True)
    serving = commands.add_parser('serves', help='exit 0 when an engine dir is the published engine of an engine key: its manifest names the key, or the key\'s table row names the manifest\'s key as the one it was built under')
    serving.add_argument('--engine', type=pathlib.Path, required=True)
    serving.add_argument('--key', required=True)
    serving.add_argument('--table', type=pathlib.Path)
    for command in (serving, unpacking):
        command.add_argument('--cpu', choices=VALID_CPUS, default=TARGET_CPU)
    args = parser.parse_args()
    try:
        if args.command == 'list':
            print('\n'.join(select(args.directory)))
        elif args.command == 'copy':
            copy(args.source, args.destination)
        elif args.command == 'serves':
            name = 'prebuilt-engines-linux-arm64.tsv' if args.cpu == 'arm64' else 'prebuilt-engines-linux.tsv'
            default_table = HERE.parents[1] / 'packages' / 'ardiacore' / name
            table = args.table or pathlib.Path(os.environ.get('ARDIACORE_PREBUILT_LINUX_TABLE') or default_table)
            sys.exit(0 if serves(args.engine, args.key, table, args.cpu) else 1)
        else:
            print(unpack(args.archive, args.into, args.key, args.cpu))
    except (ValueError, OSError, tarfile.TarError, lzma.LZMAError, EOFError, json.JSONDecodeError) as error:
        print(f'runtime_files.py: {error}', file=sys.stderr)
        sys.exit(1)


if __name__ == '__main__':
    main()
