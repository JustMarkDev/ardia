import argparse
import gzip
import hashlib
import io
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ElementTree

PREFIXES = {'x64': 'ardia-rpm-repodata-', 'arm64': 'ardia-rpm-arm64-repodata-'}
ARCHES = {'x64': 'x86_64', 'arm64': 'aarch64'}
NAME = re.compile(r'[0-9A-Za-z][0-9A-Za-z._-]{0,127}')
VERSION = re.compile(r'[0-9]+\.[0-9]+\.[0-9]+(-[a-z]+\.[0-9]+)?')
RELEASES = 'https://github.com/ardia-browser/ardia/releases/download/'
REPO = '{http://linux.duke.edu/metadata/repo}'
COMMON = '{http://linux.duke.edu/metadata/common}'
XML_BASE = '{http://www.w3.org/XML/1998/namespace}base'
REQUIRED = ('primary', 'filelists', 'other')
MAX_BYTES = 64 * 1024 * 1024


class Refused(Exception):
    pass


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def read(path):
    if path.is_symlink() or not path.is_file():
        raise Refused(f'there is no {path.name}')
    if path.stat().st_size > MAX_BYTES:
        raise Refused(f'{path.name} is over {MAX_BYTES} bytes')
    return path.read_bytes()


def unpacked(name, data):
    if not name.endswith('.gz'):
        raise Refused(f'{name} is not gzip metadata')
    with gzip.GzipFile(fileobj=io.BytesIO(data)) as packed:
        content = packed.read(MAX_BYTES + 1)
    if len(content) > MAX_BYTES:
        raise Refused(f'{name} unpacks to over {MAX_BYTES} bytes')
    return content


def parsed(name, data):
    try:
        return ElementTree.fromstring(data)
    except ElementTree.ParseError as error:
        raise Refused(f'{name} is not XML: {error}') from None


def checked(element, kind, data, name):
    checksum = element.find(f'{REPO}{kind}')
    if checksum is None:
        return
    if checksum.get('type') != 'sha256':
        raise Refused(f'repomd.xml gives {name} a {checksum.get("type")} {kind}, not sha256')
    if (checksum.text or '').strip() != sha256(data):
        raise Refused(f'{name} does not match the {kind} repomd.xml lists for it')


def check(folder, version=None, digest=None, cpu='x64'):
    repomd_name = f'{PREFIXES[cpu]}repomd.xml'
    repomd = parsed('repomd.xml', read(folder / repomd_name))
    read(folder / f'{repomd_name}.asc')
    files = [repomd_name, f'{repomd_name}.asc']
    metadata = {}
    for data in repomd.findall(f'{REPO}data'):
        kind = data.get('type')
        location = data.find(f'{REPO}location')
        href = location.get('href', '') if location is not None else ''
        match = re.fullmatch(r'repodata/(.+)', href)
        if not match or not NAME.fullmatch(match[1]) or match[1] in ('repomd.xml', 'repomd.xml.asc'):
            raise Refused(f'repomd.xml lists {href!r}, outside the names https://ardia.dev/rpm/stable/repodata/ redirects')
        if kind in metadata:
            raise Refused(f'repomd.xml lists {kind} twice')
        name = f'{PREFIXES[cpu]}{match[1]}'
        content = read(folder / name)
        checked(data, 'checksum', content, name)
        if data.find(f'{REPO}checksum') is None:
            raise Refused(f'repomd.xml lists {name} without a checksum')
        size = data.find(f'{REPO}size')
        if size is not None and (size.text or '').strip() != str(len(content)):
            raise Refused(f'{name} is not the size repomd.xml lists')
        if kind in REQUIRED:
            content = unpacked(name, content)
            checked(data, 'open-checksum', content, name)
        metadata[kind] = content
        files.append(name)
    missing = [kind for kind in REQUIRED if kind not in metadata]
    if missing:
        raise Refused('repomd.xml lists no ' + ', '.join(missing) + ' metadata')
    packages = parsed('primary.xml', metadata['primary']).findall(f'{COMMON}package')
    if len(packages) != 1:
        raise Refused(f'the primary metadata lists {len(packages)} packages, not one')
    package = packages[0]
    name = package.findtext(f'{COMMON}name')
    arch = package.findtext(f'{COMMON}arch')
    entry = package.find(f'{COMMON}version')
    packaged = (entry.get('ver') or '').replace('~', '-') if entry is not None else ''
    if (name, arch) != ('ardia', ARCHES[cpu]) or not VERSION.fullmatch(packaged):
        raise Refused(f'the primary metadata lists {name} {packaged} {arch}, not ardia <version> {ARCHES[cpu]}')
    if version is not None and packaged != version:
        raise Refused(f'the primary metadata offers Ardia {packaged}, not {version}')
    checksum = package.find(f'{COMMON}checksum')
    if checksum is None or checksum.get('type') != 'sha256' or not re.fullmatch(r'[0-9a-f]{64}', (checksum.text or '').strip()):
        raise Refused('the primary metadata gives the package no sha256')
    package_digest = checksum.text.strip()
    if digest is not None and package_digest != digest:
        raise Refused(f'the primary metadata says the .rpm has sha256 {package_digest}, not {digest}, the signed one')
    location = package.find(f'{COMMON}location')
    base = location.get(XML_BASE) if location is not None else None
    href = location.get('href') if location is not None else None
    if base != f'{RELEASES}v{packaged}/' or href != f'Ardia-{packaged}-linux-{cpu}.rpm':
        raise Refused(f'the primary metadata locates the package at {base}{href}, not on the v{packaged} release')
    return files, f'{base}{href}', package_digest


