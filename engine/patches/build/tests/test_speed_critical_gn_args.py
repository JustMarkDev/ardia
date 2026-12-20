import os
import pathlib
import re
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parents[4]
BUILD = REPO / 'engine/patches/build'
WIN_DEFINES = REPO / 'scripts/windows/engine/gn_defines.sh'
PATCHES = REPO / 'engine/patches'

REQUIRED = {
    'is_official_build': 'true',
    'chrome_pgo_phase': '2',
    'is_debug': 'false',
    'dcheck_always_on': 'false',
    'is_component_build': 'false',
    'enable_iterator_debugging': 'false',
}

OFFICIAL_DEFAULTS_ONLY = (
    'use_thin_lto', 'thin_lto_enable_optimizations', 'optimize_for_size', 'use_lld', 'is_cfi', 'use_cfi_icall',
    'use_text_section_splitting', 'use_order_profiling', 'init_stack_vars', 'use_custom_libcxx', 'enable_profiling',
    'use_clang_coverage', 'is_asan', 'is_msan', 'is_tsan', 'is_ubsan', 'pgo_data_path', 'pgo_override_filename',
    'temporal_pgo_profile', 'enable_separate_pgo', 'v8_enable_lite_mode', 'v8_enable_turbofan', 'v8_enable_maglev',
    'v8_enable_sparkplug', 'v8_enable_pointer_compression', 'v8_enable_drumbrake', 'v8_enable_slow_dchecks',
    'v8_enable_debugging_features', 'v8_enable_verify_heap', 'use_partition_alloc', 'use_partition_alloc_as_malloc',
    'use_allocator_shim', 'enable_backup_ref_ptr_slow_checks', 'enable_dangling_raw_ptr_checks', 'skia_use_dawn',
    'skia_use_metal', 'use_dawn', 'angle_enable_metal', 'blink_enable_generated_code_formatting_for_release',
)

TARGETS = (
    ('mac', 'arm64', None),
    ('mac', 'x64', None),
    ('linux', 'x64', None),
    ('linux', 'arm64', None),
    ('win', 'x64', 'x64'),
    ('win', 'arm64', 'arm64'),
)

ARGS_WRITERS = {
    'engine/patches/build/02-gn-args.sh': 'source "$(dirname "$0")/gn_defines.sh"',
    'scripts/windows/engine/02-gn-args.sh': 'source "$(dirname "$0")/gn_defines.sh"',
    'scripts/agent/engine-build': 'source "$repo/engine/patches/build/gn_defines.sh"',
}
WRITER_WRITES = {
    'engine/patches/build/02-gn-args.sh': [
        'printf \'%s\\n\' "${_gn_args[@]}" | sort >"$args_tmp"',
        'mv -f "$args_tmp" "$out_dir/args.gn"',
    ],
    'scripts/windows/engine/02-gn-args.sh': [
        'printf \'%s\\n\' "${_gn_args[@]}" | sort >"$args_tmp"',
        'mv -f "$args_tmp" "$out_dir/args.gn"',
    ],
    'scripts/agent/engine-build': [
        'mkdir "$target" && : >"$target/$marker" || return 1',
        'printf \'%s\\n\' "$planned_args" >"$tmp" || { rm -f "$tmp"; return 1; }',
        'chmod 644 "$tmp" && mv -f "$tmp" "$target/args.gn" || { rm -f "$tmp"; return 1; }',
    ],
}
WRITES_ARGS = re.compile(r'>\s*"?[^\s"]*args\.gn|\b(mv|cp|tee|install|ln)\b.*args\.gn|\b(sed|perl)\b.*\s-i.*args\.gn|'
                         r'open\([^)]*args\.gn|write_text\(|\bgn"?\s+gen\b.*--args')
NAMES_ARGS_PATH = re.compile(r'^(local\s+|export\s+|readonly\s+)?[A-Za-z_]\w*=["\']?[^\s"\']*args\.gn["\']?$')
WRITE_LINE = re.compile(r'>>?\s*"?\$|\b(mv|cp|tee|install|ln|dd)\b|\b(sed|perl)\b.*\s-i')
PROTECTED_BUILD_PATHS = re.compile(
    r'^(build/config/compiler/|build/toolchain/|build/config/sanitizers/|chrome/build/[^/]+\.pgo\.txt$|'
    r'tools/update_pgo_profiles\.py$|v8/gni/|base/allocator/partition_allocator/partition_alloc\.gni$|'
    r'build_overrides/partition_alloc\.gni$)')


def gn_args(os_name, cpu, win_cpu, extra_env=None):
    env = {key: value for key, value in os.environ.items() if not key.startswith(('AC_', 'GN_', 'WIN_'))}
    env.update(extra_env or {})
    if win_cpu:
        env.update(AC_TARGET_OS='mac', AC_TARGET_CPU='arm64', WIN_CPU=win_cpu, AC_MAC_BUILD_DIR=str(BUILD))
        script = 'source "$1/env.sh"; source "$2"; printf "%s\\n" "${_gn_args[@]}"'
    else:
        env.update(AC_TARGET_OS=os_name, AC_TARGET_CPU=cpu)
        script = 'source "$1/env.sh"; source "$1/gn_defines.sh"; printf "%s\\n" "${_gn_args[@]}"'
    result = subprocess.run(['bash', '-c', script, 'bash', str(BUILD), str(WIN_DEFINES)], env=env, text=True,
                            capture_output=True, check=True)
    pairs = [line.split('=', 1) for line in result.stdout.splitlines() if line]
    return pairs


