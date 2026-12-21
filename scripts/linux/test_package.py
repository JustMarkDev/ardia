#!/usr/bin/env python3
import pathlib
import subprocess
import sys
import tarfile
import tempfile
import unittest
import xml.etree.ElementTree as ET
from unittest import mock

sys.dont_write_bytecode = True
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import elf_fixture
import glibc_baseline
import linux_formats
import package


def make_fake_engine(directory):
    directory.mkdir(parents=True, exist_ok=True)
    for name in package.REQUIRED:
        if name == 'locales':
            (directory / name).mkdir(exist_ok=True)
            (directory / name / 'en-US.pak').write_bytes(b'locale')
        else:
            (directory / name).write_bytes(b'runtime')
    (directory / 'chrome').write_bytes(b'runtime ' + package.HAND_OFF_MARKER)
    (directory / 'chrome').chmod(0o755)
    return directory


class LinuxGpuiPackageTests(unittest.TestCase):
    def test_packages_libardia_app_and_ublock_without_legacy_ui(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            ubo = root / 'ubo'
            (ubo / 'js').mkdir(parents=True)
            (ubo / '_metadata').mkdir()
            (ubo / '_metadata/verified_contents.json').write_text('{}')
            (ubo / 'manifest.json').write_text('{"manifest_version": 2, "key": "testkey", "version": "1.77.2.33"}')
            (ubo / 'js/background.js').write_text('ok')
            archive = package.package(
                engine,
                app_lib,
                root / 'Ardia-0.2.50-linux-x64.tar.xz',
                content_blocker=ubo,
                version='0.2.50',
            )
            with tarfile.open(archive) as packed:
                names = set(packed.getnames())
                self.assertIn('ardia/lib/ardia/libardia_app.so', names)
                self.assertFalse(any('ardia-plugin' in name for name in names))
                self.assertIn('ardia/lib/ardia/Resources/Extensions/ublock/manifest.json', names)
                self.assertIn('ardia/lib/ardia/Resources/Extensions/ublock.fingerprint', names)
                self.assertIn('ardia/lib/ardia/VERSION', names)
                self.assertFalse(any('ardia-ui' in name for name in names))
                self.assertFalse(any('_metadata' in name for name in names))
                self.assertFalse(any('extensions/ublock' in name for name in names))

    def test_seeds_the_staged_blocker_before_fingerprinting_it(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            ubo = root / 'ubo'
            (ubo / 'js').mkdir(parents=True)
            (ubo / 'manifest.json').write_text('{"manifest_version": 2, "key": "testkey", "version": "1.77.4.47"}')
            calls = []

            def fake_seed(runtime, blocker, cpu):
                calls.append((runtime, blocker, cpu))
                (blocker / 'ardia-seed').mkdir()
                (blocker / 'ardia-seed/storage.json').write_text('{"env": [], "storage": {}}')

            staged = package.stage_runtime(engine, app_lib, root / 'staged', content_blocker=ubo, ubo_seed=True, seed=fake_seed)
            runtime = staged / 'lib/ardia'
            blocker = runtime / 'Resources/Extensions/ublock'
            self.assertEqual(calls, [(runtime, blocker, package.runtime_files.TARGET_CPU)])
            self.assertFalse((ubo / 'ardia-seed').exists())
            fingerprint = (runtime / 'Resources/Extensions/ublock.fingerprint').read_text().strip()
            self.assertEqual(fingerprint, package.write_ublock_fingerprint(blocker, root / 'again.fingerprint'))
            (blocker / 'ardia-seed/storage.json').unlink()
            self.assertNotEqual(fingerprint, package.write_ublock_fingerprint(blocker, root / 'unseeded.fingerprint'))

            unseeded = package.stage_runtime(engine, app_lib, root / 'unseeded', content_blocker=ubo, seed=fake_seed)
            self.assertEqual(len(calls), 1)
            self.assertFalse((unseeded / 'lib/ardia/Resources/Extensions/ublock/ardia-seed').exists())

    def test_seeding_runs_the_staged_engine_through_seed_mjs_and_fails_loudly(self):
        runtime = pathlib.Path('/stage/lib/ardia')
        blocker = runtime / 'Resources/Extensions/ublock'
        seen = []

        def ok(command, **kwargs):
            seen.append(command)
            return subprocess.CompletedProcess(command, 0, '', 'ubo-seed: 27189017 bytes')

        with mock.patch.object(package.shutil, 'which', return_value='/usr/bin/node'):
            package.seed_content_blocker(runtime, blocker, 'x64', run=ok, machine=lambda: 'x86_64')
            self.assertEqual(seen, [['/usr/bin/node', str(package.UBO_SEED), '--if-unseeded', '--chrome', str(runtime / package.BROWSER_NAME), '--blocker', str(blocker)]])
            package.seed_content_blocker(runtime, blocker, 'arm64', run=ok, machine=lambda: 'aarch64')
            seen.clear()
            package.seed_content_blocker(runtime, blocker, 'arm64', run=ok, machine=lambda: 'x86_64')
            self.assertEqual(seen, [['/usr/bin/node', str(package.UBO_SEED), '--check', '--blocker', str(blocker)]])
            unseeded = lambda command, **kwargs: subprocess.CompletedProcess(command, 1, '', 'ubo-seed: no readable ardia-seed/storage.json')
            with self.assertRaisesRegex(ValueError, "can't run the arm64 engine on this x86_64 host.*no readable ardia-seed.*--no-ubo-seed"):
                package.seed_content_blocker(runtime, blocker, 'arm64', run=unseeded, machine=lambda: 'x86_64')
            failing = lambda command, **kwargs: subprocess.CompletedProcess(command, 1, '', 'ubo-seed: the environment lacks chromium')
            with self.assertRaisesRegex(ValueError, 'precompiling uBlock Origin failed \\(1\\): ubo-seed: the environment lacks chromium'):
                package.seed_content_blocker(runtime, blocker, 'x64', run=failing, machine=lambda: 'x86_64')
        with mock.patch.object(package.shutil, 'which', return_value=None):
            with self.assertRaisesRegex(ValueError, 'needs node on PATH'):
                package.seed_content_blocker(runtime, blocker, 'x64', run=ok, machine=lambda: 'x86_64')
        self.assertTrue(package.UBO_SEED.is_file())

    def test_ships_the_browser_as_ardia_and_a_pre_rename_chrome_path_still_starts_it(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            (engine / 'chrome').write_text('#!/bin/sh\nprintf "%s\\n" "$0" "$@"\n: "Ardia hand-off: "\n')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            archive = package.package(engine, app_lib, root / 'Ardia-0.2.50-linux-x64.tar.xz')
            with tarfile.open(archive) as packed:
                packed.extractall(root / 'unpacked', filter='data')
            runtime = root / 'unpacked/ardia/lib/ardia'
            self.assertEqual((runtime / 'ardia').read_text(), (engine / 'chrome').read_text())
            relaunch = subprocess.run([str(runtime / 'chrome'), '--restore-last-session', 'two words'],
                                      capture_output=True, text=True, timeout=30, cwd=root)
            self.assertEqual(relaunch.returncode, 0, relaunch.stderr)
            self.assertEqual(relaunch.stdout.splitlines(), [str((runtime / 'ardia').resolve()), '--restore-last-session', 'two words'])

    def test_refuses_an_engine_without_the_second_launch_hand_off(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            (engine / 'chrome').write_bytes(b'x' * ((1 << 20) - 5) + b'Ardia hand-off')
            with self.assertRaisesRegex(ValueError, 'no second-launch hand-off'):
                package.package(engine, app_lib, root / 'old-engine.tar.xz')
            self.assertFalse((root / 'old-engine.tar.xz').exists())
            (engine / 'chrome').write_bytes(b'x' * ((1 << 20) - 5) + package.HAND_OFF_MARKER)
            self.assertTrue(package.package(engine, app_lib, root / 'new-engine.tar.xz').is_file())

    def test_refuses_missing_app_lib_or_retired_ui(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            empty_lib = root / 'empty.so'
            empty_lib.write_bytes(b'')
            with self.assertRaisesRegex(ValueError, 'no GPUI app library'):
                package.package(engine, empty_lib, root / 'empty.tar.xz')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            (engine / 'ardia-ui').mkdir()
            with self.assertRaisesRegex(ValueError, 'retired ardia-ui'):
                package.package(engine, app_lib, root / 'legacy.tar.xz')

    def test_refuses_an_app_library_that_needs_a_newer_glibc(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            new_glibc = root / 'libardia_app_host.so'
            new_glibc.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.39'))
            with self.assertRaisesRegex(ValueError, 'needs glibc 2.39, newer than the 2.28'):
                package.package(engine, new_glibc, root / 'new.tar.xz')
            with self.assertRaisesRegex(ValueError, 'needs glibc 2.39, newer than the 2.28'):
                package.package(engine, new_glibc, root / 'strict.tar.xz', allow_host_glibc=False)
            with self.assertRaisesRegex(ValueError, 'needs glibc 2.39, newer than the 2.28'):
                package.stage_runtime(engine, new_glibc, root / 'strict/ardia')
            self.assertFalse((root / 'new.tar.xz').exists())
            self.assertFalse((root / 'strict.tar.xz').exists())

    def test_allow_host_glibc_packages_a_fast_ci_app_library_that_needs_the_host_glibc(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            host_glibc = root / 'libardia_app_host.so'
            host_glibc.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.39'))
            staged = package.stage_runtime(engine, host_glibc, root / 'staged/ardia', allow_host_glibc=True)
            self.assertEqual((staged / 'lib/ardia/libardia_app.so').read_bytes(), host_glibc.read_bytes())
            self.assertTrue(package.package(engine, host_glibc, root / 'host.tar.xz', allow_host_glibc=True).is_file())

    def test_cli_allows_the_host_glibc_only_with_allow_host_glibc(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            host_glibc = root / 'libardia_app_host.so'
            host_glibc.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.39'))
            command = [sys.executable, '-IB', str(HERE / 'package.py'), '--out', str(engine), '--app-lib', str(host_glibc)]
            strict = subprocess.run(command + ['--stage-only', str(root / 'strict')], capture_output=True, text=True)
            self.assertEqual(strict.returncode, 2)
            self.assertIn('needs glibc 2.39, newer than the 2.28', strict.stderr)
            self.assertFalse((root / 'strict').exists())
            allowed = subprocess.run(command + ['--stage-only', str(root / 'allowed'), '--allow-host-glibc'], capture_output=True, text=True)
            self.assertEqual(allowed.returncode, 0, allowed.stderr)
            self.assertTrue((root / 'allowed/lib/ardia/libardia_app.so').is_file())
            from_stage = subprocess.run([sys.executable, '-IB', str(HERE / 'package.py'), '--from-stage', str(root / 'allowed'),
                                         '--destination', str(root / 'packed.tar.xz'), '--allow-host-glibc'], capture_output=True, text=True)
            self.assertEqual(from_stage.returncode, 2)
            self.assertIn('--allow-host-glibc has no effect with --from-stage', from_stage.stderr)

    def test_refuses_glibc_tags_that_are_not_plain_versions_and_files_that_are_not_elf(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            relr = root / 'libardia_app_host.so'
            relr.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_ABI_DT_RELR'))
            with self.assertRaisesRegex(ValueError, 'needs GLIBC_ABI_DT_RELR, which glibc 2.28 does not provide'):
                package.package(engine, relr, root / 'relr.tar.xz')
            app_lib = root / 'old.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            private = root / 'private.so'
            private.write_bytes(elf_fixture.elf_needing('GLIBC_2.17', 'GLIBC_PRIVATE', library='ld-linux-x86-64.so.2'))
            with self.assertRaisesRegex(ValueError, 'private.so needs GLIBC_PRIVATE'):
                package.package(engine, private, root / 'private.tar.xz')
            text = root / 'text.so'
            text.write_bytes(b'GLIBC_2.2.5\x00')
            with self.assertRaisesRegex(ValueError, 'not a 64-bit little-endian ELF file'):
                package.package(engine, text, root / 'text.tar.xz')
            truncated = root / 'truncated.so'
            truncated.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5')[:-40])
            with self.assertRaisesRegex(ValueError, 'malformed ELF version table'):
                package.package(engine, truncated, root / 'truncated.tar.xz')
            self.assertEqual(glibc_baseline.version_needs(app_lib),
                             [('libc.so.6', 'GLIBC_2.2.5'), ('libc.so.6', 'GLIBC_2.28')])

    def test_refuses_version_table_offsets_outside_their_sections_even_inside_the_file(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            cases = {
                'short-verneed': (elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.39', verneed_size=32), 'outside the section'),
                'short-strings': (elf_fixture.elf_needing('GLIBC_2.2.5', strings_size=1), 'past the 1-byte string table'),
                'cut-string': (elf_fixture.elf_needing('GLIBC_2.2.5', strings_size=14), 'runs past the end of its string table'),
                'wrong-link': (elf_fixture.elf_needing('GLIBC_2.2.5', link=2), 'not a string table'),
                'aux-inside-header': (elf_fixture.elf_needing('GLIBC_2.39', first_aux=0), 'first auxiliary entry 0 bytes in, inside itself'),
                'aux-chain-goes-on': (elf_fixture.elf_needing('GLIBC_2.2.5', last_aux_next=16, verneed_size=48), 'last auxiliary entry links 16 bytes on'),
                'aux-chain-runs-out': (elf_fixture.elf_needing('GLIBC_2.2.5', last_aux_next=16), 'last auxiliary entry links 16 bytes on'),
                'need-chain-goes-on': (elf_fixture.elf_needing('GLIBC_2.2.5', verneed_next=64), 'last version requirement links 64 bytes on'),
                'need-over-aux': (elf_fixture.elf_needing('GLIBC_2.2.5', verneed_next=16, need_count=2), r'record at \d+ overlaps the one at \d+'),
            }
            for name, (contents, reason) in cases.items():
                with self.subTest(name):
                    library = root / f'{name}.so'
                    library.write_bytes(contents)
                    with self.assertRaisesRegex(ValueError, f'malformed ELF version table: .*{reason}'):
                        glibc_baseline.check(library)

    def test_gpui_sonames_are_mapped_for_deb_depends(self):
        for soname in (
            'libfontconfig.so.1',
            'libfreetype.so.6',
            'libX11-xcb.so.1',
            'libxkbcommon-x11.so.0',
            'libvulkan.so.1',
            'libssl.so.3',
            'libcrypto.so.3',
            'libwayland-client.so.0',
        ):
            self.assertIn(soname, linux_formats.SONAME_PACKAGES)


    def test_every_known_soname_has_an_arch_package_and_the_pkgbuild_lists_the_gpui_ones(self):
        self.assertEqual(set(linux_formats.SONAME_ARCH_PACKAGES), set(linux_formats.SONAME_PACKAGES))
        declared = linux_formats.pkgbuild_depends()
        for soname in ('libxkbcommon.so.0', 'libxkbcommon-x11.so.0', 'libX11-xcb.so.1', 'libfontconfig.so.1', 'libfreetype.so.6',
                       'libvulkan.so.1', 'libssl.so.3', 'libcrypto.so.3', 'libwayland-client.so.0'):
            self.assertIn(linux_formats.SONAME_ARCH_PACKAGES[soname], declared, soname)
        self.assertLessEqual(set(linux_formats.ARCH_ALWAYS), declared)
        self.assertLessEqual({'openssl', 'libssl.so=3-64', 'libcrypto.so=3-64'}, declared)
        self.assertNotIn('openssl-3', declared)

    def test_arch_depends_name_versioned_libraries_by_their_64_bit_soname_provide(self):
        for soname, depend in linux_formats.SONAME_ARCH_PACKAGES.items():
            with self.subTest(soname):
                if '.so=' in depend:
                    stem, _, major = soname.rpartition('.so.')
                    self.assertEqual(depend, f'{stem}.so={major}-64')
                else:
                    self.assertNotRegex(depend, r'-\d+$', 'a versioned split package such as openssl-3 only exists on some Arch snapshots')

    def test_a_pkgbuild_that_misses_a_library_the_build_needs_is_reported(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            pkgbuild = root / 'PKGBUILD'
            pkgbuild.write_text("pkgname=ardia-bin\ndepends=(\n  'curl' 'gtk3' 'libxkbcommon'\n  'openssl' 'ttf-liberation' 'xdg-utils'\n)\n")
            original = linux_formats.system_libraries
            linux_formats.system_libraries = lambda runtime: (['libxkbcommon.so.0', 'libxkbcommon-x11.so.0'], {'2.17'})
            try:
                self.assertEqual(linux_formats.arch_missing_depends(root, pkgbuild), ['libxkbcommon-x11'])
                linux_formats.system_libraries = lambda runtime: (['libmystery.so.9'], {'2.17'})
                with self.assertRaisesRegex(ValueError, 'no Arch package known for libmystery.so.9'):
                    linux_formats.arch_missing_depends(root, pkgbuild)
            finally:
                linux_formats.system_libraries = original

    def test_the_deb_depends_on_the_gpu_libraries_chromium_and_gpui_load_at_runtime(self):
        original = linux_formats.system_libraries
        linux_formats.system_libraries = lambda runtime: (['libnss3.so', 'libgbm.so.1'], {'2.17'})
        try:
            with tempfile.TemporaryDirectory() as scratch:
                packages = linux_formats.deb_depends(pathlib.Path(scratch))
        finally:
            linux_formats.system_libraries = original
        for package in ('libegl1', 'libgl1', 'libgl1-mesa-dri', 'libvulkan1', 'mesa-vulkan-drivers | vulkan-icd'):
            self.assertEqual(packages.count(package), 1, package)
        self.assertEqual(packages[0], 'libc6 (>= 2.17)')
        self.assertFalse(set(linux_formats.DEB_GPU_LOADED_AT_RUNTIME) & set(linux_formats.DEB_RECOMMENDS))

    def test_the_rpm_requires_the_gpu_libraries_and_recommends_mesa_drivers(self):
        unbundled = linux_formats.rpm_gpu_requires(['libEGL.so'])
        for library in ('libEGL.so.1()(64bit)', 'libGL.so.1()(64bit)', 'libvulkan.so.1()(64bit)'):
            self.assertIn(library, unbundled)
        self.assertNotIn('libvulkan.so.1()(64bit)', linux_formats.rpm_gpu_requires(['libEGL.so', 'libvulkan.so.1']))
        for driver in ('(Mesa-dri or mesa-dri-drivers)', '(libvulkan_lvp or mesa-vulkan-drivers)'):
            self.assertIn(driver, linux_formats.RPM_RECOMMENDS)


    def test_the_tarball_is_xz_6_unless_the_package_is_fast(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            for name, fast, level in (('release', False, 6), ('fast', True, 0)):
                with self.subTest(name), mock.patch.object(package, 'write_archive') as write_archive:
                    package.package(engine, app_lib, root / f'{name}.tar.xz', fast=fast)
                    self.assertEqual(write_archive.call_args.args[2], level)

    def test_arm64_package_rejects_x64_gpui_and_engine_binaries(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            app_lib = root / 'libardia_app_host.so'
            x64 = elf_fixture.elf_needing('GLIBC_2.17')
            app_lib.write_bytes(x64)
            with self.assertRaisesRegex(ValueError, 'libardia_app_host.so is not an ELF for arm64'):
                package.package(engine, app_lib, root / 'ardia.tar.xz', cpu='arm64')
            app_lib.write_bytes(x64[:18] + bytes([183, 0]) + x64[20:])
            (engine / 'chrome').write_bytes(x64 + package.HAND_OFF_MARKER)
            with self.assertRaisesRegex(ValueError, 'chrome is not an ELF for arm64'):
                package.package(engine, app_lib, root / 'ardia.tar.xz', cpu='arm64')

    def test_appimage_packages_only_the_reauthentication_action(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.28'))
            staged = package.stage_runtime(engine, app_lib, root / 'staged')
            policy = pathlib.Path('share/polkit-1/actions/dev.ardia.linux.policy')
            (staged / policy.parent / 'other.policy').write_bytes((staged / policy).read_bytes())
            runtime = root / 'runtime'
            header = bytearray(elf_fixture.elf_loading(machine=elf_fixture.EM_X86_64))
            header[8:11] = linux_formats.APPIMAGE_MAGIC
            runtime.write_bytes(header)

            def check_appdir(command, **kwargs):
                app = pathlib.Path(command[1])
                self.assertEqual(list(app.rglob('*.policy')), [app / policy])
                self.assertEqual((app / policy).stat().st_mode & 0o777, 0o644)
                packed = ET.parse(app / policy)
                self.assertEqual([action.get('id') for action in packed.findall('action')], ['dev.ardia.linux.reauthenticate'])
                self.assertEqual({entry.tag: entry.text for entry in packed.find('action/defaults')},
                                 {'allow_any': 'no', 'allow_inactive': 'no', 'allow_active': 'auth_self'})
                self.assertIsNone(packed.find('.//annotate[@key="org.freedesktop.policykit.exec.path"]'))
                pathlib.Path(command[2]).touch()

            with mock.patch.object(linux_formats.subprocess, 'run', side_effect=check_appdir):
                linux_formats.build_appimage(staged, root / 'Ardia.AppImage', {'runtime': runtime, 'mksquashfs': 'mksquashfs'})
            self.assertEqual((staged / policy).read_bytes(), (HERE / policy.name).read_bytes())

    def test_appimage_uses_the_host_compressor_and_target_runtime(self):
        with tempfile.TemporaryDirectory() as cache:
            folder = pathlib.Path(cache) / linux_formats.APPIMAGE_TOOLS['folder']
            compressor = folder / 'linux/arm64/mksquashfs'
            runtime = folder / 'runtimes/runtime-x64'
            for path in (compressor, runtime):
                path.parent.mkdir(parents=True)
                path.touch()
            with mock.patch.object(linux_formats.platform, 'system', return_value='Linux'), \
                    mock.patch.object(linux_formats.platform, 'machine', return_value='aarch64'):
                self.assertEqual(linux_formats.appimage_tools(cache), {'runtime': runtime, 'mksquashfs': compressor})
                arm_runtime = folder / 'runtimes/runtime-arm64'
                arm_runtime.touch()
                self.assertEqual(linux_formats.appimage_tools(cache, cpu='arm64'), {'runtime': arm_runtime, 'mksquashfs': compressor})

    def test_a_flatpak_repo_is_exported_without_building_the_bundle(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            with mock.patch.object(package, 'write_archive'), \
                    mock.patch.object(package.linux_formats, 'export_flatpak_repo_from_dir') as export, \
                    mock.patch.object(package.linux_formats, 'build_flatpak_from_dir') as bundle:
                package.package(engine, app_lib, root / 'ardia.tar.xz', version='0.3.0', fast=True, flatpak_repo=root / 'flatpak-repo')
            self.assertEqual(export.call_args.args[1:], (root / 'flatpak-repo', '0.3.0'))
            self.assertEqual(export.call_args.kwargs['cpu'], 'x64')
            self.assertTrue(export.call_args.kwargs['fast'])
            bundle.assert_not_called()
            with self.assertRaisesRegex(ValueError, 'needs --version'):
                package.package(engine, app_lib, root / 'other.tar.xz', flatpak_repo=root / 'other-repo')

    def test_stage_only_and_from_stage_pack_the_staged_runtime_tree(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = make_fake_engine(root / 'engine')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            staged = package.stage_runtime(engine, app_lib, root / 'staged/ardia', version='0.3.0')
            self.assertTrue((staged / 'lib/ardia/ardia').is_file())
            self.assertEqual((staged / 'lib/ardia/VERSION').read_text(), '0.3.0\n')
            destination = root / 'Ardia-0.3.0-linux-x64.tar.xz'
            package.pack_staged(staged, destination, version='0.3.0', fast=True, ready_dir=root)
            self.assertTrue((root / '.ready-tar.xz').exists())
            with mock.patch.object(linux_formats, 'build_rpm', side_effect=ValueError('failed rpm')):
                with self.assertRaisesRegex(ValueError, 'failed rpm'):
                    package.pack_staged(staged, version='0.3.0', rpm=root / 'test.rpm', ready_dir=root)
            self.assertFalse((root / '.ready-rpm').exists())
            self.assertTrue(destination.is_file())
            with tarfile.open(destination, 'r:xz') as archive:
                names = set(archive.getnames())
            self.assertIn('ardia/lib/ardia/ardia', names)
            self.assertIn('ardia/lib/ardia/libardia_app.so', names)
            self.assertIn('ardia/lib/ardia/VERSION', names)
            with self.assertRaisesRegex(ValueError, 'is not an ELF for arm64'):
                package.pack_staged(staged, root / 'wrong-cpu.tar.xz', version='0.3.0', fast=True, cpu='arm64')
            with self.assertRaisesRegex(ValueError, 'staged tree holds VERSION 0.3.0, not 0.4.0'):
                package.pack_staged(staged, root / 'wrong-ver.tar.xz', version='0.4.0', fast=True)


if __name__ == '__main__':
    unittest.main()