def signature(folder, key, cpu='x64'):
    gpg = shutil.which('gpg')
    if gpg is None:
        return 'unchecked'
    repomd = folder / f'{PREFIXES[cpu]}repomd.xml'
    base = '/tmp' if sys.platform == 'darwin' else None
    with tempfile.TemporaryDirectory(prefix='agpg-', dir=base) as home:
        pathlib.Path(home).chmod(0o700)
        try:
            imported = subprocess.run([gpg, '--homedir', home, '--batch', '--quiet', '--import', str(key)], capture_output=True, timeout=60)
            if imported.returncode != 0:
                raise Refused(f'gpg could not import {key}')
            verified = subprocess.run([gpg, '--homedir', home, '--batch', '--quiet', '--trust-model', 'always', '--verify', f'{repomd}.asc', str(repomd)],
                                      capture_output=True, timeout=60)
        finally:
            if shutil.which('gpgconf'):
                subprocess.run(['gpgconf', '--homedir', home, '--kill', 'all'], capture_output=True, timeout=30)
    if verified.returncode != 0:
        raise Refused(f"repomd.xml.asc doesn't verify with {key}")
    return 'verified'


def main():
    parser = argparse.ArgumentParser(description='Checks the ardia-rpm-repodata-* files in a folder, as sign-release.sh writes them and '
                                     'publish.sh attaches them: every file repomd.xml lists is there with the sha256, size and '
                                     'unpacked sha256 it gives, and the primary metadata offers one ardia package, located on its '
                                     'own GitHub release. With --key, repomd.xml.asc must verify with that public key where gpg is '
                                     'installed. Prints "file <name>" for each file, "package <url> <sha256>" and, with --key, '
                                     '"signature verified" or "signature unchecked" (no gpg).')
    commands = parser.add_subparsers(dest='command', required=True)
    command = commands.add_parser('check')
    command.add_argument('--cpu', choices=ARCHES, default='x64')
    command.add_argument('--dir', type=pathlib.Path, required=True)
    command.add_argument('--version', help='the version the package must be')
    command.add_argument('--sha256', help='the sha256 the package must have')
    command.add_argument('--key', type=pathlib.Path, help='the public key repomd.xml.asc must verify with')
    args = parser.parse_args()
    try:
        files, url, digest = check(args.dir, args.version, args.sha256, args.cpu)
        signed = signature(args.dir, args.key, args.cpu) if args.key else None
    except (Refused, OSError, EOFError, gzip.BadGzipFile, subprocess.TimeoutExpired) as error:
        print(f'repodata.py: {args.dir}: {error}', file=sys.stderr)
        return 1
    for name in files:
        print(f'file {name}')
    print(f'package {url} {digest}')
    if signed:
        print(f'signature {signed}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
