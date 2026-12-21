import hashlib
import json
import os
import pathlib
import re
import shutil
import socket
import subprocess
import tempfile
import threading
import unittest

HERE = pathlib.Path(__file__).resolve().parent
HOST_TOOLS = ('awk', 'bash', 'cat', 'chmod', 'dirname', 'find', 'mkdir', 'mktemp', 'openssl', 'realpath', 'rm', 'sleep')
CONTAINER_ENGINE = '''#!{bash}
set -u
case "$1" in
  pull|network|rm|logs|image) exit 0 ;;
  commit) exit "${{COMMIT_RESULT:-0}}" ;;
  run) shift ;;
  *) exit 64 ;;
esac
declare -A mounts=()
work_dir=""
while [ $# -gt 0 ]; do
  case "$1" in
    -e)
      if [ "$2" = KEEP_APT_ARCHIVES=1 ]; then keep_archives=1; fi
      if [[ "$2" == CHECK=* ]]; then
        bash -n -c "${{2#CHECK=}}" || exit 2
        echo CHECK >> "$SCRIPTS_SEEN"
      fi
      shift 2 ;;
    -v)
      spec=$2
      host=${{spec%%:*}}
      rest=${{spec#*:}}
      guest=${{rest%%:*}}
      mounts[$guest]=$host
      if [ "$guest" = /install-test-deps.sh ] || [ "$guest" = /quit-hang-report.sh ]; then bash -n "$host" || exit 2; fi
      [ -z "${{MOUNTS_SEEN:-}}" ] || echo "$guest" >> "$MOUNTS_SEEN"
      if [ "$guest" = /work ]; then work_dir=$host; fi
      shift 2 ;;
    --name|--network|--network-alias) shift 2 ;;
    -d|--rm) shift ;;
    bash)
      if [ "$2" = -c ]; then
        bash -n -c "$3" || exit 2
        if [ -n "${{mounts[/pkg/ardia.deb]:-}}" ]; then
          if [ -n "${{mounts[/var/cache/apt/archives]:-}}" ]; then [ "${{keep_archives:-}}" = 1 ] || exit 64; fi
          echo "${{mounts[/var/cache/apt/archives]:-}}" > "$HOME/$image.cache"
          printf '%s' "$3" > "$HOME/$image.check"
        fi
        echo bash -c >> "$SCRIPTS_SEEN"
        if [ -n "$work_dir" ] && [[ "$3" == *test-repo-build.sh* ]]; then
          mkdir -p "$work_dir/served/good/v1.0.0" "$work_dir/served/older" "$work_dir/served/keys"
          printf '1.0.0\n' > "$work_dir/served/good/latest"
          : > "$work_dir/served/good/v1.0.0/Ardia-1.0.0-linux-x64.rpm"
          : > "$work_dir/served/older/Ardia-0.9.9-linux-x64.rpm"
          : > "$work_dir/served/ardia.asc"
          : > "$work_dir/served/keys/foreign.asc"
          if [ -n "${{mounts[/scripts]:-}}" ]; then
            bash -n "${{mounts[/scripts]}}/rpm/test-repo-build.sh" || exit 2
            echo test-repo-build.sh >> "$SCRIPTS_SEEN"
          fi
        fi
        exit 0
      fi
      if [ "$2" = /install-check.sh ]; then echo "$image" > "$HOME/test-image"; fi
      host_script=${{mounts[$2]:-}}
      [ -n "$host_script" ] || exit 64
      bash -n "$host_script" || exit 2
      echo "bash $2" >> "$SCRIPTS_SEEN"
      exit 0 ;;
    python3)
      echo python3 >> "$SCRIPTS_SEEN"
      exit 0 ;;
    *) image=$1; shift ;;
  esac
done
exit 64
'''
SCRIPTS = {
    'deb-install-test.sh': ('ardia.deb', ['bash -c'] * 2),
    'rpm-install-test.sh': ('ardia.rpm', ['bash -c'] * 2 + ['test-repo-build.sh'] + ['python3', 'bash /install-check.sh'] * 3),
    'flatpak-install-test.sh': ('ardia.flatpak', ['CHECK', 'bash -c'] * 2),
}


