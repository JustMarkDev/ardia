#!/usr/bin/env python3
import ctypes.util
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.dont_write_bytecode = True
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import elf_fixture
import package
import publish_engine
import runtime_files

WAYLAND = runtime_files.SHARED_WAYLAND
ABI = runtime_files.SHARED_WAYLAND_ABI
CHROME_NEEDS = ('libc.so.6', 'libglib-2.0.so.0', WAYLAND)


def chrome(needed=CHROME_NEEDS, runpath='$ORIGIN', rpath=None):
    return elf_fixture.elf_linking(needed=needed, runpath=runpath, rpath=rpath, imports=('wl_display_connect',)) + package.HAND_OFF_MARKER


def shared_wayland(soname=WAYLAND, exports=ABI, hidden=(), glibc=('GLIBC_2.2.5', 'GLIBC_2.28'), weak=()):
    return elf_fixture.elf_linking(needed=('libc.so.6',), soname=soname, exports=exports + ('wl_display_disconnect',), hidden=hidden, glibc=glibc, weak=weak)


def engine(directory, chrome_bytes=None, wayland_bytes=None):
    directory.mkdir(parents=True, exist_ok=True)
    for name in runtime_files.REQUIRED:
        if name == 'locales':
            (directory / name).mkdir(exist_ok=True)
            (directory / name / 'en-US.pak').write_bytes(b'locale')
        else:
            (directory / name).write_bytes(b'runtime')
    if chrome_bytes is not None:
        (directory / 'chrome').write_bytes(chrome_bytes)
    (directory / 'chrome').chmod(0o755)
    if wayland_bytes is not None:
        (directory / WAYLAND).write_bytes(wayland_bytes)
    return directory


def write_manifest(directory, key):
    manifest = {
        'format': runtime_files.MANIFEST_FORMAT,
        'engine_key': key,
        'target_os': runtime_files.TARGET_OS,
        'target_cpu': runtime_files.TARGET_CPU,
        'chrome_sha256': runtime_files.sha256_of(directory / 'chrome'),
    }
    (directory / 'manifest.json').write_text(json.dumps(manifest))


