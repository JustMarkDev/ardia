#!/usr/bin/env python3
import argparse
import concurrent.futures
import datetime
import hashlib
import json
import os
import pathlib
import platform
import re
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
CHECKOUT = HERE.parents[1]
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE))
import runtime_files

TABLES = {'x64': CHECKOUT / 'packages/ardiacore/prebuilt-engines-linux.tsv',
          'arm64': CHECKOUT / 'packages/ardiacore/prebuilt-engines-linux-arm64.tsv'}
HOST_CPUS = {'x86_64': 'x64', 'amd64': 'x64', 'aarch64': 'arm64', 'arm64': 'arm64'}
CROSS_PREFIXES = {'x64': 'x86_64-linux-gnu-', 'arm64': 'aarch64-linux-gnu-'}
CROSS_PACKAGES = {'x64': 'binutils-x86-64-linux-gnu', 'arm64': 'binutils-aarch64-linux-gnu'}
DEFAULT_REPO = 'ardia-browser/ardia'
LOCK_WAIT = '30'
HEX40 = re.compile(r'^[0-9a-f]{40}$')


class PublishError(Exception):
    pass


class LockBusy(PublishError):
    pass


def say(message):
    print(message, file=sys.stderr, flush=True)


def git(*args, cwd=CHECKOUT, env=None, check=True):
    result = subprocess.run(['git', *args], cwd=cwd, env=env, text=True, capture_output=True)
    if check and result.returncode != 0:
        raise PublishError(f'git {" ".join(args)} failed: {result.stderr.strip()}')
    return result


def sha256(path):
    digest = hashlib.sha256()
    with path.open('rb') as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b''):
            digest.update(chunk)
    return digest.hexdigest()