def run_with_stub_engine(script, package, root, repo=False, images=(), **env):
    tools = root / 'bin'
    tools.mkdir()
    for name in HOST_TOOLS:
        (tools / name).symlink_to(shutil.which(name))
    engine = tools / 'docker'
    engine.write_text(CONTAINER_ENGINE.format(bash=shutil.which('bash')))
    engine.chmod(0o755)
    if repo:
        (root / package / 'objects').mkdir(parents=True)
        (root / package / 'refs/heads/app/dev.ardia.Ardia/x86_64').mkdir(parents=True)
        (root / package / 'refs/heads/app/dev.ardia.Ardia/x86_64/stable').write_text('0' * 64 + '\n')
        (root / package / 'config').write_text('[core]\nmode=archive-z2\n')
    else:
        (root / package).write_bytes(b'stand-in')
    seen = root / 'seen'
    seen.write_text('')
    mounts = root / 'mounts'
    mounts.write_text('')
    result = subprocess.run(
        ['/usr/bin/env', 'bash', str(script), str(root / package), *images],
        cwd=root,
        env={'PATH': str(tools), 'HOME': str(root), 'SCRIPTS_SEEN': str(seen), 'MOUNTS_SEEN': str(mounts), **env},
        capture_output=True,
        text=True,
        timeout=60,
    )
    return result, seen.read_text().split('\n')[:-1], mounts.read_text().split('\n')[:-1]


def deb_check_function(name):
    with tempfile.TemporaryDirectory() as scratch:
        root = pathlib.Path(scratch)
        result, _, _ = run_with_stub_engine(HERE / 'deb-install-test.sh', 'ardia.deb', root)
        assert result.returncode == 0, result.stdout + result.stderr
        lines = (root / 'ubuntu:24.04.check').read_text().splitlines()
    start = next(i for i, line in enumerate(lines) if line.startswith(f'{name}() {{'))
    if lines[start].endswith('}'):
        return lines[start]
    end = next(i for i in range(start + 1, len(lines)) if lines[i] == '}')
    return '\n'.join(lines[start:end + 1])


def deb_alive(stat, vanish_on_read=False):
    with tempfile.TemporaryDirectory() as scratch:
        proc = pathlib.Path(scratch) / 'proc'
        if stat is not None:
            (proc / '2517').mkdir(parents=True)
            (proc / '2517/stat').write_text(stat)
        vanish = 'rm -f "$VANISH"; ' if vanish_on_read else ''
        script = '\n'.join([
            'set -euo pipefail',
            deb_check_function('alive').replace('/proc/', f'{proc}/'),
            f'cat() {{ {vanish}command cat "$@"; }}',
            f'cut() {{ {vanish}command cut "$@"; }}',
            'if alive 2517; then echo alive; else echo dead; fi',
        ])
        result = subprocess.run([shutil.which('bash'), '-c', script], env={'PATH': os.environ['PATH'], 'VANISH': str(proc / '2517/stat')},
                                capture_output=True, text=True, timeout=30)
        assert result.returncode == 0, result.stdout + result.stderr
        return result.stdout.strip()


MISSING_TOOLS = [name for name in HOST_TOOLS if shutil.which(name) is None]
TOOLS_REQUIRED = os.environ.get('ARDIA_REQUIRE_HOST_TOOLS') == '1'