class SharedWaylandContractTests(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.scratch.name)

    def tearDown(self):
        self.scratch.cleanup()

    def problems(self, chrome_bytes, wayland_bytes=None):
        directory = engine(self.root / f'engine-{len(list(self.root.iterdir()))}', chrome_bytes, wayland_bytes)
        return runtime_files.shared_wayland_problems(directory), directory

    def test_the_elf_reader_finds_needed_libraries_soname_search_path_and_exports(self):
        path = self.root / 'lib.so'
        path.write_bytes(elf_fixture.elf_linking(needed=('libc.so.6', WAYLAND), soname='libx.so.1', runpath='$ORIGIN:/opt/x', rpath='/old',
                                                 exports=('visible',), hidden=('secret',), imports=('borrowed',), weak=('maybe',)))
        facts = runtime_files.linking(path)
        self.assertEqual(facts.needed, ['libc.so.6', WAYLAND])
        self.assertEqual(facts.soname, 'libx.so.1')
        self.assertEqual(facts.runpath, ['$ORIGIN', '/opt/x'])
        self.assertEqual(facts.rpath, ['/old'])
        self.assertEqual(facts.exports, {'visible', 'maybe'})

    def test_an_engine_with_neither_the_library_nor_the_need_stays_valid(self):
        problems, directory = self.problems(chrome(needed=('libc.so.6',), runpath=None))
        self.assertEqual(problems, [])
        self.assertIn('chrome', runtime_files.select(directory))
        self.assertEqual(self.problems(None)[0], [])

    def test_a_complete_shared_libwayland_is_required_and_shipped(self):
        problems, directory = self.problems(chrome(), shared_wayland())
        self.assertEqual(problems, [])
        self.assertIn(WAYLAND, runtime_files.select(directory))
        for search in ('$ORIGIN/', '${ORIGIN}', '$ORIGIN:/opt/elsewhere', '$ORIGIN/.', '${ORIGIN}/./:/usr/lib', '$ORIGIN/.:$ORIGIN'):
            with self.subTest(search):
                self.assertEqual(self.problems(chrome(runpath=search), shared_wayland())[0], [])
        self.assertEqual(self.problems(chrome(runpath=None, rpath='$ORIGIN'), shared_wayland())[0], [])
        self.assertEqual(self.problems(chrome(runpath='$ORIGIN', rpath='/usr/lib'), shared_wayland())[0], [])

    def test_chrome_that_needs_the_library_refuses_an_engine_without_it(self):
        problems, directory = self.problems(chrome())
        self.assertEqual(len(problems), 1)
        self.assertRegex(problems[0], 'chrome needs libwayland-client.so.0, which is missing, so Ardia could not start even on X11')
        with self.assertRaisesRegex(ValueError, 'breaks the shared libwayland contract: chrome needs libwayland-client.so.0, which is missing'):
            runtime_files.select(directory)
        self.assertIn('which is missing', ' '.join(runtime_files.runtime_problems(directory)))

    def test_chrome_must_find_the_library_beside_itself(self):
        for runpath, rpath in ((None, None), ('/usr/lib', None), ('$ORIGIN/../lib', None), (None, '/usr/lib'), ('/usr/lib', '$ORIGIN'),
                               ('/usr/lib/x86_64-linux-gnu:$ORIGIN', None), ('/opt/elsewhere:${ORIGIN}', None), (':$ORIGIN', None),
                               ('$ORIGIN/../lib:$ORIGIN', None), (None, '/usr/lib:$ORIGIN'), ('/usr/lib:$ORIGIN', '$ORIGIN')):
            with self.subTest(runpath=runpath, rpath=rpath):
                problems, _ = self.problems(chrome(runpath=runpath, rpath=rpath), shared_wayland())
                self.assertEqual(len(problems), 1, problems)
                self.assertRegex(problems[0], r'its RUNPATH/RPATH \(.*\) does not search \$ORIGIN first, so it would load the system libwayland')

    def test_the_library_must_carry_the_soname(self):
        for soname in (None, 'libwayland-client.so', 'libwayland-client.so.1'):
            with self.subTest(soname):
                problems, _ = self.problems(chrome(), shared_wayland(soname=soname))
                self.assertEqual(problems, [f'{WAYLAND} has the SONAME {soname!r}, not {WAYLAND!r}'])

    def test_the_library_must_export_the_client_abi_the_app_needs(self):
        for missing in ABI:
            with self.subTest(missing):
                kept = tuple(name for name in ABI if name != missing)
                problems, _ = self.problems(chrome(), shared_wayland(exports=kept, hidden=(missing,)))
                self.assertEqual(problems, [f'{WAYLAND} does not export {missing}, which the GPUI app needs'])
        problems, _ = self.problems(chrome(), shared_wayland(exports=(), weak=ABI))
        self.assertEqual(problems, [])

    def test_the_library_keeps_to_the_glibc_baseline(self):
        problems, _ = self.problems(chrome(), shared_wayland(glibc=('GLIBC_2.2.5', 'GLIBC_2.34')))
        self.assertEqual(len(problems), 1)
        self.assertRegex(problems[0], r'needs glibc 2\.34, newer than the 2\.28 .*Debian sysroot')
        problems, _ = self.problems(chrome(), shared_wayland(glibc=('GLIBC_ABI_DT_RELR',)))
        self.assertRegex(problems[0], 'needs GLIBC_ABI_DT_RELR, which glibc 2.28 does not provide')

    def test_a_library_chrome_does_not_link_is_refused(self):
        problems, _ = self.problems(chrome(needed=('libc.so.6',)), shared_wayland())
        self.assertEqual(problems, [f'{WAYLAND} ships, but chrome does not link it, so pages and the app would each load their own libwayland'])
        problems, _ = self.problems(None, shared_wayland())
        self.assertEqual(problems, [f'{WAYLAND} ships beside a chrome that is not an ELF file'])

    def test_malformed_elf_files_are_reported_not_crashed_on(self):
        cut = chrome()[:-40]
        problems, _ = self.problems(cut, shared_wayland())
        self.assertRegex(problems[0], 'malformed ELF dynamic section')
        problems, _ = self.problems(chrome(), b'\x7fELF' + bytes(10))
        self.assertRegex(problems[-1], 'not a 64-bit little-endian ELF file')

    def test_packaging_refuses_an_engine_that_breaks_the_contract_before_writing_anything(self):
        directory = engine(self.root / 'engine', chrome())
        app_lib = self.root / 'libardia_app_host.so'
        app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
        destination = self.root / 'Ardia.tar.xz'
        with self.assertRaisesRegex(ValueError, 'chrome needs libwayland-client.so.0, which is missing'):
            package.package(directory, app_lib, destination)
        self.assertFalse(destination.exists())
        (directory / WAYLAND).write_bytes(shared_wayland(hidden=('wl_proxy_set_tag',), exports=tuple(name for name in ABI if name != 'wl_proxy_set_tag')))
        with self.assertRaisesRegex(ValueError, 'does not export wl_proxy_set_tag'):
            package.package(directory, app_lib, destination)

    def test_packaging_ships_the_shared_libwayland_when_chrome_needs_it(self):
        import tarfile
        directory = engine(self.root / 'engine', chrome(), shared_wayland())
        app_lib = self.root / 'libardia_app_host.so'
        app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
        archive = package.package(directory, app_lib, self.root / 'Ardia.tar.xz')
        with tarfile.open(archive) as packed:
            self.assertIn(f'ardia/lib/ardia/{WAYLAND}', packed.getnames())

    def test_publishing_checks_the_stripped_engine_it_archives(self):
        out = engine(self.root / 'out', chrome(), shared_wayland())
        (out / 'args.gn').write_text('is_debug = false\ntarget_cpu = "x64"\n')
        stripped = shared_wayland(exports=(), hidden=ABI)
        stage_calls = []

        def stage(out_dir, source, stage_dir, cpu):
            stage_calls.append(stage_dir)
            publish_engine.stage_from_out(out_dir, source, stage_dir, cpu)
            return {'chromium_version': '1.2.3.4', 'args_gn_sha256': '0' * 64, 'built_at': '2026-01-01T00:00:00Z'}

        def strip(engine_dir, tools):
            (engine_dir / WAYLAND).write_bytes(stripped)

        with mock.patch.object(publish_engine, 'engine_identity', return_value=('a' * 40, None)), \
                mock.patch.object(publish_engine, 'require_binutils'), \
                mock.patch.object(publish_engine, 'chromium_version', return_value='1.2.3.4'), \
                mock.patch.object(publish_engine, 'stage_locked', side_effect=stage), \
                mock.patch.object(publish_engine, 'keep_symbols'), \
                mock.patch.object(publish_engine, 'write_archive'), \
                mock.patch.object(publish_engine, 'strip', side_effect=strip):
            with self.assertRaisesRegex(ValueError, 'does not export wl_display_connect'):
                publish_engine.publish(out, self.root, self.root / 'dest', 'owner/name', False, 'x64')
        self.assertEqual(len(stage_calls), 1)
        (out / WAYLAND).unlink()
        with mock.patch.object(publish_engine, 'engine_identity', return_value=('a' * 40, None)), \
                mock.patch.object(publish_engine, 'require_binutils'):
            with self.assertRaisesRegex(ValueError, 'which is missing'):
                publish_engine.publish(out, self.root, self.root / 'dest2', 'owner/name', False, 'x64')

    def test_publishing_overlaps_symbols_archive_with_strip(self):
        import threading

        out = engine(self.root / 'out-overlap', chrome(), shared_wayland())
        (out / 'args.gn').write_text('is_debug = false\ntarget_cpu = "x64"\n')
        symbols_started = threading.Event()
        strip_entered = threading.Event()
        overlapped = []

        def stage(out_dir, source, stage_dir, cpu):
            publish_engine.stage_from_out(out_dir, source, stage_dir, cpu)
            return {'chromium_version': '1.2.3.4', 'args_gn_sha256': '0' * 64, 'built_at': '2026-01-01T00:00:00Z'}

        def fake_write_archive(stage_dir, destination, root):
            if 'symbols' in destination.name:
                symbols_started.set()
                strip_entered.wait(timeout=5)
            destination.write_bytes(b'xz')

        def fake_strip(engine_dir, tools):
            overlapped.append(symbols_started.wait(timeout=5))
            strip_entered.set()

        with mock.patch.object(publish_engine, 'engine_identity', return_value=('a' * 40, None)), \
                mock.patch.object(publish_engine, 'require_binutils'), \
                mock.patch.object(publish_engine, 'chromium_version', return_value='1.2.3.4'), \
                mock.patch.object(publish_engine, 'stage_locked', side_effect=stage), \
                mock.patch.object(publish_engine, 'keep_symbols'), \
                mock.patch.object(publish_engine, 'build_id', return_value='deadbeef'), \
                mock.patch.object(publish_engine, 'write_archive', side_effect=fake_write_archive), \
                mock.patch.object(publish_engine, 'strip', side_effect=fake_strip), \
                mock.patch('sys.stdout', new_callable=lambda: __import__('io').StringIO()):
            publish_engine.publish(out, self.root, self.root / 'dest-overlap', 'owner/name', False, 'x64')
        self.assertEqual(overlapped, [True])

    def test_nearest_engine_is_not_rehashed_when_checking_for_an_exact_match(self):
        key = 'a' * 40
        directory = engine(self.root / key[:12], chrome(), shared_wayland())
        write_manifest(directory, key)
        table = self.root / 'prebuilt-engines-linux.tsv'
        with mock.patch.object(runtime_files, 'sha256_of', wraps=runtime_files.sha256_of) as digest:
            self.assertTrue(runtime_files.serves(directory, key, table))
            self.assertFalse(runtime_files.serves(directory, 'b' * 40, table))
            digest.assert_called_once_with(directory / 'chrome')

    def test_serves_rejects_a_cached_engine_whose_wayland_dispatch_probe_fails(self):
        key = 'a' * 40
        directory = engine(self.root / key[:12], chrome(), shared_wayland())
        write_manifest(directory, key)
        table = self.root / 'prebuilt-engines-linux.tsv'
        with mock.patch.object(runtime_files, 'dispatch_problems', return_value=[]):
            self.assertTrue(runtime_files.serves(directory, key, table))
        failure = [f'{WAYLAND} dies with SIGILL when it hands an event to a wl_proxy dispatcher']
        with mock.patch.object(runtime_files, 'dispatch_problems', return_value=failure):
            self.assertFalse(runtime_files.serves(directory, key, table))
            self.assertEqual(runtime_files.runtime_problems(directory), failure)


