import os
import pathlib
import subprocess
import tarfile
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).with_name('build-gpui.sh')
RELEASE = 'https://github.com/rust-cross/cargo-zigbuild/releases/download/v0.24.1'
PINS = {
    'x64': ('x86_64', '32581c8e13f27a807bb244aaaac870522f5b51263c766cf77b1a99771ce9fa5c'),
    'arm64': ('aarch64', '70bb4c9cc71a6d16211b9079996e3cd588671053312adeff4d043499ed887601'),
}


def executable(path, body):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f'#!/bin/sh\nset -eu\n{body}\n')
    path.chmod(0o755)


class ZigbuildTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = pathlib.Path(temp.name)
        self.cache = self.root / 'ardia-zigbuild'
        self.binary = self.cache / 'cargo-zigbuild-0.24.1/bin/cargo-zigbuild'
        self.downloads = self.root / 'downloads'
        executable(self.cache / 'zig-0.14.1/zig', 'echo 0.14.1')
        executable(self.root / 'uname', 'if [ "$1" = -s ]; then echo Linux; else echo "$MACHINE"; fi')
        executable(self.root / 'cargo', 'exit 1')
        executable(self.root / 'rustup', 'if [ "$1" = which ]; then echo "${0%/*}/$2"; fi')
        executable(self.root / 'python3', '''
echo "$*" >> "$XDG_CACHE_HOME/python3-calls"
case "$2" in */app_symbols.py) mkdir -p "$5" && cp "$4" "$5/" && echo "$5/${4##*/}" ;; esac
''')
        executable(self.root / 'mv', 'if [ "$1" = -T ]; then shift; fi; exec /bin/mv "$@"')
        executable(self.root / 'curl', '''
echo "$6" >> "$XDG_CACHE_HOME/downloads"
cp "$XDG_CACHE_HOME/tool.tar.xz" "$5"
''')
        executable(self.root / 'sha256sum', '''
[ "$*" = "-c --quiet" ]
read -r digest archive
[ "$digest" = "$PIN" ]
cmp "$XDG_CACHE_HOME/tool.tar.xz" "$archive"
''')

    def build(self, cpu, **overrides):
        machine, pin = PINS[cpu]
        env = dict(os.environ, PATH=f'{self.root}:{os.environ["PATH"]}', XDG_CACHE_HOME=str(self.root),
                   MACHINE=machine, PIN=pin, FAST_CI='0', CARGO_TARGET_DIR=str(self.root / 'target'))
        env.update(overrides)
        return subprocess.run(['bash', str(SCRIPT), 'app-lib', '--cpu', cpu], env=env,
                              capture_output=True, text=True)

    def test_x64_pinned_download_and_cache_reuse(self):
        self.check_download('x64')

    def test_arm64_pinned_download_and_cache_reuse(self):
        self.check_download('arm64')

    def check_download(self, cpu):
        self.assertNotIn('cargo install', SCRIPT.read_text())
        machine, _ = PINS[cpu]
        package = f'cargo-zigbuild-{machine}-unknown-linux-gnu'
        tool = self.root / 'tool'
        tool.write_text("""#!/bin/sh
if [ "$1" = --version ]; then echo 'cargo-zigbuild 0.24.1'; exit 0; fi
[ "$1" = zigbuild ] || exit 1
out="$CARGO_TARGET_DIR/$MACHINE-unknown-linux-gnu/release"
mkdir -p "$out"
touch "$out/libardia_app_host.so"
if [ -n "${ARDIA_CARGO_MESSAGES:-}" ]; then
  case "$*" in
    *"--target $MACHINE-unknown-linux-gnu.2.28 "*"--message-format=json-render-diagnostics") echo receipt ;;
    *) exit 2 ;;
  esac
fi
""")
        archive = self.root / 'tool.tar.xz'
        with tarfile.open(archive, 'w:xz') as bundle:
            bundle.add(tool, arcname=f'{package}/cargo-zigbuild')
        result = self.build(cpu)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(os.access(self.binary, os.X_OK))
        archive.unlink()
        messages = self.root / 'app.jsonl'
        result = self.build(cpu, ARDIA_CARGO_MESSAGES=str(messages))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(messages.read_text(), 'receipt\n')
        self.assertTrue(result.stdout.strip().endswith('/release/shipped/libardia_app_host.so'))
        self.assertEqual(self.downloads.read_text().splitlines(), [f'{RELEASE}/{package}.tar.xz'])

    def test_checksum_failure_stops_before_extraction(self):
        (self.root / 'tool.tar.xz').write_bytes(b'bad archive')
        result = self.build('x64', PIN='0' * 64)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("cargo-zigbuild 0.24.1 doesn't match its pinned SHA-256", result.stderr)
        self.assertFalse(self.binary.exists())
        self.assertEqual(list(self.cache.glob('.staging.*')), [])

    def test_wrong_cached_version_is_rejected(self):
        executable(self.binary, 'echo cargo-zigbuild 0.24.10')
        result = self.build('arm64')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("isn't cargo-zigbuild 0.24.1", result.stderr)
        self.assertFalse(self.downloads.exists())

    def test_every_build_links_a_build_id_and_ships_the_split_library(self):
        executable(self.root / 'cargo', '''
echo "rustflags=$CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS strip=$CARGO_PROFILE_CI_PACKAGE_STRIP" > "$XDG_CACHE_HOME/cargo-env"
out="$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/ci-package"
mkdir -p "$out"
touch "$out/libardia_app_host.so"
''')
        result = self.build('x64', FAST_CI='1')
        self.assertEqual(result.returncode, 0, result.stderr)
        built = self.root / 'target/x86_64-unknown-linux-gnu/ci-package/libardia_app_host.so'
        self.assertEqual(result.stdout.strip(), str(built.parent / 'shipped' / built.name))
        self.assertIn('-C link-arg=-Wl,--build-id=sha1', (self.root / 'cargo-env').read_text())
        self.assertIn('strip=none', (self.root / 'cargo-env').read_text())
        self.assertIn(f'app_symbols.py split {built} {built.parent / "shipped"}', (self.root / 'python3-calls').read_text())

    def test_zigbuild_links_a_build_id_too(self):
        executable(self.binary, '''
if [ "$1" = --version ]; then echo 'cargo-zigbuild 0.24.1'; exit 0; fi
echo "rustflags=$CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS strip=$CARGO_PROFILE_RELEASE_STRIP" > "$XDG_CACHE_HOME/cargo-env"
out="$CARGO_TARGET_DIR/aarch64-unknown-linux-gnu/release"
mkdir -p "$out"
touch "$out/libardia_app_host.so"
''')
        result = self.build('arm64')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(result.stdout.strip().endswith('/release/shipped/libardia_app_host.so'), result.stdout)
        env = (self.root / 'cargo-env').read_text()
        self.assertIn('-C link-arg=-Wl,--build-id=sha1', env)
        self.assertIn('strip=none', env)