def utc(timestamp):
    return datetime.datetime.fromtimestamp(timestamp, datetime.timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


def is_git_checkout(source):
    result = git('rev-parse', '--show-toplevel', cwd=source, check=False)
    return result.returncode == 0 and pathlib.Path(result.stdout.strip()).resolve() == source


def key_script(checkout):
    return checkout / 'engine/engine-key.sh'


def key_paths(source):
    script = key_script(source)
    if not script.is_file():
        raise PublishError(f'{source} has no engine/engine-key.sh')
    result = subprocess.run([str(script), '--platform', 'linux', '--paths'], text=True, capture_output=True)
    paths = result.stdout.split()
    if result.returncode != 0 or not paths:
        raise PublishError(f'{script} --paths failed: {result.stderr.strip()}')
    return paths


def commit_key(checkout, commit, env=None):
    result = subprocess.run([str(key_script(checkout)), '--platform', 'linux', commit], cwd=checkout, env=env, text=True, capture_output=True)
    return result.stdout.strip() if result.returncode == 0 else ''


def contents_key(source, paths):
    paths = [path for path in paths if not path.startswith(':')]
    absent = [path for path in paths if not (source / path).exists()]
    if absent:
        raise PublishError(f'{source} has no ' + ', '.join(absent))
    with tempfile.TemporaryDirectory(prefix='ardia-engine-key-') as scratch:
        repo = pathlib.Path(scratch) / 'objects.git'
        git('init', '-q', '--bare', str(repo))
        env = dict(os.environ, GIT_INDEX_FILE=str(pathlib.Path(scratch) / 'index'))
        git(f'--git-dir={repo}', f'--work-tree={source}', 'add', '-A', '--', *paths, cwd=source, env=env)
        tree = git(f'--git-dir={repo}', 'write-tree', cwd=source, env=env).stdout.strip()
        key = commit_key(source, tree, env=dict(env, GIT_DIR=str(repo)))
        if not key:
            raise PublishError(f'engine/engine-key.sh found no engine key for the copy at {source}')
        return key


def engine_identity(source):
    paths = key_paths(source)
    if is_git_checkout(source):
        if git('status', '--porcelain', '--', *paths, cwd=source).stdout.strip():
            raise PublishError(f'{", ".join(paths)} in {source} have uncommitted changes: commit them, rebuild, then publish')
        key = commit_key(source, 'HEAD')
        if not key:
            raise PublishError(f'engine/engine-key.sh found no engine key for {source}')
        return key, git('rev-parse', 'HEAD', cwd=source).stdout.strip()
    key = contents_key(source, paths)
    marker = source.parent / (source.name + '.commit')
    if not marker.is_file():
        say(f'warning: {source} is not a git checkout and has no {marker.name}; source_commit is null')
        return key, None
    commit = marker.read_text().strip()
    known = git('rev-parse', '--verify', '--quiet', f'{commit}^{{commit}}', check=False)
    if known.returncode != 0:
        say(f'warning: {marker} names {commit}, which this checkout does not have; source_commit is null')
        return key, None
    recorded = commit_key(CHECKOUT, known.stdout.strip())
    if recorded != key:
        say(f'warning: {marker} names {commit[:12]}, whose engine key is {recorded[:12] or "missing"}, not the copy\'s {key[:12]}; source_commit is null')
        return key, None
    return key, known.stdout.strip()


def chromium_version(out, source):
    version_file = out.parent.parent / 'chrome/VERSION'
    if version_file.is_file():
        fields = dict(line.split('=', 1) for line in version_file.read_text().split() if '=' in line)
        if all(key in fields for key in ('MAJOR', 'MINOR', 'BUILD', 'PATCH')):
            return '.'.join(fields[key] for key in ('MAJOR', 'MINOR', 'BUILD', 'PATCH'))
    env = source / 'engine/patches/build/env.sh'
    match = re.search(r'^export CHROMIUM_VERSION=(\S+)$', env.read_text(), re.M) if env.is_file() else None
    if match is None:
        raise PublishError(f'no Chromium version in {version_file} or {env}')
    return match.group(1)


def host_cpu(machine=None):
    return HOST_CPUS.get((machine or platform.machine()).lower())


def binutils(cpu, machine=None):
    prefix = '' if host_cpu(machine) == cpu else CROSS_PREFIXES[cpu]
    return {'strip': prefix + 'strip', 'objcopy': prefix + 'objcopy'}


def require_binutils(cpu, tools):
    missing = [tool for tool in tools.values() if not shutil.which(tool)]
    if missing:
        raise PublishError(f'{", ".join(missing)} not found: a {cpu} engine on this host needs {CROSS_PACKAGES[cpu]}')


def target_cpu(args_gn_text, machine=None):
    match = re.search(r'^\s*target_cpu\s*=\s*"([^"]*)"', args_gn_text, re.M)
    return match.group(1) if match else host_cpu(machine)


def check_machines(engine, cpu):
    wanted = runtime_files.ELF_MACHINES[cpu]
    wrong = [str(path.relative_to(engine)) for path in runtime_files.elf_files(engine) if runtime_files.elf_machine(path) != wanted]
    if wrong:
        raise PublishError(f'{", ".join(wrong)} not built for {cpu}: refusing to pack them as a {cpu} engine')
    try:
        runtime_files.check_page_sizes(runtime_files.elf_files(engine), cpu)
    except ValueError as error:
        raise PublishError(str(error)) from error


def stage_from_out(out, source, stage, cpu):
    args_gn = out / 'args.gn'
    if not args_gn.is_file():
        raise PublishError(f'no args.gn in {out}')
    built_for = target_cpu(args_gn.read_text())
    if built_for != cpu:
        raise PublishError(f'{out} is built for target_cpu {built_for or "unknown"}, not {cpu}')
    engine = stage / runtime_files.archive_root(cpu)
    runtime_files.copy(out, engine)
    (engine / 'manifest.json').unlink(missing_ok=True)
    facts = {
        'args_gn_sha256': sha256(args_gn),
        'chromium_version': chromium_version(out, source),
        'built_at': utc((out / 'chrome').stat().st_mtime),
    }
    (stage / 'facts.json').write_text(json.dumps(facts))


def stage_locked(out, source, stage, cpu):
    locked = CHECKOUT / 'scripts/agent/locked'
    env = dict(os.environ, AC_LOCK_ROOT=os.environ.get('AC_LOCK_ROOT', '/tmp'))
    command = [str(locked), 'chromium', '--wait', LOCK_WAIT, '--', sys.executable, str(pathlib.Path(__file__).resolve()),
               '--stage-into', str(stage), '--out', str(out), '--source', str(source), '--cpu', cpu]
    result = subprocess.run(command, env=env)
    if result.returncode == 75:
        raise LockBusy('the chromium lock is held (a build is running): publish once it finishes')
    if result.returncode != 0:
        raise PublishError(f'staging from {out} failed (exit {result.returncode})')
    return json.loads((stage / 'facts.json').read_text())


def read_build_id(path):
    notes = subprocess.run(['readelf', '-n', str(path)], text=True, capture_output=True, check=True).stdout
    match = re.search(r'Build ID:\s*([0-9a-f]+)', notes)
    return match.group(1) if match else None


def build_id(path):
    found = read_build_id(path)
    if found is None:
        raise PublishError(f'{path} has no GNU build id')
    return found


def keep_symbols(engine, into, tools):
    kept = []
    for path in runtime_files.strippable(engine):
        found = read_build_id(path)
        if found is None:
            say(f'{path.name} has no GNU build id: its symbols are not kept')
            continue
        target = into / '.build-id' / found[:2] / f'{found[2:]}.debug'
        target.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run([tools['objcopy'], '--only-keep-debug', str(path), str(target)], check=True)
        kept.append({'file': path.name, 'build_id': found})
    (into / 'symbols.json').write_text(json.dumps(sorted(kept, key=lambda entry: entry['file']), indent=2) + '\n')
    when = (engine / 'chrome').stat().st_mtime_ns
    for path in [into, *into.rglob('*')]:
        os.utime(path, ns=(when, when))


def strip(engine, tools):
    for path in runtime_files.strippable(engine):
        mode = path.stat().st_mode
        subprocess.run([tools['strip'], '--strip-unneeded', str(path)], check=True)
        path.chmod(mode)


def write_archive(stage, destination, root):
    partial = destination.with_name('.' + destination.name + '.partial')
    with partial.open('xb') as handle:
        tar = subprocess.Popen(['tar', '--sort=name', '--owner=0', '--group=0', '--numeric-owner', '-C', str(stage), '-cf', '-', root], stdout=subprocess.PIPE)
        xz = subprocess.run(['xz', '-T0', '-6', '-c'], stdin=tar.stdout, stdout=handle)
        tar.stdout.close()
        if tar.wait() != 0 or xz.returncode != 0:
            partial.unlink(missing_ok=True)
            raise PublishError(f'could not write {destination}')
    os.replace(partial, destination)


def gh(*args, check=True):
    result = subprocess.run(['gh', *args], text=True, capture_output=True)
    if check and result.returncode != 0:
        raise PublishError(f'gh {" ".join(args)} failed: {result.stderr.strip()}')
    return result


def pending_assets(repo, tag, assets, archive, checksum):
    ours = checksum.read_text().split()[0]
    if archive.name in assets:
        if checksum.name not in assets:
            raise PublishError(f'{tag} already has {archive.name} without its .sha256: check it by hand')
        theirs = gh('release', 'download', tag, '-R', repo, '-p', checksum.name, '-O', '-').stdout.split()
        if not theirs or theirs[0] != ours:
            raise PublishError(f'{tag} already has a different {archive.name}: refusing to replace it')
        say(f'{tag} already has this {archive.name}')
        return []
    if checksum.name in assets:
        raise PublishError(f'{tag} has {checksum.name} but no {archive.name}: check it by hand')
    return [str(archive), str(checksum)]


def has_commit(commit):
    return git('cat-file', '-e', f'{commit}^{{commit}}', cwd=CHECKOUT, check=False).returncode == 0


def tag_commit(repo, tag):
    found = gh('api', f'repos/{repo}/commits/refs/tags/{tag}', '--jq', '.sha', check=False)
    commit = found.stdout.strip()
    if found.returncode != 0 or not HEX40.match(commit):
        raise PublishError(f'could not read the commit {tag} points at in {repo}: {found.stderr.strip()}')
    return commit


def check_tag(repo, tag, key, source_commit):
    commit = tag_commit(repo, tag)
    if commit == source_commit:
        return
    if not has_commit(commit):
        git('fetch', '-q', 'origin', 'main', cwd=CHECKOUT, check=False)
    if not has_commit(commit) and git('rev-parse', '--is-shallow-repository', cwd=CHECKOUT, check=False).stdout.strip() == 'true':
        git('fetch', '-q', '--unshallow', 'origin', 'main', cwd=CHECKOUT, check=False)
    if not has_commit(commit):
        raise PublishError(f'{tag} points at {commit[:12]}, which is not a commit on main: check the tag by hand')
    tagged = commit_key(CHECKOUT, commit)
    if tagged != key:
        raise PublishError(f'{tag} points at {commit[:12]}, whose engine key is {tagged[:12] or "missing"}, not {key[:12]}: refusing to upload into it')


def upload(repo, key, source_commit, pairs, row, cpu):
    tag = runtime_files.release_tag(key)
    view = gh('release', 'view', tag, '-R', repo, '--json', 'assets', check=False)
    if view.returncode != 0:
        if source_commit is None:
            raise PublishError(f'{tag} does not exist and this engine has no recorded source commit to tag: publish from a git checkout')
        notes = f'Prebuilt Linux ArdiaCore engines for engine key {key} (engine/engine-key.sh --platform linux), built from {source_commit}.'
        say(f'creating the prerelease {tag} at {source_commit[:12]} in {repo}')
        created = gh('release', 'create', tag, '-R', repo, '--prerelease', '--latest=false', '--target', source_commit,
                     '--title', f'Engine {key[:12]}', '--notes', notes, check=False)
        if created.returncode != 0:
            say(f'{tag} could not be created ({created.stderr.strip()}); reading the release another job created')
        view = gh('release', 'view', tag, '-R', repo, '--json', 'assets')
    check_tag(repo, tag, key, source_commit)
    assets = {asset['name'] for asset in json.loads(view.stdout).get('assets', [])}
    pending = [path for archive, checksum in pairs for path in pending_assets(repo, tag, assets, archive, checksum)]
    if pending:
        say(f'uploading {", ".join(pathlib.Path(path).name for path in pending)} to {repo} {tag}')
        gh('release', 'upload', tag, '-R', repo, *pending)
    table = TABLES[cpu]
    lines = table.read_text().splitlines() if table.is_file() else []
    rows = [line.split('\t') for line in lines if line.strip()]
    existing = [fields for fields in rows if fields[0] == key]
    if existing and existing[0] != row.split('\t'):
        raise PublishError(f'{table.name} already lists {key[:12]} differently: {chr(9).join(existing[0])}')
    if not existing:
        with table.open('a') as handle:
            handle.write(row + '\n')
        say(f'added {key[:12]} to {table.relative_to(CHECKOUT)}: commit it')


def publish(out, source, dest, repo, do_upload, cpu):
    runtime_files.select(out)
    tools = binutils(cpu)
    require_binutils(cpu, tools)
    key, source_commit = engine_identity(source)
    if not HEX40.match(key):
        raise PublishError(f'unexpected engine key {key!r}')
    if dest is None:
        dest = pathlib.Path(tempfile.mkdtemp(prefix='ardia-linux-engine-'))
    dest.mkdir(parents=True, exist_ok=True)
    archive = dest / runtime_files.archive_name(key, cpu)
    checksum = dest / (archive.name + '.sha256')
    symbols = dest / runtime_files.symbols_name(key, cpu)
    symbols_checksum = dest / (symbols.name + '.sha256')
    for path in (archive, checksum, symbols, symbols_checksum):
        if path.exists():
            raise PublishError(f'refusing to overwrite {path}')
    say(f'engine key {key} from {source_commit or "an unrecorded commit"}')
    with tempfile.TemporaryDirectory(prefix='ardia-engine-stage-') as scratch, tempfile.TemporaryDirectory(prefix='ardia-engine-symbols-') as symbols_scratch:
        stage = pathlib.Path(scratch)
        facts = stage_locked(out, source, stage, cpu)
        engine = stage / runtime_files.archive_root(cpu)
        check_machines(engine, cpu)
        unstripped = (engine / 'chrome').stat().st_size
        symbols_stage = pathlib.Path(symbols_scratch)
        keep_symbols(engine, symbols_stage / runtime_files.symbols_root(cpu), tools)
        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
            symbols_future = pool.submit(write_archive, symbols_stage, symbols, runtime_files.symbols_root(cpu))
            strip(engine, tools)
            runtime_files.check_shared_wayland(engine)
            chrome = engine / 'chrome'
            manifest = {
                'format': runtime_files.MANIFEST_FORMAT,
                'engine_key': key,
                'source_commit': source_commit,
                'target_os': runtime_files.TARGET_OS,
                'target_cpu': cpu,
                'chromium_version': facts['chromium_version'],
                'args_gn_sha256': facts['args_gn_sha256'],
                'chrome_sha256': sha256(chrome),
                'chrome_build_id': build_id(chrome),
                'built_at': facts['built_at'],
                'packaged_at': utc(datetime.datetime.now(datetime.timezone.utc).timestamp()),
            }
            (engine / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
            say(f'chrome {unstripped} bytes, {chrome.stat().st_size} stripped')
            write_archive(stage, archive, runtime_files.archive_root(cpu))
            symbols_future.result()
    digest = sha256(archive)
    checksum.write_text(f'{digest}  {archive.name}\n')
    symbols_checksum.write_text(f'{sha256(symbols)}  {symbols.name}\n')
    row = f'{key}\t{runtime_files.release_tag(key)}\t{digest}'
    say(f'{archive.name}: {archive.stat().st_size} bytes; {symbols.name}: {symbols.stat().st_size} bytes')
    if do_upload:
        upload(repo, key, source_commit, [(archive, checksum), (symbols, symbols_checksum)], row, cpu)
    print(archive)
    print(row)


def main():
    parser = argparse.ArgumentParser(prog='publish-engine.sh')
    parser.add_argument('--out', type=pathlib.Path, required=True)
    parser.add_argument('--source', type=pathlib.Path, required=True)
    parser.add_argument('--dest', type=pathlib.Path)
    parser.add_argument('--repo', default=os.environ.get('ARDIACORE_PREBUILT_REPO') or DEFAULT_REPO)
    parser.add_argument('--upload', action='store_true')
    parser.add_argument('--cpu', choices=sorted(TABLES), default='x64')
    parser.add_argument('--stage-into', type=pathlib.Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    out, source = args.out.resolve(), args.source.resolve()
    try:
        if args.stage_into is not None:
            stage_from_out(out, source, args.stage_into, args.cpu)
            return
        publish(out, source, args.dest.resolve() if args.dest else None, args.repo, args.upload, args.cpu)
    except (PublishError, ValueError, OSError, subprocess.CalledProcessError, json.JSONDecodeError) as error:
        print(f'publish-engine.sh: {error}', file=sys.stderr)
        sys.exit(75 if isinstance(error, LockBusy) else 1)


if __name__ == '__main__':
    main()