STUB_LIBWAYLAND = """#include <stdint.h>
struct wl_interface { const char *name; };
const struct wl_interface wl_registry_interface = { "wl_registry" };
typedef int (*dispatcher_t)(const void *, void *, uint32_t, const void *, void *);
static dispatcher_t dispatcher;
static int display;
static int registry;
void *wl_display_connect(const char *name) { return 0; }
void *wl_display_connect_to_fd(int fd) { return fd >= 0 ? &display : 0; }
void *wl_proxy_marshal_flags(void *proxy, uint32_t opcode, const void *interface, uint32_t version, uint32_t flags, ...) { return &registry; }
void wl_proxy_set_tag(void *proxy, const char *const *tag) {}
const char *const *wl_proxy_get_tag(void *proxy) { return 0; }
int wl_display_prepare_read_queue(void *display_ptr, void *queue) { return 0; }
int wl_display_dispatch_queue_pending(void *display_ptr, void *queue) { return 0; }
void *wl_display_create_queue(void *display_ptr) { return 0; }
void *wl_proxy_create_wrapper(void *proxy) { return 0; }
int wl_proxy_add_dispatcher(void *proxy, dispatcher_t given, const void *implementation, void *data) { dispatcher = given; return 0; }
int wl_display_dispatch(void *proxy) { DISPATCH }
"""
DISPATCHES = {
    'delivers': 'return dispatcher(0, &registry, 0, 0, 0) == 0 ? 1 : -1;',
    'traps': '__builtin_trap(); return 0;',
    'drops': 'return 0;',
}