@unittest.skipIf(MISSING_TOOLS and not TOOLS_REQUIRED, f'no {", ".join(MISSING_TOOLS)} on this host')
class InstallTestScriptTests(unittest.TestCase):
    def setUp(self):
        self.assertEqual(MISSING_TOOLS, [], 'ARDIA_REQUIRE_HOST_TOOLS=1 but the host lacks these tools')

    def test_dnf_cache_only_install_and_mirror_fallback(self):
        command = '''
source "$1" rpm
dnf() {
  echo "$*" >> calls
  if [ "$1" = --cacheonly ]; then return "$offline"; fi
  return "$online"
}
install findutils
install which
'''
        for hit, offline, online, modes in (
            ('true', 0, 1, ['--cacheonly', '--cacheonly']),
            ('true', 1, 0, ['--cacheonly', '--refresh', 'online']),
            ('true', 1, 42, ['--cacheonly', '--refresh']),
            ('false', 1, 0, ['online', 'online']),
        ):
            with self.subTest(hit=hit, offline=offline, online=online), tempfile.TemporaryDirectory() as scratch:
                env = dict(PATH=scratch, ARDIA_TOOLS_READY='1', ARDIA_DNF_CACHE_HIT=hit, offline=str(offline), online=str(online))
                result = subprocess.run([shutil.which('bash'), '-c', command, 'test', HERE / 'install-test-deps.sh'],
                                        cwd=scratch, env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 42 if online == 42 else 0, result.stderr)
                calls = (pathlib.Path(scratch) / 'calls').read_text().splitlines()
                self.assertEqual([next((arg for arg in line.split() if arg in ('--cacheonly', '--refresh')), 'online')
                                  for line in calls], modes)
                for line in calls:
                    self.assertIn('--setopt=tsflags=nodocs', line)
                    self.assertIn('--setopt=keepcache=True', line)
                    self.assertIn('--setopt=install_weak_deps=False', line)
                    self.assertIn('--setopt=max_parallel_downloads=20', line)
                    self.assertIn('--setopt=timeout=10', line)
                    self.assertIn('--setopt=minrate=16384', line)
                    self.assertTrue(line.endswith((' install findutils', ' install which')))

    def test_dnf5_keeps_fedora_download_settings(self):
        with tempfile.TemporaryDirectory() as scratch:
            command = """
source "$1" rpm
dnf5() { :; }
dnf() { echo "$*"; }
install 'libgtk-3.so.0()(64bit)' '(curl or curl-minimal)'
"""
            result = subprocess.run([shutil.which('bash'), '-c', command, 'test', HERE / 'install-test-deps.sh'],
                                    env=dict(PATH=scratch, ARDIA_TOOLS_READY='1'), capture_output=True, text=True, check=True)
            self.assertIn('--setopt=max_parallel_downloads=10', result.stdout)
            self.assertNotIn('--setopt=timeout=', result.stdout)
            self.assertNotIn('--setopt=minrate=', result.stdout)
            self.assertIn('install libgtk-3.so.0()(64bit) (curl or curl-minimal)', result.stdout)

    def test_every_script_the_install_tests_run_in_a_container_parses(self):
        for name, (package, expected) in SCRIPTS.items():
            with self.subTest(name), tempfile.TemporaryDirectory() as scratch:
                result, seen, mounts = run_with_stub_engine(HERE / name, package, pathlib.Path(scratch))
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual(sorted(seen), sorted(expected), result.stdout + result.stderr)
                if name == 'deb-install-test.sh':
                    self.assertNotIn('/var/cache/apt/archives', mounts)
                else:
                    self.assertIn('/install-test-deps.sh', mounts)

    def test_rpm_preparation_reuses_tools_or_falls_back_to_the_same_image(self):
        for status in ('0', '1'):
            with self.subTest(status=status), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                result, seen, _ = run_with_stub_engine(
                    HERE / 'rpm-install-test.sh', 'ardia.rpm', root, images=['fedora:43'],
                    ARDIA_RPM_PREPARE_TOOLS='1', ARDIA_RPM_CACHE_MOUNT='cache:/var/cache/libdnf5', COMMIT_RESULT=status)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn('bash /deps.sh', seen)
                self.assertEqual(seen.count('bash /install-check.sh'), 1)
                image = (root / 'test-image').read_text().strip()
                if status == '0':
                    self.assertRegex(image, r'^ardia-rpm-test-[0-9]+-tools$')
                else:
                    self.assertEqual(image, 'fedora:43')

    def test_rpm_prepared_wait_file_joins_and_propagates_failure(self):
        for status in ('0', '1'):
            with self.subTest(status=status), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                wait_file = root / 'distro.status'
                log_file = root / 'distro.log'
                log_file.write_text('prepared container log\n', encoding='utf-8')
                wait_file.write_text(f'{status}\n', encoding='utf-8')
                result, seen, _ = run_with_stub_engine(
                    HERE / 'rpm-install-test.sh', 'ardia.rpm', root, images=['ardia-install-rpm-alma'],
                    ARDIA_PREFETCHED_IMAGES='ardia-install-rpm-alma python:3.13-alpine',
                    ARDIA_RPM_PREPARED_WAIT_FILE=str(wait_file),
                    ARDIA_RPM_PREPARED_LOG=str(log_file))
                self.assertIn('prepared container log', result.stdout)
                if status == '0':
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertEqual(seen.count('bash /install-check.sh'), 1)
                else:
                    self.assertNotEqual(result.returncode, 0)
                    self.assertEqual(seen.count('bash /install-check.sh'), 0)

    def test_repo_build_waits_for_older_status_and_fails_if_older_build_failed(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            stub_bin = root / 'bin'
            stub_bin.mkdir()
            calls = root / 'calls.log'
            for name, body in {
                'rpm': '#!/usr/bin/env bash\nif [ "$3" = "%{ARCH}" ]; then echo x86_64; else echo 0.2.53~nightly.2; fi\n',
            }.items():
                p = stub_bin / name
                p.write_text(body, encoding='utf-8')
                p.chmod(0o755)
            rpm_dir = root / 'rpm'
            rpm_dir.mkdir()
            shutil.copy2(HERE / 'rpm/test-repo-build.sh', rpm_dir / 'test-repo-build.sh')
            for name in ('ardia.repo', 'ardia-zypper.repo'):
                (rpm_dir / name).write_text('[ardia]\n', encoding='utf-8')
            for name, body in {
                'new-signing-key.sh': f'#!/usr/bin/env bash\necho "keygen $*" >> "{calls}"\ntouch "$2" "$4"\n',
                'sign-release.sh': f'#!/usr/bin/env bash\necho "sign $*" >> "{calls}"\n',
            }.items():
                p = rpm_dir / name
                p.write_text(body, encoding='utf-8')
                p.chmod(0o755)
            older_status = root / 'older.status'
            older_status.write_text('1\n', encoding='utf-8')
            (root / 'new.rpm').write_text('rpm', encoding='utf-8')
            env = {**os.environ, 'PATH': f'{stub_bin}:{os.environ["PATH"]}', 'ARDIA_RPM_OLDER_STATUS': str(older_status)}
            result = subprocess.run(
                [shutil.which('bash'), str(rpm_dir / 'test-repo-build.sh'), str(root / 'new.rpm'), str(root / 'older.rpm'), str(root / 'out')],
                capture_output=True, text=True, env=env, timeout=30)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('older build failed before signing', result.stderr)
            recorded = calls.read_text(encoding='utf-8')
            self.assertEqual(recorded.count('keygen '), 2)
            self.assertIn('/out/good/v0.2.53-nightly.2', recorded)
            self.assertIn('/out/foreign/v0.2.53-nightly.2', recorded)
            self.assertNotIn('/out/older', recorded)

    def test_linux_workflow_distro_prep_aborts_before_commit_on_run_failure(self):
        workflow = (HERE.parent.parent / '.github/workflows/linux.yml').read_text(encoding='utf-8')
        match = re.search(
            r'            prepared="ardia-install-\$SUITE"\n'
            r'([\s\S]*?)'
            r'            distro_pid=\$!',
            workflow,
        )
        self.assertIsNotNone(match, 'missing distro_pid block in linux.yml')
        block = '\n'.join(line[10:] if line.startswith('          ') else line for line in match.group(0).splitlines())
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            stub_bin = root / 'bin'
            stub_bin.mkdir()
            calls = root / 'docker.log'
            docker = stub_bin / 'docker'
            docker.write_text(
                f'#!/usr/bin/env bash\necho "$1" >> "{calls}"\n'
                'if [ "$1" = "run" ]; then exit 42; fi\nexit 0\n',
                encoding='utf-8',
            )
            docker.chmod(0o755)
            logs = root / 'logs'
            logs.mkdir()
            script = (
                'set -euo pipefail\n'
                f'logs="{logs}"\nSUITE=rpm-alma\nFAMILY=rpm\nimage=almalinux:9\nmount=/tmp:/tmp\nARDIA_DNF_CACHE_HIT=false\n'
                f'{block}\n'
                'wait "$distro_pid" || true\n'
            )
            env = {**os.environ, 'PATH': f'{stub_bin}:{os.environ["PATH"]}'}
            result = subprocess.run([shutil.which('bash'), '-c', script], capture_output=True, text=True, env=env, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual((logs / 'distro.status').read_text(encoding='utf-8').strip(), '42')
            docker_calls = calls.read_text(encoding='utf-8').splitlines()
            self.assertIn('run', docker_calls)
            self.assertNotIn('commit', docker_calls)

    def test_host_older_rpm_helper_aborts_under_or_list_when_rpm2cpio_fails(self):
        source = (HERE / 'rpm-install-test.sh').read_text(encoding='utf-8')
        match = re.search(r'    build_older_on_host\(\) \{\n([\s\S]*?)\n    \}', source)
        self.assertIsNotNone(match, 'missing build_older_on_host in rpm-install-test.sh')
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            stub_bin = root / 'bin'
            stub_bin.mkdir()
            packaged = root / 'packaged'
            for name, body in {
                'rpm': '#!/usr/bin/env bash\necho 0.2.53~nightly.2\n',
                'rpm2cpio': '#!/usr/bin/env bash\nexit 42\n',
                'cpio': (
                    '#!/usr/bin/env bash\n'
                    'mkdir -p usr/lib/ardia usr/share/ardia/apparmor\n'
                    'printf bin > usr/lib/ardia/ardia\n'
                    'printf "profile ardia /usr/lib/ardia/ardia {}\\n" > usr/share/ardia/apparmor/ardia\n'
                ),
                'python3': f'#!/usr/bin/env bash\ntouch "{packaged}"\n',
            }.items():
                p = stub_bin / name
                p.write_text(body, encoding='utf-8')
                p.chmod(0o755)
            work = root / 'work'
            work.mkdir()
            script = (
                'set -euo pipefail\n'
                f'rpm_file="{root}/new.rpm"\nwork="{work}"\nhere="{root}"\ncpu=x64\n'
                f'{match.group(0)}\n'
                'rc=0\n'
                'build_older_on_host || rc=$?\n'
                'echo "$rc"\n'
            )
            env = {**os.environ, 'PATH': f'{stub_bin}:{os.environ["PATH"]}'}
            result = subprocess.run([shutil.which('bash'), '-c', script], capture_output=True, text=True, env=env, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(result.stdout.strip().splitlines()[-1], '42', result.stdout + result.stderr)
            self.assertFalse(packaged.exists())

    def test_deb_apt_archives_are_kept_separately_for_each_image(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            cache = root / 'apt archives'
            result, _, _ = run_with_stub_engine(HERE / 'deb-install-test.sh', 'ardia.deb', root, ARDIA_DEB_APT_CACHE_DIR=str(cache))
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            for image in ('debian:13', 'ubuntu:24.04'):
                archives = cache / image.replace(':', '-')
                self.assertEqual((root / f'{image}.cache').read_text().strip(), str(archives.resolve()))
                self.assertTrue(archives.is_dir())
                check = (root / f'{image}.check').read_text()
                setup, install = check.split('apt-get update -qq')
                self.assertIn('force-unsafe-io > /etc/dpkg/dpkg.cfg.d/99-unsafe-io', setup)
                self.assertIn('rm -f /etc/apt/apt.conf.d/docker-clean', setup)
                self.assertIn('APT::Keep-Downloaded-Packages "true";', setup.splitlines())
                self.assertIn('Binary::apt::APT::Keep-Downloaded-Packages "true";', setup.splitlines())
                self.assertLess(install.index('apt-get satisfy'), install.index('snapshot >/tmp/before'))
                self.assertIn('diff -u /tmp/before /tmp/after', install)

    def test_the_deb_browser_counts_as_alive_only_while_its_stat_reads_a_live_state(self):
        self.assertEqual(deb_alive('2517 (ardia) S 1 2517 2517 0 -1\n'), 'alive')
        self.assertEqual(deb_alive('2517 (ardia) Z 1 2517 2517 0 -1\n'), 'dead')
        self.assertEqual(deb_alive(None), 'dead')
        self.assertEqual(deb_alive('2517 (Web (Content) x) R 1 2517\n'), 'alive')
        self.assertEqual(deb_alive('2517 (Web (Content) x) Z 1 2517\n'), 'dead')

    def test_a_deb_browser_reaped_while_its_stat_is_read_counts_as_stopped(self):
        self.assertEqual(deb_alive('2517 (ardia) S 1 2517 2517 0 -1\n', vanish_on_read=True), 'dead')

    def test_the_deb_suite_trusts_the_first_sigterm_exit_it_sees(self):
        script = '\n'.join([
            'set -euo pipefail',
            'fail() { echo "FAIL $*"; exit 1; }',
            deb_check_function('stop_browser'),
            'checks=0',
            'alive() { checks=$((checks + 1)); [ "$checks" -gt 1 ]; }',
            'kill() { :; }',
            'wait() { :; }',
            'sleep() { :; }',
            'stop_browser 2517 /dev/null',
            'echo "stopped after $checks check"',
        ])
        result = subprocess.run([shutil.which('bash'), '-c', script], capture_output=True, text=True, timeout=30)
        self.assertEqual((result.returncode, result.stdout.strip()), (0, 'stopped after 1 check'), result.stdout + result.stderr)

    def test_no_shell_script_checks_a_process_proc_file_before_reading_it(self):
        repo = HERE.parent.parent
        listed = subprocess.run(['git', '-C', str(repo), 'ls-files', '-z', 'scripts', '.github', 'apps', 'packages', 'engine/patches'],
                                capture_output=True, check=True).stdout.decode().split('\0')
        racy = re.compile(r'\[\[? +-[a-z] +"?/proc/\$')
        found = []
        for name in filter(None, listed):
            path = repo / name
            if path.suffix not in ('.sh', '.bash', '.yml', '.yaml', '') or not path.is_file():
                continue
            text = path.read_bytes()
            if b'\0' in text[:1024]:
                continue
            for number, line in enumerate(text.decode(errors='replace').splitlines(), 1):
                if racy.search(line):
                    found.append(f'{name}:{number}: {line.strip()}')
        self.assertEqual(found, [], 'read /proc/<pid>/ files once and treat a failed read as a gone process')

    @unittest.skipUnless(pathlib.Path('/proc/self/stat').exists(), 'needs /proc')
    def test_the_deb_suite_stops_a_browser_that_exits_on_sigterm(self):
        script = '\n'.join([
            'set -euo pipefail',
            'fail() { echo "FAIL $*"; exit 1; }',
            deb_check_function('alive'),
            deb_check_function('stop_browser'),
            'log=$(mktemp)',
            'bash -c "trap \'exit 0\' TERM; while :; do sleep 0.05; done" >"$log" 2>&1 &',
            'child=$!',
            'sleep 0.2',
            'stop_browser "$child" "$log"',
            'alive "$child" && fail "still alive"',
            'echo stopped',
        ])
        result = subprocess.run([shutil.which('bash'), '-c', script], capture_output=True, text=True, timeout=30)
        self.assertEqual((result.returncode, result.stdout.strip()), (0, 'stopped'), result.stdout + result.stderr)

    @unittest.skipIf([name for name in ('sha256sum', 'timeout') if shutil.which(name) is None] and not TOOLS_REQUIRED,
                     'needs sha256sum and timeout')
    def test_release_bundles_without_running_containers_and_drops_failed_or_empty_bundles(self):
        for failure in ('none', 'bundle', 'empty'):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                (root / 'repo').mkdir()
                scripts = root / 'scripts/linux'
                scripts.mkdir(parents=True)
                (scripts / 'linux_formats.py').write_text('''
import os, pathlib, sys
assert sys.argv[1:-1] == ['bundle-flatpak', '--cpu', 'x64', '--repo', 'repo', '--destination']
pathlib.Path(sys.argv[-1]).write_bytes(b'' if os.environ['FAIL'] == 'empty' else b'bundle')
sys.exit(int(os.environ['FAIL'] == 'bundle'))
''')
                package = root / 'Ardia-0.3.0-linux-x64.flatpak'
                checksum = root / (package.name + '.sha256')
                checksum.write_text('stale')
                env = dict(os.environ, CPU='x64', VERSION='0.3.0', GITHUB_RUN_ID='42', GITHUB_STEP_SUMMARY=str(root / 'summary'),
                           FAIL=failure)
                result = subprocess.run([HERE / 'bundle-release.sh', 'repo', '.'], cwd=root, env=env,
                                        capture_output=True, text=True, timeout=15)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                provenance = (root / 'flatpak-provenance.txt').read_text()
                if failure == 'none':
                    digest = hashlib.sha256(package.read_bytes()).hexdigest()
                    self.assertEqual(checksum.read_text(), f'{digest}  {package.name}\n')
                    self.assertEqual(provenance, 'flatpak ' + checksum.read_text())
                    self.assertFalse((root / 'summary').exists())
                else:
                    reason = 'flatpak build-bundle failed'
                    self.assertFalse(package.exists())
                    self.assertFalse(checksum.exists())
                    self.assertEqual(provenance, f'flatpak dropped: {reason} in run 42\n')
                    self.assertIn(f'::error::{reason} in run 42', result.stdout)
                    self.assertIn(f'({reason} in run 42)', (root / 'summary').read_text())

    @unittest.skipUnless(shutil.which('flatpak'), 'needs flatpak')
    def test_release_bundles_the_exported_flatpak_and_writes_its_checksum(self):
        for cpu, arch in (('x64', 'x86_64'), ('arm64', 'aarch64')):
            with self.subTest(cpu), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                build = root / 'build'
                (build / 'files').mkdir(parents=True)
                (build / 'export').mkdir()
                (build / 'metadata').write_text(f'[Application]\nname=dev.ardia.Ardia\nruntime=org.freedesktop.Platform/{arch}/25.08\n')
                repo = root / 'repo'
                subprocess.run(['flatpak', 'build-export', f'--arch={arch}', repo, build, 'stable'], check=True, stdout=subprocess.DEVNULL)
                scripts = root / 'scripts/linux'
                scripts.mkdir(parents=True)
                (scripts / 'linux_formats.py').symlink_to(HERE / 'linux_formats.py')
                env = dict(os.environ, CPU=cpu, VERSION='0.3.0', GITHUB_RUN_ID='42', GITHUB_STEP_SUMMARY=str(root / 'summary'))
                parallel = all(shutil.which(tool) for tool in ('cc', 'ostree')) and pathlib.Path('/usr/include/lzma.h').is_file()
                if parallel:
                    env['ARDIA_FLATPAK_PARALLEL_XZ'] = '1'
                result = subprocess.run([HERE / 'bundle-release.sh', repo, root], cwd=root, env=env, check=True, timeout=30,
                                        text=True, capture_output=True)
                if parallel:
                    self.assertIn(f'Verified parallel XZ bundle for app/dev.ardia.Ardia/{arch}/stable', result.stderr)
                package = root / f'Ardia-0.3.0-linux-{cpu}.flatpak'
                self.assertGreater(package.stat().st_size, 0)
                subprocess.run(['sha256sum', '--check', package.name + '.sha256'], cwd=root, check=True)
                self.assertEqual((root / 'flatpak-provenance.txt').read_text(), 'flatpak ' + (root / (package.name + '.sha256')).read_text())

    def test_the_flatpak_test_initializes_the_system_repo_for_fedora(self):
        script = (HERE / 'flatpak-install-test.sh').read_text()
        self.assertIn('flatpak remote-add --system --if-not-exists flathub', script)

    def test_the_flatpak_test_installs_a_bundle_or_an_exported_repo(self):
        for package, repo, guest, absent in (('ardia.flatpak', False, '/pkg/ardia.flatpak', '/pkg/ardia-repo'),
                                             ('flatpak-repo', True, '/pkg/ardia-repo', '/pkg/ardia.flatpak')):
            with self.subTest(package), tempfile.TemporaryDirectory() as scratch:
                result, _, mounts = run_with_stub_engine(HERE / 'flatpak-install-test.sh', package, pathlib.Path(scratch), repo=repo)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn(guest, mounts)
                self.assertNotIn(absent, mounts)

    def test_the_flatpak_test_names_what_keeps_ardia_running_after_quit(self):
        script = (HERE / 'flatpak-install-test.sh').read_text()
        with tempfile.TemporaryDirectory() as scratch:
            _, _, mounts = run_with_stub_engine(HERE / 'flatpak-install-test.sh', 'ardia.flatpak', pathlib.Path(scratch))
        self.assertIn('/quit-hang-report.sh', mounts)
        hangs = [line for line in script.splitlines() if 'was still running 30 seconds after' in line]
        self.assertEqual(len(hangs), 2, 'the first run and each Widevine run check their quit')
        for line in hangs:
            self.assertRegex(line, r'quit_hung "\$(box|drm)/[^"]*exited"; fail ')
        for hang, exit_check in (('still running 30 seconds after quit', 'Ardia exited with $exited after quit'),
                                 ('still running 30 seconds after the Widevine', 'Ardia exited with $exited after the Widevine')):
            self.assertLess(script.index(hang), script.index(exit_check),
                            'a run that keeps going after quit writes no exit marker, so the hang report must come before the exit check')
        self.assertIn('flatpak ps --columns=instance,pid,child-pid,application', script)
        self.assertIn('bash /quit-hang-report.sh', script)

    def test_the_quit_hang_report_names_each_stuck_process_and_thread(self):
        with tempfile.TemporaryDirectory() as scratch:
            proc = pathlib.Path(scratch)

            def process(pid, ppid, args, threads):
                folder = proc / str(pid)
                (folder / 'task').mkdir(parents=True)
                (folder / 'cmdline').write_bytes(b'\0'.join(arg.encode() for arg in args) + b'\0')
                (folder / 'stat').write_text(f'{pid} ({args[0].rsplit("/", 1)[-1][:15]}) S {ppid} 1 1 0 -1\n')
                for tid, name, state, wchan in threads:
                    task = folder / 'task' / str(tid)
                    task.mkdir()
                    (task / 'comm').write_text(name + '\n')
                    (task / 'stat').write_text(f'{tid} ({name}) {state} {ppid} 1 1 0 -1\n')
                    (task / 'wchan').write_text(wchan)

            process(40, 1, ['/app/lib/ardia/ardia', '--ozone-platform=x11'], [(40, 'ardia', 'S', 'futex_wait_queue'), (52, 'Chrome_IOThread', 'D', 'do_epoll_wait')])
            process(61, 40, ['/app/bin/zypak-helper', 'child', '/app/lib/ardia/ardia', '--type=zygote'], [(61, 'zypak-helper', 'S', 'do_wait')])
            process(77, 1, ['/usr/bin/Xvfb', ':99'], [(77, 'Xvfb', 'S', 'ep_poll')])
            result = subprocess.run(['bash', str(HERE / 'quit-hang-report.sh')], env={**os.environ, 'PROC_ROOT': str(proc)}, capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn('process 40 parent 1 state S threads 2: /app/lib/ardia/ardia --ozone-platform=x11', result.stdout)
            self.assertIn('  thread 52 Chrome_IOThread state D waits in do_epoll_wait', result.stdout)
            self.assertIn('process 61 parent 40 state S threads 1: /app/bin/zypak-helper child', result.stdout)
            self.assertNotIn('Xvfb', result.stdout)
            for folder in (40, 61):
                shutil.rmtree(proc / str(folder))
            result = subprocess.run(['bash', str(HERE / 'quit-hang-report.sh')], env={**os.environ, 'PROC_ROOT': str(proc)}, capture_output=True, text=True, timeout=30)
            self.assertIn('no process matches', result.stdout)

    def test_the_flatpak_test_refuses_a_folder_without_the_stable_app_ref(self):
        with tempfile.TemporaryDirectory() as scratch:
            empty = pathlib.Path(scratch) / 'empty'
            empty.mkdir()
            no_stable = pathlib.Path(scratch) / 'no-stable'
            (no_stable / 'objects').mkdir(parents=True)
            (no_stable / 'refs/heads/app/dev.ardia.Ardia/x86_64').mkdir(parents=True)
            (no_stable / 'config').write_text('[core]\nmode=archive-z2\n')
            for folder in (empty, no_stable):
                with self.subTest(folder.name):
                    result = subprocess.run(['bash', str(HERE / 'flatpak-install-test.sh'), str(folder)], capture_output=True, text=True, timeout=60)
                    self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                    self.assertIn('is not an OSTree repository with app/dev.ardia.Ardia/x86_64/stable', result.stderr)

    def test_the_stub_engine_rejects_a_stray_brace_in_a_container_script(self):
        for name, (package, _) in SCRIPTS.items():
            with self.subTest(name), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                broken = root / name
                shutil.copy2(HERE / 'widevine-check.html', root / 'widevine-check.html')
                shutil.copy2(HERE / 'install-test-deps.sh', root / 'install-test-deps.sh')
                text = (HERE / name).read_text()
                if "\ncheck='\n" in text:
                    broken.write_text(text.replace("\ncheck='\n", "\ncheck='\n}\n", 1))
                else:
                    shutil.copytree(HERE / 'rpm', root / 'rpm')
                    broken.write_text(text)
                    check_file = root / 'rpm/install-check.sh'
                    check_file.write_text(check_file.read_text().replace('set -euo pipefail\n', 'set -euo pipefail\n}\n', 1))
                result, _, _ = run_with_stub_engine(broken, package, root)
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn("syntax error near unexpected token `}'", result.stdout + result.stderr)

    def test_flatpak_control_driver_retries_transient_startup_timeouts(self):
        script = (HERE / 'flatpak-install-test.sh').read_text()
        match = re.search(r'cat >"\$box/control\.py" <<"PY"\n(.*?)\nPY\n', script, re.S)
        self.assertIsNotNone(match)
        control_source = match.group(1).replace('\'"\'"\'', "'")
        with tempfile.TemporaryDirectory() as scratch:
            box = pathlib.Path(scratch)
            control = box / 'control.py'
            control.write_text(control_source)
            sock_path = box / 'ArdiaControl.sock'
            server = socket.socket(socket.AF_UNIX)
            server.bind(str(sock_path))
            server.listen(1)
            seen = []

            def serve():
                conn, _ = server.accept()
                with conn, conn.makefile('r') as reader:
                    counts = {'hello': 0, 'status': 0}
                    for line in reader:
                        req = json.loads(line)
                        method = req['method']
                        seen.append(method)
                        if method in counts:
                            counts[method] += 1
                            if counts[method] == 1:
                                reply = {'id': req['id'], 'error': {'code': 'failed', 'message': "Ardia didn't answer in time; the request may still run."}}
                            elif method == 'hello':
                                reply = {'id': req['id'], 'result': {'app': 'Ardia', 'version': '0.2.51', 'protocol': 4}}
                            else:
                                reply = {'id': req['id'], 'result': {'started': True, 'windows': 1}}
                        elif method == 'new_tab':
                            reply = {'id': req['id'], 'result': {'tab': 'tab-1'}}
                        elif method == 'list_tabs':
                            tabs = [
                                {'id': 'tab-1', 'url': 'file://' + str(box / 'page.html'), 'title': 'ardia', 'loading': False},
                                {'id': 'tab-2', 'url': 'file://' + str(box / 'second.html'), 'title': 'second', 'loading': False},
                            ]
                            reply = {'id': req['id'], 'result': tabs}
                        elif method == 'quit':
                            reply = {'id': req['id'], 'result': {'quitting': True}}
                        else:
                            reply = {'id': req['id'], 'result': {}}
                        conn.sendall((json.dumps(reply) + '\n').encode())
                        if method == 'quit':
                            break
                server.close()

            worker = threading.Thread(target=serve, daemon=True)
            worker.start()
            (box / 'second').write_text('')
            (box / 'quit').write_text('')
            result = subprocess.run(['python3', str(control), str(box), str(sock_path)], capture_output=True, text=True, timeout=30)
            worker.join(timeout=5)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr + (box / 'failed').read_text() if (box / 'failed').exists() else result.stdout + result.stderr)
            self.assertEqual(seen.count('hello'), 2)
            self.assertEqual(seen.count('status'), 2)
            self.assertTrue((box / 'loaded').exists())
            self.assertTrue((box / 'quitting').exists())


if __name__ == '__main__':
    unittest.main()