class SpeedCriticalGnArgsTest(unittest.TestCase):
    def test_every_engine_target_builds_official_pgo_without_speed_overrides(self):
        for os_name, cpu, win_cpu in TARGETS:
            with self.subTest(target=f'{os_name}-{cpu}'):
                pairs = gn_args(os_name, cpu, win_cpu)
                names = [name for name, _ in pairs]
                duplicated = sorted({name for name in names if names.count(name) > 1})
                self.assertEqual(duplicated, [], 'an arg set twice lets the later value win silently')
                values = dict(pairs)
                self.assertEqual(values.get('target_os'), f'"{os_name}"')
                self.assertEqual(values.get('target_cpu'), f'"{cpu}"')
                for name, value in REQUIRED.items():
                    self.assertEqual(values.get(name), value, name)
                for name in OFFICIAL_DEFAULTS_ONLY:
                    self.assertNotIn(name, values, f'{name} must stay at its official-build default')

    def test_a_trained_profile_build_keeps_official_optimizations(self):
        with tempfile.TemporaryDirectory() as scratch:
            profile = pathlib.Path(scratch).resolve() / 'trained.profdata'
            profile.write_bytes(bytes.fromhex('ff6c70726f666981') + b'\0' * 8)
            pairs = gn_args('mac', 'arm64', None, {
                'AC_PGO_PHASE': '2',
                'AC_PGO_DATA': str(profile),
                'GN_OUT_CONFIGS': 'PGO_Optimized_arm64',
            })
        values = dict(pairs)
        self.assertEqual(values.get('chrome_pgo_phase'), '2')
        self.assertEqual(values.get('pgo_data_path'), f'"{profile}"')
        self.assertEqual(values.get('is_official_build'), 'true')
        for name in OFFICIAL_DEFAULTS_ONLY:
            if name != 'pgo_data_path':
                self.assertNotIn(name, values, name)

    def test_args_gn_comes_only_from_gn_defines(self):
        listed = subprocess.run(['git', '-C', str(REPO), 'grep', '-lz', '-I', '-e', 'args.gn', '-e', '--args'],
                                text=True, capture_output=True, check=True).stdout.split('\0')
        writers = set()
        for path in listed:
            if not path or '/tests/' in path or path.endswith(('.md', '.patch')) or 'test' in pathlib.PurePath(path).name:
                continue
            try:
                text = (REPO / path).read_text()
            except (UnicodeDecodeError, OSError):
                continue
            for line in text.splitlines():
                if 'args.gn' in line or ' gen ' in line:
                    if WRITES_ARGS.search(line.strip()) or NAMES_ARGS_PATH.search(line.strip()):
                        writers.add(path)
        self.assertEqual(sorted(writers), sorted(ARGS_WRITERS), 'a new args.gn writer must take gn_defines.sh as it is')
        for path, source in ARGS_WRITERS.items():
            text = (REPO / path).read_text()
            self.assertIn(source, text, path)
            self.assertNotRegex(text, r'_gn_args\+=|_gn_args=\(', f'{path} edits the list gn_defines.sh made')
            self.assertNotRegex(text, r'--args', f'{path} passes gn args past args.gn')
            writes = [line.strip() for line in text.splitlines()
                      if WRITE_LINE.search(line) and (re.search(r'args\.gn|args_tmp|"\$tmp"', line)
                                                      or not re.search(r'>&2|[12]?>\s*/dev/null', line))]
            self.assertEqual(writes, WRITER_WRITES[path], f'{path} writes only the sorted gn_defines.sh list')
        self.assertEqual(re.findall(r'planned_args=.*', (REPO / 'scripts/agent/engine-build').read_text()),
                         ['planned_args=$(gn_args) || fail "the args for out/$name don\'t hold (above)"'])

    def test_ardia_patches_leave_compiler_pgo_and_allocator_build_config_alone(self):
        offenders = []
        for series, patches in ((PATCHES / 'series', PATCHES),
                                (REPO / 'scripts/windows/engine/series-win', REPO / 'scripts/windows/engine/patches')):
            for entry in series.read_text().splitlines():
                fields = entry.split()
                if len(fields) < 2 or fields[0] != 'chromium':
                    continue
                for line in (patches / fields[1]).read_text().splitlines():
                    header = re.match(r'^(?:---|\+\+\+) [ab]/(\S+)', line)
                    if header and PROTECTED_BUILD_PATHS.search(header.group(1)):
                        offenders.append(f'{fields[1]}: {header.group(1)}')
        self.assertEqual(sorted(set(offenders)), [])


if __name__ == '__main__':
    unittest.main()
