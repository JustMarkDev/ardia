import json
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import linux_formats


class CompressionTest(unittest.TestCase):
    def test_release_packages_keep_full_compression(self):
        deb = linux_formats.dpkg_deb_command('/tree', '/out/ardia.deb')
        self.assertEqual(deb, ['dpkg-deb', '--root-owner-group', '-Zxz', '--build', '/tree', '/out/ardia.deb'])
        squashfs = linux_formats.mksquashfs_command('/tools/mksquashfs', '/AppDir', '/out/Ardia.AppImage', 4096)
        self.assertEqual(squashfs[1:5], ['/AppDir', '/out/Ardia.AppImage', '-offset', '4096'])
        self.assertEqual(squashfs[squashfs.index('-comp'):], ['-comp', 'zstd', '-Xcompression-level', '19', '-b', '1048576'])
        self.assertEqual(linux_formats.RPM_PAYLOAD, 'w9T.zstdio')

    def test_fast_packages_compress_at_the_lowest_levels(self):
        deb = linux_formats.dpkg_deb_command('/tree', '/out/ardia.deb', fast=True)
        self.assertEqual(deb, ['dpkg-deb', '--root-owner-group', '-Zzstd', '-z1', '--build', '/tree', '/out/ardia.deb'])
        squashfs = linux_formats.mksquashfs_command('/tools/mksquashfs', '/AppDir', '/out/Ardia.AppImage', 4096, fast=True)
        self.assertEqual(squashfs[squashfs.index('-comp'):], ['-comp', 'zstd', '-Xcompression-level', '1', '-b', '1048576'])
        self.assertEqual(linux_formats.RPM_FAST_PAYLOAD, 'w1T.zstdio')

    def test_release_sh_never_packages_fast(self):
        release = (pathlib.Path(__file__).resolve().parent / 'release.sh').read_text()
        self.assertNotIn('--fast', release)
        self.assertIn('--flatpak "$out/$flatpak_name"', release)
        self.assertIn('--defer-flatpak-bundle', release)


class FlatpakExportTest(unittest.TestCase):
    def build(self, scratch, bundle, builder_fails=False, cpu='x64', fast=False):
        destination = pathlib.Path(scratch) / ('ardia.flatpak' if bundle else 'out/repo')

        def flatpak_builder(command):
            repo = pathlib.Path(next(arg for arg in command if arg.startswith('--repo='))[len('--repo='):])
            manifest = json.loads(pathlib.Path(command[-1]).read_text())
            self.assertEqual(manifest.get('build-options'), {'no-debuginfo': True} if fast else None)
            (repo / 'objects').mkdir(parents=True)
            if builder_fails:
                raise linux_formats.subprocess.CalledProcessError(1, command)

        with mock.patch.dict(linux_formats.os.environ, {'ARDIA_FLATPAK_STATE_DIR': str(pathlib.Path(scratch) / 'state'), 'DBUS_SESSION_BUS_ADDRESS': 'unix:path=/bus'}), \
                mock.patch.object(linux_formats.shutil, 'which', return_value='/usr/bin/tool'), \
                mock.patch.object(linux_formats, 'run_flatpak_builder', side_effect=flatpak_builder) as builder, \
                mock.patch.object(linux_formats.subprocess, 'run') as run:
            if bundle:
                linux_formats.build_flatpak_from_dir(scratch, destination, '0.3.0', work=scratch, cpu=cpu)
            else:
                linux_formats.export_flatpak_repo_from_dir(scratch, destination, '0.3.0', cpu=cpu, fast=fast)
        commands = [call.args[0] for call in run.call_args_list]
        if not fast:
            self.assertFalse([command for command in commands if command[0] == 'ostree'])
        return destination, builder.call_args.args[0], commands

    def test_the_release_bundle_is_the_standard_build_bundle_of_the_exported_repo(self):
        for cpu, arch in (('x64', 'x86_64'), ('arm64', 'aarch64')):
            with self.subTest(cpu=cpu), tempfile.TemporaryDirectory() as scratch:
                destination, builder, commands = self.build(scratch, bundle=True, cpu=cpu)
                repo = next(arg for arg in builder if arg.startswith('--repo='))[len('--repo='):]
                self.assertNotEqual(pathlib.Path(repo), destination)
                self.assertIn(f'--arch={arch}', builder)
                self.assertIn(['flatpak', 'build-bundle', f'--arch={arch}', f'--runtime-repo={linux_formats.FLATHUB}',
                               repo, str(destination), linux_formats.FLATPAK_ID, 'stable'], commands)

    def test_unverified_parallel_bundle_is_removed_before_stock_retry(self):
        with tempfile.TemporaryDirectory() as scratch:
            destination = pathlib.Path(scratch) / 'Ardia.flatpak'

            def build(command, **options):
                if command[:2] == ['flatpak', 'build-bundle']:
                    self.assertFalse(destination.exists())
                    destination.write_bytes(b'parallel' if 'LD_PRELOAD' in options.get('env', {}) else b'stock')
                else:
                    self.assertNotIn('LD_PRELOAD', options.get('env', {}))

            with mock.patch.dict(linux_formats.os.environ, {'ARDIA_FLATPAK_PARALLEL_XZ': '1'}, clear=True), \
                    mock.patch.object(linux_formats.shutil, 'which', return_value='/usr/bin/tool'), \
                    mock.patch.object(linux_formats.subprocess, 'check_output', side_effect=[b'export', b'other']), \
                    mock.patch.object(linux_formats.subprocess, 'run', side_effect=build):
                linux_formats.bundle_flatpak_repo(scratch, destination)
            self.assertEqual(destination.read_bytes(), b'stock')

    def test_fast_install_repo_uses_uncompressed_local_objects(self):
        with tempfile.TemporaryDirectory() as scratch:
            destination, builder, commands = self.build(scratch, bundle=False, fast=True)
            repo = next(arg for arg in builder if arg.startswith('--repo='))
            self.assertIn(['ostree', repo, 'init', '--mode=bare-user-only'], commands)
            self.assertTrue((destination / 'objects').is_dir())

    def test_deferred_release_repo_skips_the_bundle_compression(self):
        with tempfile.TemporaryDirectory() as scratch:
            destination, builder, commands = self.build(scratch, bundle=False)
            repo = pathlib.Path(next(arg for arg in builder if arg.startswith('--repo='))[len('--repo='):])
            self.assertEqual(repo.parent.parent, destination.parent)
            self.assertTrue((destination / 'objects').is_dir())
            self.assertEqual(sorted(path.name for path in destination.parent.iterdir()), ['repo'])
            self.assertFalse([command for command in commands if 'build-bundle' in command])

    def test_a_failed_repo_export_leaves_no_partial_repo(self):
        with tempfile.TemporaryDirectory() as scratch:
            with self.assertRaises(linux_formats.subprocess.CalledProcessError):
                self.build(scratch, bundle=False, builder_fails=True)
            out = pathlib.Path(scratch) / 'out'
            self.assertEqual(list(out.iterdir()), [])


if __name__ == '__main__':
    unittest.main()
