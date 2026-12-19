#!/usr/bin/env python3
import pathlib
import io
import sys
import tarfile
import tempfile
import unittest

sys.dont_write_bytecode = True
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import elf_fixture
import linux_formats
import package
import publish_engine
import runtime_files
from test_package import make_fake_engine


class PageSizeTests(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.scratch.name)

    def tearDown(self):
        self.scratch.cleanup()

    def elf(self, name, data):
        path = self.root / name
        path.write_bytes(data)
        return path

    def test_arm64_needs_every_loadable_segment_aligned_for_64k_pages(self):
        cases = {
            'aligned.so': (elf_fixture.elf_loading(), None),
            'aligned32.so': (elf_fixture.elf_loading(bits=32), None),
            'big-endian.so': (elf_fixture.elf_loading(order='>'), None),
            'no-segments.so': (elf_fixture.elf_loading(segments=[]), None),
            'note-only-small.so': (elf_fixture.elf_loading(extra=[(elf_fixture.PT_NOTE, 0x238, 0x238)]), None),
            '4k.so': (elf_fixture.elf_loading(align=0x1000), 'aligns a loadable segment to 0x1000 bytes'),
            '16k.so': (elf_fixture.elf_loading(align=0x4000), 'aligns a loadable segment to 0x4000 bytes'),
            'skewed.so': (elf_fixture.elf_loading(segments=[(0, 0), (0x11000, 0x21000 + 0x1000)]), 'which differ modulo 0x10000'),
            'short-table.so': (elf_fixture.elf_loading(phnum=40), 'has no readable program headers'),
            'odd-entry.so': (elf_fixture.elf_loading(phentsize=40), 'has no readable program headers'),
            'header-only.so': (elf_fixture.elf_loading()[:30], 'has no readable program headers'),
        }
        for name, (data, problem) in cases.items():
            with self.subTest(name):
                found = runtime_files.page_size_problem(self.elf(name, data), 'arm64')
                if problem is None:
                    self.assertIsNone(found)
                else:
                    self.assertIn(problem, found)

    def test_x64_keeps_4k_pages(self):
        self.assertIsNone(runtime_files.page_size_problem(self.elf('x64.so', elf_fixture.elf_loading(align=0x1000, machine=elf_fixture.EM_X86_64)), 'x64'))
        self.assertIn('0x800', runtime_files.page_size_problem(self.elf('tiny.so', elf_fixture.elf_loading(align=0x800, machine=elf_fixture.EM_X86_64)), 'x64'))

    def test_check_names_every_offender_and_the_linker_fix(self):
        paths = [self.elf('good.so', elf_fixture.elf_loading()), self.elf('a.so', elf_fixture.elf_loading(align=0x1000)),
                 self.elf('b.so', elf_fixture.elf_loading(align=0x4000))]
        with self.assertRaises(ValueError) as caught:
            runtime_files.check_page_sizes(paths, 'arm64')
        message = str(caught.exception)
        self.assertIn('64K pages', message)
        self.assertIn('-z max-page-size=0x10000', message)
        self.assertIn('a.so', message)
        self.assertIn('b.so', message)
        self.assertNotIn('good.so', message)

    def arm64_package(self, app_align, extra_align=None):
        engine = make_fake_engine(self.root / f'engine-{app_align:x}-{extra_align}')
        if extra_align is not None:
            (engine / 'libEGL.so').write_bytes(elf_fixture.elf_loading(align=extra_align))
        app_lib = self.elf(f'libardia_app_host-{app_align:x}.so', elf_fixture.elf_loading(align=app_align))
        return package.package(engine, app_lib, self.root / f'Ardia-{app_align:x}-{extra_align}.tar.xz', cpu='arm64', fast=True, allow_host_glibc=True)

    def test_arm64_packages_refuse_any_shipped_elf_built_for_4k_pages(self):
        self.assertTrue(self.arm64_package(0x10000, 0x10000).is_file())
        with self.assertRaisesRegex(ValueError, r'libardia_app\.so aligns a loadable segment to 0x1000 bytes'):
            self.arm64_package(0x1000)
        with self.assertRaisesRegex(ValueError, r'libEGL\.so aligns a loadable segment to 0x1000 bytes'):
            self.arm64_package(0x10000, 0x1000)

    def cli_tarball(self, files):
        tarball = self.root / package.cli_tarball_name('0.3.0', cpu='arm64')
        with tarfile.open(tarball, 'w:gz') as packed:
            for name, data in {'bin/ardia': elf_fixture.elf_loading(), 'bin/ardia-launcher.sh': b'#!/bin/sh\n', **files}.items():
                member = tarfile.TarInfo(f'ardia-cli-0.3.0/{name}')
                member.size = len(data)
                member.mode = 0o755
                packed.addfile(member, io.BytesIO(data))
        return tarball

    def test_arm64_cli_refuses_native_tools_built_for_4k_pages(self):
        self.assertTrue(package.check_cli(self.cli_tarball({'libexec/esbuild': elf_fixture.elf_loading()}), '0.3.0', cpu='arm64'))
        tarball = self.cli_tarball({'libexec/esbuild': elf_fixture.elf_loading(align=0x1000), 'bin/ardia-libc.so': elf_fixture.elf_loading(align=0x4000)})
        with self.assertRaises(ValueError) as caught:
            package.check_cli(tarball, '0.3.0', cpu='arm64')
        message = str(caught.exception)
        self.assertIn('ardia-cli-0.3.0/libexec/esbuild aligns a loadable segment to 0x1000 bytes', message)
        self.assertIn('ardia-cli-0.3.0/bin/ardia-libc.so aligns a loadable segment to 0x4000 bytes', message)
        self.assertNotIn('bin/ardia ', message)
        self.assertNotIn('launcher', message)

    def test_arm64_appimage_refuses_a_runtime_built_for_4k_pages(self):
        runtime = self.elf('runtime-arm64', elf_fixture.elf_loading(align=0x1000))
        staged = self.root / 'staged'
        staged.mkdir()
        tools = {'runtime': runtime, 'mksquashfs': self.root / 'never-run'}
        with self.assertRaisesRegex(ValueError, r'runtime-arm64 aligns a loadable segment to 0x1000 bytes'):
            linux_formats.build_appimage(staged, self.root / 'Ardia.AppImage', tools, cpu='arm64')
        self.assertFalse((self.root / 'Ardia.AppImage').exists())

    def test_publishing_an_arm64_engine_refuses_elves_built_for_4k_pages(self):
        engine = self.root / 'engine'
        engine.mkdir()
        (engine / 'chrome').write_bytes(elf_fixture.elf_loading())
        publish_engine.check_machines(engine, 'arm64')
        (engine / 'libvk_swiftshader.so').write_bytes(elf_fixture.elf_loading(align=0x1000))
        with self.assertRaisesRegex(publish_engine.PublishError, r'libvk_swiftshader\.so aligns a loadable segment to 0x1000 bytes'):
            publish_engine.check_machines(engine, 'arm64')


if __name__ == '__main__':
    unittest.main()