class WaylandDispatchProbeTests(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.scratch.name)

    def tearDown(self):
        self.scratch.cleanup()

    def stub(self, behaviour, soname=None):
        if sys.platform != 'linux':
            self.skipTest('the stub library does not load on this machine')
        compiler = os.environ.get('CC', 'cc')
        if shutil.which(compiler) is None:
            self.skipTest(f'{compiler} is unavailable')
        source = self.root / f'{behaviour}.c'
        source.write_text(STUB_LIBWAYLAND.replace('DISPATCH', DISPATCHES[behaviour]))
        library = self.root / (f'{behaviour}-soname' if soname else behaviour) / WAYLAND
        library.parent.mkdir(exist_ok=True)
        command = [compiler, '-shared', '-fPIC', '-O1', str(source), '-o', str(library)]
        if soname:
            command.extend(['-nostdlib', '-fno-stack-protector', f'-Wl,-soname,{soname}'])
        subprocess.run(command, check=True, timeout=120)
        if not runtime_files.loadable_here(library):
            self.skipTest('the stub library does not load on this machine')
        return library

    def test_a_library_that_hands_the_event_to_the_dispatcher_passes(self):
        self.assertEqual(runtime_files.dispatch_problems(self.stub('delivers')), [])

    def test_a_library_that_traps_on_dispatch_names_the_signal_and_the_cfi_fix(self):
        problems = runtime_files.dispatch_problems(self.stub('traps'))
        self.assertEqual(len(problems), 1)
        self.assertRegex(problems[0], r'dies with SIG(ILL|TRAP)')
        self.assertIn('//build/config/sanitizers:cfi_icall_disable', problems[0])

    def test_a_relative_library_path_probes_that_file_not_the_systems_libwayland(self):
        trapping = self.stub('traps')
        before = os.getcwd()
        os.chdir(trapping.parent)
        try:
            problems = runtime_files.dispatch_problems(pathlib.Path(WAYLAND))
        finally:
            os.chdir(before)
        self.assertEqual(len(problems), 1)
        self.assertIn('//build/config/sanitizers:cfi_icall_disable', problems[0])

    def test_a_library_that_never_calls_the_dispatcher_is_refused(self):
        problems = runtime_files.dispatch_problems(self.stub('drops'))
        self.assertEqual(len(problems), 1)
        self.assertIn('did not hand an event to a wl_proxy dispatcher', problems[0])

    def test_the_contract_check_refuses_an_engine_whose_libwayland_traps(self):
        directory = engine(self.root / 'engine', chrome(), shared_wayland())
        shutil.copyfile(self.stub('traps'), directory / WAYLAND)
        with mock.patch.object(runtime_files, 'shared_wayland_problems', return_value=[]):
            with self.assertRaisesRegex(ValueError, 'breaks the shared libwayland contract: .*cfi_icall_disable'):
                runtime_files.check_shared_wayland(directory)

    def test_serves_and_fetch_engine_reject_a_cached_engine_whose_libwayland_traps(self):
        delivers = self.stub('delivers', soname=WAYLAND)
        traps = self.stub('traps', soname=WAYLAND)
        key = 'a' * 40
        sha = 'b' * 64
        repo = self.root / 'repo'
        scripts_dir = repo / 'scripts' / 'linux'
        scripts_dir.mkdir(parents=True)
        for name in ('fetch-engine.sh', 'runtime_files.py', 'wayland_dispatch_probe.py', 'glibc_baseline.py'):
            shutil.copy2(HERE / name, scripts_dir / name)
        key_script = repo / 'engine' / 'engine-key.sh'
        key_script.parent.mkdir(parents=True)
        key_script.write_text(f'#!/usr/bin/env bash\nif [ "${{3:-}}" = "--paths" ]; then echo engine/engine-key.sh; exit 0; fi\necho {key}\n')
        key_script.chmod(0o755)
        subprocess.run(['git', 'init', '-q'], cwd=repo, check=True)
        subprocess.run(['git', 'config', 'user.email', 'test@example.com'], cwd=repo, check=True)
        subprocess.run(['git', 'config', 'user.name', 'test'], cwd=repo, check=True)
        subprocess.run(['git', 'add', 'engine/engine-key.sh'], cwd=repo, check=True)
        subprocess.run(['git', 'commit', '-q', '-m', 'init'], cwd=repo, check=True)
        cached = engine(repo / 'apps' / 'browser' / 'build-ardiacore' / 'prebuilt-linux-x86_64' / key[:12], chrome())
        shutil.copyfile(delivers, cached / WAYLAND)
        write_manifest(cached, key)
        (cached / '.complete').write_text(f'{sha}\n')
        table = repo / 'empty.tsv'
        table.write_text('')
        self.assertTrue(runtime_files.serves(cached, key, table))
        env = {**os.environ, 'ARDIACORE_PREBUILT_LINUX_TABLE': str(table), 'ARDIACORE_PREBUILT_TABLE_URL': 'none',
               'ARDIACORE_PREBUILT_ASSETS': f'file://{self.root / "missing-assets"}'}
        ok_unlisted = subprocess.run(['bash', '-x', str(scripts_dir / 'fetch-engine.sh')], cwd=repo, env=env, capture_output=True, text=True)
        self.assertEqual(ok_unlisted.returncode, 0, ok_unlisted.stderr)
        self.assertEqual(ok_unlisted.stdout.strip(), str(cached))
        if shutil.which('flock'):
            self.assertEqual(ok_unlisted.stderr.count('runtime_files.py serves --engine'), 1)
        listed_table = repo / 'listed.tsv'
        listed_table.write_text(f'{key}\tengine-{key[:12]}\t{sha}\n')
        listed_env = {**env, 'ARDIACORE_PREBUILT_LINUX_TABLE': str(listed_table)}
        ok_listed = subprocess.run([str(scripts_dir / 'fetch-engine.sh')], cwd=repo, env=listed_env, capture_output=True, text=True)
        self.assertEqual(ok_listed.returncode, 0, ok_listed.stderr)
        self.assertEqual(ok_listed.stdout.strip(), str(cached))
        shutil.copyfile(traps, cached / WAYLAND)
        self.assertFalse(runtime_files.serves(cached, key, table))
        bad_unlisted = subprocess.run([str(scripts_dir / 'fetch-engine.sh')], cwd=repo, env=env, capture_output=True, text=True)
        self.assertNotEqual(bad_unlisted.returncode, 0)
        self.assertNotIn('using the cached Linux engine', bad_unlisted.stderr)
        bad_listed = subprocess.run([str(scripts_dir / 'fetch-engine.sh')], cwd=repo, env=listed_env, capture_output=True, text=True)
        self.assertNotEqual(bad_listed.returncode, 0)
        self.assertNotIn('using the cached Linux engine', bad_listed.stderr)

    def test_a_section_only_fixture_is_not_loaded(self):
        library = self.root / WAYLAND
        library.write_bytes(shared_wayland())
        self.assertFalse(runtime_files.loadable_here(library))
        self.assertEqual(runtime_files.dispatch_problems(library), [])

    def test_the_systems_libwayland_hands_events_to_a_dispatcher(self):
        found = ctypes.util.find_library('wayland-client')
        if not found:
            self.skipTest('no libwayland-client on this machine')
        path = None
        for candidate in ('/usr/lib/x86_64-linux-gnu', '/usr/lib/aarch64-linux-gnu', '/usr/lib64', '/usr/lib'):
            if (pathlib.Path(candidate) / found).is_file():
                path = pathlib.Path(candidate) / found
                break
        if path is None:
            self.skipTest(f'{found} is not in a standard library folder')
        self.assertEqual(runtime_files.dispatch_problems(path), [])


if __name__ == '__main__':
    unittest.main()
