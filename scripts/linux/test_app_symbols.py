#!/usr/bin/env python3
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest

sys.dont_write_bytecode = True
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import app_symbols
import elf_fixture
import package
import runtime_files
from test_package import make_fake_engine

LINK_TOOLS = ('cc', 'objcopy', 'readelf')
MISSING_LINK_TOOLS = [name for name in LINK_TOOLS if shutil.which(name) is None] if sys.platform.startswith('linux') else list(LINK_TOOLS)
LINK_TOOLS_REQUIRED = sys.platform.startswith('linux') and os.environ.get('ARDIA_REQUIRE_HOST_TOOLS') == '1'


class BuildIdTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = pathlib.Path(scratch.name)

    def elf(self, name, data):
        path = self.root / name
        path.write_bytes(data)
        return path

    def test_reads_the_gnu_build_id_note_of_every_elf_layout(self):
        expected = elf_fixture.BUILD_ID.hex()
        cases = {
            'needing.so': (elf_fixture.elf_needing('GLIBC_2.28'), expected),
            'loading64.so': (elf_fixture.elf_loading(), expected),
            'loading32.so': (elf_fixture.elf_loading(bits=32), expected),
            'big-endian.so': (elf_fixture.elf_loading(order='>'), expected),
            'after-another-note.so': (elf_fixture.elf_loading(notes=elf_fixture.gnu_note(b'\x01\x02\x03\x04', kind=1) + elf_fixture.gnu_note(bytes(range(20)))), bytes(range(20)).hex()),
            'no-note.so': (elf_fixture.elf_needing('GLIBC_2.28', notes=b''), None),
            'not-gnu.so': (elf_fixture.elf_loading(notes=elf_fixture.gnu_note(elf_fixture.BUILD_ID, name=b'Go\x00\x00')), None),
            'other-kind.so': (elf_fixture.elf_loading(notes=elf_fixture.gnu_note(elf_fixture.BUILD_ID, kind=1)), None),
            'truncated-note.so': (elf_fixture.elf_loading(notes=elf_fixture.gnu_note(elf_fixture.BUILD_ID)[:20]), None),
            'header-only.so': (elf_fixture.elf_loading()[:30], None),
            'not-elf.so': (b'#!/bin/sh\n', None),
        }
        for name, (data, found) in cases.items():
            with self.subTest(name):
                self.assertEqual(runtime_files.build_id(self.elf(name, data)), found)

    def test_packages_refuse_an_app_library_without_a_build_id(self):
        engine = self.root / 'engine'
        make_fake_engine(engine)
        app_lib = self.elf('libardia_app_host.so', elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28', notes=b''))
        with self.assertRaisesRegex(ValueError, 'has no GNU build ID.*-Wl,--build-id=sha1'):
            package.stage_runtime(engine, app_lib, self.root / 'stage')
        self.assertFalse((self.root / 'stage/lib/ardia/libardia_app.so').exists())

    def test_split_refuses_a_library_without_a_build_id_before_running_objcopy(self):
        app_lib = self.elf('libardia_app_host.so', elf_fixture.elf_needing('GLIBC_2.28', notes=b''))
        with self.assertRaisesRegex(ValueError, 'link it with -Wl,--build-id=sha1'):
            app_symbols.split(app_lib, self.root / 'shipped')
        self.assertFalse((self.root / 'shipped').exists())

    def test_pack_lays_debug_files_out_by_build_id(self):
        library = self.elf('libardia_app_host.so', elf_fixture.elf_needing('GLIBC_2.28'))
        self.elf('libardia_app_host.so.debug', elf_fixture.elf_needing('GLIBC_2.28'))
        archive = self.root / 'Ardia-1.0.0-linux-x64-symbols.tar.xz'
        app_symbols.pack(archive, [library])
        found = elf_fixture.BUILD_ID.hex()
        with tarfile.open(archive) as packed:
            self.assertEqual(sorted(packed.getnames()), sorted([f'.build-id/{found[:2]}/{found[2:]}.debug', 'symbols.json']))
            self.assertEqual(json.loads(packed.extractfile('symbols.json').read()), [{'file': 'libardia_app_host.so', 'build_id': found}])
            self.assertEqual({(member.uid, member.mtime) for member in packed.getmembers()}, {(0, 0)})
        self.assertEqual(list(self.root.glob('.*.partial')), [])

    def test_pack_refuses_symbols_that_are_not_the_shipped_librarys(self):
        library = self.elf('libardia_app_host.so', elf_fixture.elf_needing('GLIBC_2.28'))
        archive = self.root / 'Ardia-1.0.0-linux-x64-symbols.tar.xz'
        other = elf_fixture.elf_needing('GLIBC_2.28', notes=elf_fixture.gnu_note(bytes(range(20))))
        stale = self.elf('elsewhere.debug', other)
        cases = {
            'missing': (lambda debug: None, 'is not a regular file'),
            'stale': (lambda debug: debug.write_bytes(other), 'is not the symbols of'),
            'symlink': (lambda debug: debug.symlink_to(stale), 'is not a regular file'),
        }
        for name, (place, problem) in cases.items():
            with self.subTest(name):
                debug = library.with_name('libardia_app_host.so.debug')
                debug.unlink(missing_ok=True)
                place(debug)
                with self.assertRaisesRegex(ValueError, problem):
                    app_symbols.pack(archive, [library])
                self.assertFalse(archive.exists())
                self.assertEqual(list(self.root.glob('.*.partial')), [])


@unittest.skipIf(MISSING_LINK_TOOLS and not LINK_TOOLS_REQUIRED, f'needs Linux with {", ".join(LINK_TOOLS)}')
class RealSplitTests(unittest.TestCase):
    def setUp(self):
        self.assertEqual(MISSING_LINK_TOOLS, [], 'ARDIA_REQUIRE_HOST_TOOLS=1 but the host lacks these tools')
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = pathlib.Path(scratch.name)

    def link(self, *flags):
        source = self.root / 'frame.c'
        source.write_text('int ardia_named_frame(int value) { return value * 3; }\n')
        library = self.root / 'libardia_app_host.so'
        subprocess.run(['cc', '-shared', '-fPIC', *flags, '-o', str(library), str(source)], check=True)
        return library

    def sections(self, path):
        return subprocess.run(['readelf', '-S', '-W', str(path)], capture_output=True, text=True, check=True).stdout

    def test_split_ships_a_stripped_library_and_keeps_its_symbols_by_build_id(self):
        library = self.link('-Wl,--build-id=sha1')
        found = runtime_files.build_id(library)
        self.assertRegex(found, r'^[0-9a-f]{40}$')
        shipped = app_symbols.split(library, self.root / 'shipped')
        self.assertEqual(runtime_files.build_id(shipped), found)
        self.assertNotIn('.symtab', self.sections(shipped))
        debug = shipped.with_name('libardia_app_host.so.debug')
        self.assertIn('.symtab', self.sections(debug))
        symbols = subprocess.run(['readelf', '-s', '-W', str(debug)], capture_output=True, text=True, check=True).stdout
        self.assertIn('ardia_named_frame', symbols)
        self.assertEqual(runtime_files.build_id(debug), found)
        archive = self.root / 'symbols.tar.xz'
        self.assertEqual(app_symbols.pack(archive, [shipped]), [{'file': shipped.name, 'build_id': found}])

    def test_a_library_linked_without_a_build_id_is_refused(self):
        library = self.link('-Wl,--build-id=none')
        self.assertIsNone(runtime_files.build_id(library))
        with self.assertRaisesRegex(ValueError, 'no GNU build ID'):
            app_symbols.split(library, self.root / 'shipped')


if __name__ == '__main__':
    unittest.main()
