import { after, describe, test } from 'node:test'
import assert from 'node:assert/strict'
import { execFile, execFileSync, spawn, spawnSync } from 'node:child_process'
import {
  appendFileSync,
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs'
import { createHash } from 'node:crypto'
import { availableParallelism, tmpdir } from 'node:os'
import { dirname, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'

const execFileAsync = promisify(execFile)
const repo = join(dirname(fileURLToPath(import.meta.url)), '..')
const gitEnv = {
  ...Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_') && name !== 'AC_TARGET_OS')),
  GIT_CONFIG_GLOBAL: '/dev/null',
  GIT_CONFIG_NOSYSTEM: '1',
  GIT_AUTHOR_NAME: 'Test',
  GIT_AUTHOR_EMAIL: 'test@example.com',
  GIT_COMMITTER_NAME: 'Test',
  GIT_COMMITTER_EMAIL: 'test@example.com',
}
const ardia = 'engine/chromium/src/chrome/browser/ardia'
const win = 'scripts/windows/engine'
const declarationsPath = `${win}/key-inputs.json`
const real = [
  'engine/engine-key.sh',
  'engine/engine-key.py',
  'engine/pgo-profiles.json',
  'engine/patches/series.py',
  'engine/patches/build/pathguard.py',
  'engine/patches/build/target_config.py',
  'engine/ardiacore-linux/apply.sh',
  'scripts/windows/engine/series_win.py',
  'scripts/windows/engine/key-inputs.json',
  'engine/engine-key.win-v1.json',
  'engine/engine-key.test-paths',
]

const BATCH_RUNNER = `
import functools, importlib.util, json, sys
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("ek", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
mod.git = functools.lru_cache(maxsize=128)(mod.git)
items = json.loads(sys.stdin.read())
out = []
for item in items:
    try:
        if item[0] == "paths":
            out.append(mod.paths(mod.PLATFORMS[item[1]]))
        else:
            out.append(mod.key(mod.PLATFORMS[item[0]], item[1]))
    except Exception as e:
        out.append(f"error {e}")
print(json.dumps(out))
`

const series = `# fixture series
chromium chromium-shared.patch
chromium chromium-mac-only.patch mac
chromium chromium-linux-only.patch linux
chromium chromium-linux-taken.patch linux,win
chromium chromium-skipped-on-win.patch mac

layer engine/chromium
layer engine/ardiacore mac
layer engine/ardiacore-desktop linux
layer engine/ardiacore-linux linux
`

const copies = [
  ['engine/ardiacore/src/ardia/core/ac_hooks.h', 'ardia/core/ac_hooks.h'],
  ['packages/ardiacore/ios/page_script.js', 'ardia/core/page_script.js'],
  ['engine/chromium/src/chrome/app/theme/chromium/product_logo_16.png', 'chrome/app/theme/chromium/linux/product_logo_16.png'],
]

const build = `# Copyright fixture. "ac_commented_linux.cc" is a comment.

assert(is_mac || is_linux)

ardia_sources = [
  "shared.cc",
  "pip/ac_pip_mac.h",
]

if (is_mac) {
  ardia_sources += [
    "ac_external_apps.h",
    "ac_external_apps.mm",
    "ac_reauth.cc",
  ]
}

if (!is_win) {
  ardia_sources += [ "ac_local_storage.cc" ]
}

if (is_linux) {
  ardia_sources += [ "ac_external_apps_linux.cc" ]
  action("registry") {
    inputs = filter_include(ardia_sources, [ "*.cc" ])
  }
  if (use_ozone) {
    ardia_sources += [ "ac_nested_linux.cc" ]
  }
} else {
  ardia_sources += [ "ac_not_linux.cc" ]
}

if (is_mac) {
  ardia_sources += [ "both.cc" ]
} else if (is_linux) {
  ardia_sources += [
    "//chrome/browser/ardia/both.cc",
    "//chrome/browser/ardia/rooted_linux.cc",
    "//ardia/core/twice.cc",
  ]
}

source_set("ardia") {
  sources = ardia_sources
}
`

const files = {
  'engine/patches/series': series,
  'engine/patches/chromium-shared.patch': 'shared\n',
  'engine/patches/chromium-mac-only.patch': 'mac\n',
  'engine/patches/chromium-linux-only.patch': 'linux\n',
  'engine/patches/chromium-linux-taken.patch': 'linux, taken on windows\n',
  'engine/patches/chromium-skipped-on-win.patch': 'skipped on windows\n',
  'engine/patches/build/ardia_resources.txt': 'engine/patches/build/ardia-icons/app.png chrome/app/app.png\n',
  'engine/patches/build/ardia-icons/app.png': 'icon\n',
  'engine/patches/build/env.sh': 'export CHROMIUM_VERSION=1.2.3.4\n',
  'engine/patches/build/tests/test_tooling.py': 'pass\n',
  'engine/patches/build/helium-check-build.py': 'checks a built engine, run by hand\n',
  'engine/desktop-unsupported-ops.json': '{"linuxApiVersion": 1}\n',
  'engine/chromium/apply.sh': '#!/usr/bin/env bash\n',
  'engine/chromium/src/chrome/app/theme/chromium/product_logo_16.png': 'logo\n',
  [`${ardia}/BUILD.gn`]: build,
  [`${ardia}/shared.cc`]: 'shared\n',
  [`${ardia}/pip/ac_pip_mac.h`]: 'pip header\n',
  [`${ardia}/ac_external_apps.h`]: 'external apps header\n',
  [`${ardia}/ac_external_apps.mm`]: 'mac external apps\n',
  [`${ardia}/ac_reauth.cc`]: 'mac reauth\n',
  [`${ardia}/ac_local_storage.cc`]: 'local storage\n',
  [`${ardia}/ac_external_apps_linux.cc`]: 'linux external apps\n',
  [`${ardia}/ac_nested_linux.cc`]: 'nested linux\n',
  [`${ardia}/ac_not_linux.cc`]: 'not linux\n',
  [`${ardia}/ac_commented_linux.cc`]: 'in a comment only\n',
  [`${ardia}/both.cc`]: 'both\n',
  [`${ardia}/rooted_linux.cc`]: 'rooted linux\n',
  'engine/chromium/src/ardia/core/twice.cc': 'twice in chromium\n',
  'engine/ardiacore/src/ardia/core/twice.cc': 'twice in ardiacore\n',
  'engine/ardiacore/apply.sh': '#!/usr/bin/env bash\n',
  'engine/ardiacore/src/ardia/core/ac_hooks.h': 'hooks\n',
  'engine/ardiacore/src/ardia/core/ardiacore_engine.mm': 'mac engine\n',
  'engine/ardiacore/src/ardia/core/ac_content_hooks.h': 'content hooks\n',
  'engine/ardiacore/src/ardia/core/ac_host_visibility.h': 'host visibility\n',
  'engine/ardiacore/src/ardia/core/ac_windowless_page.h': 'windowless page\n',
  'engine/ardiacore/src/ardia/core/ardia_page_snapshot.h': 'page snapshot\n',
  'engine/ardiacore/src/ardia/core/ac_launch_switches.cc': 'launch switches\n',
  'engine/ardiacore/src/ardia/core/ac_launch_switches.h': 'launch switches header\n',
  'engine/ardiacore/src/ardia/core/ac_mac_only.cc': 'not copied to windows\n',
  'engine/ardiacore-linux/copies.tsv': copies.map((row) => row.join('\t')).join('\n') + '\n',
  'engine/ardiacore-linux/src/ardia/linux/shell.cc': 'linux shell\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_contract.h': 'linux ac_linux_contract.h\n',
  'engine/ardiacore-desktop/apply.sh': '#!/usr/bin/env bash\n',
  'engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_policy.h': 'desktop ac_desktop_policy.h\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_document_reducer.cc': 'linux ac_linux_document_reducer.cc\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_document_reducer.h': 'linux ac_linux_document_reducer.h\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_document_schema.cc': 'linux ac_linux_document_schema.cc\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_document_service.cc': 'linux ac_linux_document_service.cc\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_document_service.h': 'linux ac_linux_document_service.h\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_documents.cc': 'linux ac_linux_documents.cc\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_documents.h': 'linux ac_linux_documents.h\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_extension_service.h': 'linux ac_linux_extension_service.h\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_extension_views.cc': 'linux ac_linux_extension_views.cc\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_extension_views.h': 'linux ac_linux_extension_views.h\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_extensions.cc': 'linux ac_linux_extensions.cc\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_extensions.h': 'linux ac_linux_extensions.h\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_find.cc': 'linux ac_linux_find.cc\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_find.h': 'linux ac_linux_find.h\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_page_evaluation.cc': 'linux ac_linux_page_evaluation.cc\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_page_evaluation.h': 'linux ac_linux_page_evaluation.h\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_page_operations.h': 'linux ac_linux_page_operations.h\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_popup_geometry.h': 'linux ac_linux_popup_geometry.h\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_session.cc': 'linux ac_linux_session.cc\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_session.h': 'linux ac_linux_session.h\n',
  'engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_window_state.h': 'desktop ac_desktop_window_state.h\n',
  'engine/ardiacore-linux/src/ardia/linux/bootstrap.js': 'linux bootstrap.js\n',
  'engine/ardiacore-linux/src/ardia/linux/generate_bootstrap.py': 'linux generate_bootstrap.py\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_close_hooks.cc': 'linux ac_linux_close_hooks.cc\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_close_hooks.h': 'linux ac_linux_close_hooks.h\n',
  'engine/ardiacore-linux/src/ardia/linux/ac_linux_content_hooks.h': 'linux ac_linux_content_hooks.h\n',
  'engine/ardiacore-linux/src/ardia/core/ac_linux_core.cc': 'linux core\n',
  'apps/browser/assets/offline-game/game.js': 'game\n',
  'apps/browser/assets/offline-game-pipeline/inline.py': 'inline\n',
  'packages/ardiacore/ios/page_script.js': 'page\n',
  [`${win}/series-win`]: 'chromium chromium-win-own.patch\n',
  [`${win}/patches/chromium-win-own.patch`]: 'windows\n',
  [`${win}/patches/chromium-win-unlisted.patch`]: 'not in series-win\n',
  [`${win}/ardia_resources_win.txt`]: 'scripts/windows/engine/inputs/Ardia.ico chrome/app/theme/chromium/win/chromium.ico\n',
  [`${win}/accepted-patches.txt`]: 'chromium-shared.patch\n',
  [`${win}/accepted-layer-sources.txt`]: 'ac_engine.cc\n',
  [`${win}/accepted-linux-sources.txt`]: 'ac_linux_session.cc\n',
  [`${win}/env.sh`]: 'export AC_TARGET_OS=mac\n',
  [`${win}/src/ardia/win/app.cc`]: 'app\n',
  [`${win}/check_inputs.py`]: 'check\n',
  [`${win}/check_inputs_test.py`]: 'check test\n',
  [`${win}/prebuilt_test.py`]: 'prebuilt test\n',
  [`${win}/prebuilt.json`]: '{}\n',
  [`${win}/syntax_check.py`]: 'compile check, run by hand\n',
  'scripts/windows/engine/inputs/EngineApi.h': 'engine api\n',
  'scripts/windows/engine/inputs/Ardia.ico': 'ico\n',
  'scripts/windows/legacy-ui/App.cpp': 'not in the engine\n',
  'README.md': 'fixture\n',
  'engine/ardiacore-linux/tests/test_layer.py': 'linux layer test\n',
  'engine/ardiacore-desktop/tests/test_desktop.py': 'desktop layer test\n',
  'packages/core-rs/tests/chromium/core_unittest.cc': 'core-rs test\n',
  [`${ardia}/tests/harness.h`]: 'a test harness inside the shared layer source\n',
  [`${ardia}/tests/scenarios/scenarios.cc`]: 'a standalone scenario the layer tests compile\n',
  [`${ardia}/test_helpers.h`]: 'a layer file whose name only starts like tests\n',
  [`${win}/tests/webui_policy_test.cc`]: 'a Windows policy test\n',
}

const templateRoot = mkdtempSync(join(tmpdir(), 'engine-key-tpl-'))
for (const [path, content] of Object.entries(files)) {
  mkdirSync(dirname(join(templateRoot, path)), { recursive: true })
  writeFileSync(join(templateRoot, path), content)
}
for (const path of real) {
  mkdirSync(dirname(join(templateRoot, path)), { recursive: true })
  copyFileSync(join(repo, path), join(templateRoot, path))
}
execFileSync('git', ['init', '-q', '-b', 'main'], { cwd: templateRoot, env: gitEnv })
execFileSync('git', ['add', '-A'], { cwd: templateRoot, env: gitEnv })
execFileSync('git', ['commit', '-q', '-m', 'fixture'], { cwd: templateRoot, env: gitEnv })
after(() => rmSync(templateRoot, { recursive: true, force: true }))

function spawnAsync(cmd, args, { cwd, env, input } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(cmd, args, { cwd, env })
    let stdout = ''
    let stderr = ''
    child.stdout.on('data', (chunk) => {
      stdout += chunk
    })
    child.stderr.on('data', (chunk) => {
      stderr += chunk
    })
    child.on('error', reject)
    child.on('close', (status) => resolve({ status: status ?? 1, stdout, stderr }))
    if (input !== undefined) child.stdin.end(input)
    else child.stdin.end()
  })
}

function runBatch(scriptPath, items, cwd) {
  return new Promise((resolve, reject) => {
    const child = execFile('python3', ['-I', '-B', '-c', BATCH_RUNNER, scriptPath], { cwd, env: gitEnv, maxBuffer: 1 << 26 }, (err, stdout, stderr) => {
      if (err) reject(new Error(stderr || err.message))
      else resolve(JSON.parse(stdout))
    })
    child.stdin.end(JSON.stringify(items))
  })
}

function splitChunks(items, maxWorkers) {
  const workers = Math.min(availableParallelism(), maxWorkers)
  const size = Math.max(3, Math.ceil(items.length / workers))
  const chunks = []
  for (let i = 0; i < items.length; i += size) chunks.push(items.slice(i, i + size))
  return chunks
}

function fixture() {
  const root = mkdtempSync(join(tmpdir(), 'engine-key-'))
  cpSync(templateRoot, root, { recursive: true })
  const write = (path, content) => {
    mkdirSync(dirname(join(root, path)), { recursive: true })
    writeFileSync(join(root, path), content)
  }
  const git = async (...args) => (await execFileAsync('git', args, { cwd: root, env: gitEnv, maxBuffer: 1 << 25 })).stdout.trim()
  const run = (args, env = {}) => spawnAsync(join(root, 'engine/engine-key.sh'), args, { cwd: root, env: { ...gitEnv, ...env } })
  const batch = (items) => runBatch(join(root, 'engine/engine-key.py'), items, root)
  const key = async (platform, ...rest) => {
    const result = await run(['--platform', platform, ...rest])
    assert.equal(result.status, 0, result.stderr)
    return result.stdout.trim()
  }
  const keys = async (rev = 'HEAD') => {
    const [macos, linux, winKey] = await batch([
      ['macos', rev],
      ['linux', rev],
      ['win', rev],
    ])
    for (const value of [macos, linux, winKey]) {
      if (value.startsWith('error ')) throw new Error(value)
    }
    return { macos, linux, win: winKey }
  }
  const commit = async (message = 'change') => {
    await git('add', '-A')
    await git('commit', '-q', '-m', message)
    return keys()
  }
  const commitOnly = async (message = 'change') => {
    await git('add', '-A')
    await git('commit', '-q', '-m', message)
    return git('rev-parse', 'HEAD')
  }
  const change = async (path, content) => {
    write(path, content)
    return commit(`change ${path}`)
  }
  const pathspecs = async (platform) => (await key(platform, '--paths')).split('\n')
  const dirty = async (platform) => git('status', '--porcelain', '--untracked-files=all', '--', ...(await pathspecs(platform)))
  return {
    root,
    git,
    run,
    batch,
    key,
    keys,
    write,
    commit,
    commitOnly,
    change,
    pathspecs,
    dirty,
    cleanup: () => rmSync(root, { recursive: true, force: true }),
  }
}

function withFixture(body) {
  return async () => {
    const fx = fixture()
    try {
      await body(fx)
    } finally {
      fx.cleanup()
    }
  }
}

function assertKeys(before, after, { macos, linux, win: winExpected }, label = '') {
  const prefix = label ? `${label}: ` : ''
  assert.equal(before.macos !== after.macos, macos, `${prefix}macOS key ${macos ? 'should' : 'should not'} change`)
  assert.equal(before.linux !== after.linux, linux, `${prefix}Linux key ${linux ? 'should' : 'should not'} change`)
  assert.equal(before.win !== after.win, winExpected, `${prefix}Windows key ${winExpected ? 'should' : 'should not'} change`)
}

function declare(root, write, edit) {
  const declared = JSON.parse(readFileSync(join(root, declarationsPath), 'utf8'))
  edit(declared)
  write(declarationsPath, `${JSON.stringify(declared, null, 2)}\n`)
}

const cases = [
  ['a Linux-only patch', 'engine/patches/chromium-linux-only.patch', { macos: false, linux: true, win: false }],
  ['a macOS-only patch', 'engine/patches/chromium-mac-only.patch', { macos: true, linux: false, win: false }],
  ['a shared patch', 'engine/patches/chromium-shared.patch', { macos: true, linux: true, win: true }],
  ['the Linux layer', 'engine/ardiacore-linux/src/ardia/linux/shell.cc', { macos: false, linux: true, win: false }],
  ['a Linux layer file the Windows WebUI shell compiles', 'engine/ardiacore-linux/src/ardia/linux/ac_linux_session.cc', { macos: false, linux: true, win: true }],
  ['the Linux layer apply.sh', 'engine/ardiacore-linux/apply.sh', { macos: false, linux: true, win: false }],
  ['the desktop layer Linux and Windows share', 'engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_policy.h', { macos: false, linux: true, win: true }],
  ['the desktop layer apply.sh, which Windows does not run', 'engine/ardiacore-desktop/apply.sh', { macos: false, linux: true, win: false }],
  ['the Linux layer copies.tsv', 'engine/ardiacore-linux/copies.tsv', { macos: false, linux: true, win: false }],
  ['the macOS layer', 'engine/ardiacore/src/ardia/core/ardiacore_engine.mm', { macos: true, linux: false, win: false }],
  ['a macOS layer file the Linux layer copies', 'engine/ardiacore/src/ardia/core/ac_hooks.h', { macos: true, linux: true, win: true }],
  ['page_script.js, which only the Linux layer copies', 'packages/ardiacore/ios/page_script.js', { macos: false, linux: true, win: false }],
  ['a logo the Linux layer copies from the shared layer', 'engine/chromium/src/chrome/app/theme/chromium/product_logo_16.png', { macos: true, linux: true, win: true }],
  ['ac_external_apps_linux.cc, built only inside is_linux', `${ardia}/ac_external_apps_linux.cc`, { macos: false, linux: true, win: true }],
  ['a unit in a block nested in is_linux', `${ardia}/ac_nested_linux.cc`, { macos: false, linux: true, win: true }],
  ['ac_external_apps.mm, built only inside is_mac', `${ardia}/ac_external_apps.mm`, { macos: true, linux: false, win: true }],
  ['a macOS-only unit without mac in its name', `${ardia}/ac_reauth.cc`, { macos: true, linux: false, win: true }],
  ['a header listed only inside is_mac, which Linux may include', `${ardia}/ac_external_apps.h`, { macos: true, linux: true, win: true }],
  ['a unit in the else of is_linux', `${ardia}/ac_not_linux.cc`, { macos: true, linux: true, win: true }],
  ['a unit inside !is_win', `${ardia}/ac_local_storage.cc`, { macos: true, linux: true, win: true }],
  ['a unit named only in a BUILD.gn comment', `${ardia}/ac_commented_linux.cc`, { macos: true, linux: true, win: true }],
  ['a shared unit', `${ardia}/shared.cc`, { macos: true, linux: true, win: true }],
  ['a unit listed relative under is_mac and from the source root under else if (is_linux)', `${ardia}/both.cc`, { macos: true, linux: true, win: true }],
  ['a unit listed from the source root only under is_linux', `${ardia}/rooted_linux.cc`, { macos: false, linux: true, win: true }],
  ['a unit a source-root path under is_linux names in two layers', 'engine/chromium/src/ardia/core/twice.cc', { macos: true, linux: true, win: true }],
  ['the BUILD.gn', `${ardia}/BUILD.gn`, { macos: true, linux: true, win: true }],
  ['the build scripts', 'engine/patches/build/env.sh', { macos: true, linux: true, win: true }],
  ['the PGO profile manifest', 'engine/pgo-profiles.json', { macos: true, linux: true, win: true }],
  ['series.py, the series parser', 'engine/patches/series.py', { macos: true, linux: true, win: true }],
  ['the offline game', 'apps/browser/assets/offline-game/game.js', { macos: true, linux: true, win: true }],
  ['the offline game pipeline', 'apps/browser/assets/offline-game-pipeline/inline.py', { macos: true, linux: true, win: true }],
  ['the build scripts tests', 'engine/patches/build/tests/test_tooling.py', { macos: false, linux: false, win: false }],
  ['engine-key.py', 'engine/engine-key.py', { macos: false, linux: false, win: false }],
  ['engine-key.test.mjs', 'engine/engine-key.test.mjs', { macos: false, linux: false, win: false }],
  ['a file outside the engine', 'README.md', { macos: false, linux: false, win: false }],
  ['another macOS-only patch', 'engine/patches/chromium-skipped-on-win.patch', { macos: true, linux: false, win: false }],
  ['a linux,win patch', 'engine/patches/chromium-linux-taken.patch', { macos: false, linux: true, win: true }],
  ['a patch of series-win', `${win}/patches/chromium-win-own.patch`, { macos: false, linux: false, win: true }],
  ['a Windows patch series-win does not name', `${win}/patches/chromium-win-unlisted.patch`, { macos: false, linux: false, win: false }],
  ['the Windows sources', `${win}/src/ardia/win/app.cc`, { macos: false, linux: false, win: true }],
  ['a Windows build script', `${win}/env.sh`, { macos: false, linux: false, win: true }],
  ['the Windows accepted patch list, which only check_inputs.py reads', `${win}/accepted-patches.txt`, { macos: false, linux: false, win: false }],
  ['the Windows accepted layer sources, which only check_inputs.py reads', `${win}/accepted-layer-sources.txt`, { macos: false, linux: false, win: false }],
  ['the Windows accepted Linux sources, which only check_inputs.py reads', `${win}/accepted-linux-sources.txt`, { macos: false, linux: false, win: false }],
  ['series_win.py, the Windows build plan', `${win}/series_win.py`, { macos: false, linux: false, win: true }],
  ['key-inputs.json, the Windows key inputs', `${win}/key-inputs.json`, { macos: false, linux: false, win: true }],
  ['the Windows input check', `${win}/check_inputs.py`, { macos: false, linux: false, win: false }],
  ['a Windows test', `${win}/prebuilt_test.py`, { macos: false, linux: false, win: false }],
  ['the Windows prebuilt pin', `${win}/prebuilt.json`, { macos: false, linux: false, win: false }],
  ['the app EngineApi.h the Windows build copies', 'scripts/windows/engine/inputs/EngineApi.h', { macos: false, linux: false, win: true }],
  ['the icon the Windows resources list brands with', 'scripts/windows/engine/inputs/Ardia.ico', { macos: false, linux: false, win: true }],
  ['an icon the shared resources list names', 'engine/patches/build/ardia-icons/app.png', { macos: true, linux: true, win: true }],
  ['another Windows app file', 'scripts/windows/legacy-ui/App.cpp', { macos: false, linux: false, win: false }],
  ['an ArdiaCore header the Windows build copies', 'engine/ardiacore/src/ardia/core/ac_content_hooks.h', { macos: true, linux: false, win: true }],
  ['the ArdiaCore launch switches the Windows build rewrites', 'engine/ardiacore/src/ardia/core/ac_launch_switches.cc', { macos: true, linux: false, win: true }],
  ['an ArdiaCore source the Windows build never copies', 'engine/ardiacore/src/ardia/core/ac_mac_only.cc', { macos: true, linux: false, win: false }],
  ['the shared layer apply.sh, which Windows never runs', 'engine/chromium/apply.sh', { macos: true, linux: true, win: false }],
  ['a Linux layer test, which engine-key.test-paths names', 'engine/ardiacore-linux/tests/test_layer.py', { macos: false, linux: false, win: false }],
  ['a desktop layer test, which engine-key.test-paths names', 'engine/ardiacore-desktop/tests/test_desktop.py', { macos: false, linux: false, win: false }],
  ['a core-rs test, which engine-key.test-paths names', 'packages/core-rs/tests/chromium/core_unittest.cc', { macos: false, linux: false, win: false }],
  ['a test harness in the shared layer tests, which engine-key.test-paths names', `${ardia}/tests/harness.h`, { macos: false, linux: false, win: false }],
  ['a nested shared layer test scenario, which engine-key.test-paths names', `${ardia}/tests/scenarios/scenarios.cc`, { macos: false, linux: false, win: false }],
  ['a shared layer file beside its tests folder', `${ardia}/test_helpers.h`, { macos: true, linux: true, win: true }],
  ['a Windows policy test, which engine-key.test-paths names', `${win}/tests/webui_policy_test.cc`, { macos: false, linux: false, win: false }],
  ['the desktop op allowlist, which only op-coverage.test.mjs reads', 'engine/desktop-unsupported-ops.json', { macos: false, linux: false, win: false }],
  ['the post-build Helium check, which no build step runs', 'engine/patches/build/helium-check-build.py', { macos: false, linux: false, win: false }],
  ['the Windows syntax check, which no build step runs', `${win}/syntax_check.py`, { macos: false, linux: false, win: false }],
]

const appendable = new Set([
  'engine/patches/series.py',
  'engine/engine-key.py',
  `${win}/series_win.py`,
  `${win}/key-inputs.json`,
  'engine/ardiacore-linux/apply.sh',
  'engine/ardiacore-linux/copies.tsv',
  `${ardia}/BUILD.gn`,
])

const dirtyCases = [
  ['an uncommitted edit to ac_external_apps_linux.cc', (fx) => appendFileSync(join(fx.root, ardia, 'ac_external_apps_linux.cc'), 'more\n'), { macos: false, linux: true, win: true }],
  ['an uncommitted edit to ac_external_apps.mm', (fx) => appendFileSync(join(fx.root, ardia, 'ac_external_apps.mm'), 'more\n'), { macos: true, linux: false, win: true }],
  ['an uncommitted edit to a Linux-only patch', (fx) => appendFileSync(join(fx.root, 'engine/patches/chromium-linux-only.patch'), 'more\n'), { macos: false, linux: true, win: false }],
  ['an uncommitted edit to a linux,win patch', (fx) => appendFileSync(join(fx.root, 'engine/patches/chromium-linux-taken.patch'), 'more\n'), { macos: false, linux: true, win: true }],
  ['an uncommitted edit to a macOS-only patch', (fx) => appendFileSync(join(fx.root, 'engine/patches/chromium-mac-only.patch'), 'more\n'), { macos: true, linux: false, win: false }],
  ['a new untracked file in the Linux layer', (fx) => fx.write('engine/ardiacore-linux/src/ardia/linux/new.cc', 'new\n'), { macos: false, linux: true, win: false }],
  ['a new untracked file in the macOS layer', (fx) => fx.write('engine/ardiacore/src/ardia/core/new.mm', 'new\n'), { macos: true, linux: false, win: false }],
  ['an uncommitted edit to a header the Linux layer copies', (fx) => appendFileSync(join(fx.root, 'engine/ardiacore/src/ardia/core/ac_hooks.h'), 'more\n'), { macos: true, linux: true, win: true }],
  ['an uncommitted edit to page_script.js', (fx) => appendFileSync(join(fx.root, 'packages/ardiacore/ios/page_script.js'), 'more\n'), { macos: false, linux: true, win: false }],
  ['an uncommitted edit to a shared unit', (fx) => appendFileSync(join(fx.root, ardia, 'shared.cc'), 'more\n'), { macos: true, linux: true, win: true }],
  ['an uncommitted edit to engine-key.py', (fx) => appendFileSync(join(fx.root, 'engine/engine-key.py'), '\n'), { macos: false, linux: false, win: false }],
  ['an uncommitted edit to EngineApi.h', (fx) => appendFileSync(join(fx.root, 'scripts/windows/engine/inputs/EngineApi.h'), 'more\n'), { macos: false, linux: false, win: true }],
  ['a deleted EngineApi.h', (fx) => rmSync(join(fx.root, 'scripts/windows/engine/inputs/EngineApi.h')), { macos: false, linux: false, win: true }],
  ['an uncommitted edit to series-win', (fx) => appendFileSync(join(fx.root, win, 'series-win'), '\n'), { macos: false, linux: false, win: true }],
  ['a new untracked file in the Windows sources', (fx) => fx.write(`${win}/src/ardia/win/new.cc`, 'new\n'), { macos: false, linux: false, win: true }],
  ['an uncommitted edit to the Windows input check', (fx) => appendFileSync(join(fx.root, win, 'check_inputs.py'), 'more\n'), { macos: false, linux: false, win: false }],
  ['an uncommitted edit to the Windows accepted patch list', (fx) => appendFileSync(join(fx.root, win, 'accepted-patches.txt'), 'chromium-new.patch\n'), { macos: false, linux: false, win: false }],
  ['an uncommitted edit to a Windows patch series-win does not name', (fx) => appendFileSync(join(fx.root, win, 'patches/chromium-win-unlisted.patch'), 'more\n'), { macos: false, linux: false, win: false }],
  ['an uncommitted edit to a Linux layer test', (fx) => appendFileSync(join(fx.root, 'engine/ardiacore-linux/tests/test_layer.py'), 'more\n'), { macos: false, linux: false, win: false }],
  ['an uncommitted edit to a shared layer test', (fx) => appendFileSync(join(fx.root, ardia, 'tests/harness.h'), 'more\n'), { macos: false, linux: false, win: false }],
  ['a new untracked shared layer test', (fx) => fx.write(`${ardia}/tests/test_new.py`, 'new\n'), { macos: false, linux: false, win: false }],
  ['an uncommitted edit to a Windows policy test', (fx) => appendFileSync(join(fx.root, win, 'tests/webui_policy_test.cc'), 'more\n'), { macos: false, linux: false, win: false }],
  ['an uncommitted edit to the desktop op allowlist', (fx) => appendFileSync(join(fx.root, 'engine/desktop-unsupported-ops.json'), '\n'), { macos: false, linux: false, win: false }],
  ['an uncommitted edit to the post-build Helium check', (fx) => appendFileSync(join(fx.root, 'engine/patches/build/helium-check-build.py'), 'more\n'), { macos: false, linux: false, win: false }],
  ['an uncommitted edit to the Windows syntax check', (fx) => appendFileSync(join(fx.root, win, 'syntax_check.py'), 'more\n'), { macos: false, linux: false, win: false }],
]

const shasum = spawnSync('shasum', ['--version']).status === 0
const xz = spawnSync('xz', ['--version']).status === 0
const frozenBase = '08f2f45cf61703f8d9b3776d312216b8c01e7eb3'
const inRepo = (rev, cwd = repo) =>
  spawnSync('git', ['merge-base', '--is-ancestor', rev, 'HEAD'], {
    cwd,
    env: { ...process.env, GIT_NO_LAZY_FETCH: '1' },
  }).status === 0

function frozenScript() {
  const scratch = mkdtempSync(join(tmpdir(), 'engine-key-frozen-'))
  const frozenFile = (path) => execFileSync('git', ['show', `${frozenBase}:${path}`], { cwd: repo, encoding: 'utf8' })
  const anchors = [
    ['CHECKOUT = pathlib.Path(__file__).resolve().parents[1]\n', `CHECKOUT = pathlib.Path(${JSON.stringify(repo)}).resolve()\n`],
    ["    path = CHECKOUT / 'engine/patches/series.py'\n", `    path = pathlib.Path(${JSON.stringify(join(scratch, 'engine/patches/series.py'))})\n`],
  ]
  let source = frozenFile('engine/engine-key.py')
  for (const [anchor, frozen] of anchors) {
    assert.equal(source.split(anchor).length, 2, anchor)
    source = source.replace(anchor, frozen)
  }
  const selectorAnchor = '        selector = fields[2] if len(fields) == 3 else "all"\n'
  const platformSets =
    selectorAnchor +
    '        if "," in selector or selector == "win":\n' +
    '            selector = "all" if platform in selector.split(",") else {"mac": "linux", "linux": "mac"}[platform]\n'
  for (const path of ['engine/patches/series.py', 'engine/patches/build/pathguard.py', 'engine/patches/build/target_config.py']) {
    mkdirSync(dirname(join(scratch, path)), { recursive: true })
    let text = frozenFile(path)
    if (path === 'engine/patches/series.py') {
      assert.equal(text.split(selectorAnchor).length, 2, selectorAnchor)
      text = text.replace(selectorAnchor, platformSets)
    }
    writeFileSync(join(scratch, path), text)
  }
  writeFileSync(join(scratch, 'engine-key.py'), source)
  return { script: join(scratch, 'engine-key.py'), cleanup: () => rmSync(scratch, { recursive: true, force: true }) }
}

async function treeWithoutAsync(path, rev = 'HEAD') {
  const dir = mkdtempSync(join(tmpdir(), 'engine-key-index-'))
  const env = { ...gitEnv, GIT_INDEX_FILE: join(dir, 'index') }
  try {
    await execFileAsync('git', ['read-tree', rev], { cwd: repo, env })
    await execFileAsync('git', ['update-index', '--force-remove', '--', path], { cwd: repo, env })
    return (await execFileAsync('git', ['write-tree', '--missing-ok'], { cwd: repo, env, encoding: 'utf8' })).stdout.trim()
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

async function importCommits(fx, specs) {
  const chunks = []
  const refs = []
  const stamp = 'Test <test@example.com> 1700000000 +0000'
  specs.forEach((spec, idx) => {
    const ref = `refs/heads/fi-${idx}-${Date.now()}`
    refs.push(ref)
    const msg = Buffer.from(spec.message ?? `commit ${idx}`)
    chunks.push(Buffer.from(`commit ${ref}\nmark :${idx + 1}\ncommitter ${stamp}\ndata ${msg.length}\n`))
    chunks.push(msg)
    chunks.push(Buffer.from(`\nfrom ${spec.from}\n`))
    for (const [path, content] of spec.files) {
      const buf = Buffer.isBuffer(content) ? content : Buffer.from(content)
      const mode = path.endsWith('.sh') ? '100755' : '100644'
      chunks.push(Buffer.from(`M ${mode} inline ${path}\ndata ${buf.length}\n`))
      chunks.push(buf)
      chunks.push(Buffer.from('\n'))
    }
    chunks.push(Buffer.from('\n'))
  })
  chunks.push(Buffer.from('done\n'))
  const res = await spawnAsync('git', ['fast-import', '--quiet', '--done'], { cwd: fx.root, env: gitEnv, input: Buffer.concat(chunks) })
  assert.equal(res.status, 0, res.stderr)
  return (await fx.git('rev-parse', ...refs)).split('\n')
}

const PREBUILT_TABLES = [
  'packages/ardiacore/prebuilt-engines.tsv',
  'packages/ardiacore/prebuilt-engines-mac-x64.tsv',
  'packages/ardiacore/prebuilt-engines-linux.tsv',
  'packages/ardiacore/prebuilt-engines-linux-arm64.tsv',
]

const PROMISOR_FETCH_ATTEMPTS = 3
const TRANSIENT_PROMISOR_ERROR = /did not send all necessary objects|early EOF|unexpected disconnect|RPC failed|connection reset|timed out|could not resolve host|TLS|HTTP\/2|50[0234]|remote end hung up/i

function waitBriefly(ms) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms)
}

function fetchPromisorObjects(oids, { run = execFileSync, wait = waitBriefly, attempts = PROMISOR_FETCH_ATTEMPTS, baseDelayMs = 1000 } = {}) {
  const input = oids.join('\n') + '\n'
  for (let attempt = 1; attempt <= attempts; attempt++) {
    try {
      run('git', ['fetch', '--no-tags', '--no-write-fetch-head', '--recurse-submodules=no', '--filter=blob:none', 'origin', '--stdin'], {
        cwd: repo,
        input,
        encoding: 'utf8',
        stdio: ['pipe', 'pipe', 'pipe'],
      })
      return
    } catch (error) {
      const detail = `${error.stderr ?? ''}\n${error.message ?? ''}`
      if (attempt >= attempts || !TRANSIENT_PROMISOR_ERROR.test(detail)) throw error
      wait(baseDelayMs * attempt)
    }
  }
}

function prefetchKeyHistory() {
  if (spawnSync('git', ['config', '--bool', '--get', 'remote.origin.promisor'], { cwd: repo, encoding: 'utf8' }).stdout.trim() !== 'true') return
  const manifests = execFileSync('git', ['ls-files', '-z', '--', 'engine/*/copies.tsv', 'engine/**/BUILD.gn'], { cwd: repo, encoding: 'utf8' })
    .split('\0')
    .filter(Boolean)
  const copied = manifests.filter((path) => path.endsWith('/copies.tsv')).flatMap((path) =>
    readFileSync(join(repo, path), 'utf8').split('\n').filter(Boolean).map((row) => row.split('\t')[0]),
  )
  const paths = [
    ...PREBUILT_TABLES,
    ...manifests,
    ...copied,
    'engine/engine-key.test-paths',
    'engine/patches/series',
    'engine/engine-key.py',
    'engine/patches/series.py',
    'engine/patches/build/pathguard.py',
    'engine/patches/build/target_config.py',
  ]
  const objects = execFileSync('git', ['--literal-pathspecs', 'rev-list', '--objects', '--no-object-names', '--missing=print', 'HEAD', '--', ...paths], { cwd: repo, encoding: 'utf8' })
  const missing = objects.match(/^\?[0-9a-f]{40}$/gm)
  if (missing) {
    fetchPromisorObjects(missing.map((oid) => oid.slice(1)))
  }
}

function pinnedRevisions() {
  const revisions = new Set()
  for (const table of PREBUILT_TABLES) {
    let commit = null
    const log = execFileSync('git', ['log', '--format=commit %H', '-p', '--no-renames', '--', table], { cwd: repo, encoding: 'utf8', maxBuffer: 1 << 28 })
    for (const line of log.split('\n')) {
      const header = line.match(/^commit ([0-9a-f]{40})$/)
      if (header) commit = header[1]
      else if (commit && /^\+[0-9a-f]{40}\t/.test(line)) revisions.add(commit)
    }
  }
  return [...revisions]
}

const ENGINE_TOOLING_FILE = /^(engine\/[^/]+(\/[^/]+)?|engine\/patches\/build\/.+|scripts\/windows\/engine\/(?!src\/|patches\/).+)$/

function notABuildReader(path) {
  const name = path.split('/').at(-1)
  return (
    path.startsWith('engine/engine-key.') ||
    path === declarationsPath ||
    /\.mdx?$/.test(path) ||
    /^(spec|docs)\//.test(path) ||
    path.split('/').slice(0, -1).includes('tests') ||
    /\.test\.\w+$|_test\.\w+$|^test_/.test(name)
  )
}

async function keyInputsNoBuildNames(root) {
  const env = { ...gitEnv }
  const tracked = execFileSync('git', ['ls-files', '-z'], { cwd: root, env, encoding: 'utf8', maxBuffer: 1 << 28 }).split('\0').filter(Boolean)
  const hashedBy = new Map()
  await Promise.all(
    ['macos', 'linux', 'win'].map(async (platform) => {
      const { stdout } = await execFileAsync(join(root, 'engine/engine-key.sh'), ['--platform', platform, '--paths'], { cwd: root, env })
      const specs = stdout.split('\n').filter(Boolean)
      const { stdout: listed } = await execFileAsync('git', ['ls-files', '-z', '--', ...specs], { cwd: root, env, maxBuffer: 1 << 28 })
      for (const path of listed.split('\0').filter((path) => ENGINE_TOOLING_FILE.test(path) && !path.endsWith('.patch'))) {
        hashedBy.set(path, [...(hashedBy.get(path) ?? []), platform])
      }
    }),
  )
  const named = (name) => new RegExp(`(?<![\\w.@+-])${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(?=$|[\\s"'\`)\\]},;:|&>]|\\.(?:$|[\\s"'\`)\\]}]))`, 'm')
  const unnamed = new Map([...hashedBy.keys()].map((path) => [path, named(path.split('/').at(-1))]))
  for (const reader of tracked) {
    if (unnamed.size === 0) break
    if (notABuildReader(reader)) continue
    let text
    try {
      if (statSync(join(root, reader)).size > 1 << 21) continue
      text = readFileSync(join(root, reader))
    } catch {
      continue
    }
    if (text.subarray(0, 8000).includes(0)) continue
    text = text.toString('utf8')
    for (const [path, name] of unnamed) {
      if (reader !== path && name.test(text)) unnamed.delete(path)
    }
  }
  return [...unnamed.keys()].sort().map((path) => `${path} (${hashedBy.get(path).sort().join(', ')})`)
}

function rows(table) {
  return readFileSync(join(repo, table), 'utf8')
    .split('\n')
    .filter((line) => line && !line.startsWith('#'))
    .map((line) => line.split('\t'))
}

describe('engine-key', { concurrency: Math.min(availableParallelism(), 6) }, () => {
  test(
    'every file change affects the exact expected platform keys',
    withFixture(async (fx) => {
      const base = await fx.git('rev-parse', 'HEAD')
      const revs = await importCommits(
        fx,
        cases.map(([, path]) => ({
          from: base,
          message: `change ${path}`,
          files: [[path, appendable.has(path) ? `${readFileSync(join(fx.root, path), 'utf8')}\n` : `changed ${path}\n`]],
        })),
      )
      const pairs = [base, ...revs].flatMap((rev) => ['macos', 'linux', 'win'].map((p) => [p, rev]))
      const out = (await Promise.all(splitChunks(pairs, 6).map((chunk) => fx.batch(chunk)))).flat()
      const before = { macos: out[0], linux: out[1], win: out[2] }
      cases.forEach(([name, , expected], i) => {
        const offset = (i + 1) * 3
        assertKeys(before, { macos: out[offset], linux: out[offset + 1], win: out[offset + 2] }, expected, name)
      })
    }),
  )

  test('uncommitted edits dirty the exact expected platform --paths', async () => {
    await Promise.all(
      splitChunks(dirtyCases, 4).map(async (chunk) => {
        const fx = fixture()
        try {
          const dirtyWith = (specs) => fx.git('status', '--porcelain', '--untracked-files=all', '--', ...specs)
          const [cleanMacSpecs, cleanLinuxSpecs, cleanWinSpecs] = await fx.batch([
            ['paths', 'macos'],
            ['paths', 'linux'],
            ['paths', 'win'],
          ])
          for (const [name, edit, expected] of chunk) {
            const [cMac, cLinux, cWin] = await Promise.all([dirtyWith(cleanMacSpecs), dirtyWith(cleanLinuxSpecs), dirtyWith(cleanWinSpecs)])
            assert.equal(cMac, '', `${name}: clean macOS`)
            assert.equal(cLinux, '', `${name}: clean Linux`)
            assert.equal(cWin, '', `${name}: clean Windows`)
            edit(fx)
            const [macSpecs, linuxSpecs, winSpecs] = await fx.batch([
              ['paths', 'macos'],
              ['paths', 'linux'],
              ['paths', 'win'],
            ])
            const [macDirty, linuxDirty, winDirty] = await Promise.all([dirtyWith(macSpecs), dirtyWith(linuxSpecs), dirtyWith(winSpecs)])
            assert.equal(macDirty !== '', expected.macos, `${name}: macOS --paths ${expected.macos ? 'should' : 'should not'} be dirty`)
            assert.equal(linuxDirty !== '', expected.linux, `${name}: Linux --paths ${expected.linux ? 'should' : 'should not'} be dirty`)
            assert.equal(winDirty !== '', expected.win, `${name}: Windows --paths ${expected.win ? 'should' : 'should not'} be dirty`)
            await fx.git('checkout', '--', '.')
            await fx.git('clean', '-fd', '-q')
          }
        } finally {
          fx.cleanup()
        }
      }),
    )
  })

  test(
    'engine-key.test-paths absence and validation',
    withFixture(async ({ root, write, git, run, change, commit }) => {
      const base = await git('rev-parse', 'HEAD')
      rmSync(join(root, 'engine/engine-key.test-paths'))
      const before = await commit('no test-paths, as before the rule')
      assertKeys(before, await change('engine/ardiacore-linux/tests/test_layer.py', 'changed\n'), { macos: false, linux: true, win: false })
      await git('reset', '--hard', '-q', base)
      write('engine/engine-key.test-paths', 'engine/**/tests\n')
      await git('add', '-A')
      await git('commit', '-q', '-m', 'a ** in the middle')
      const refused = await run(['--platform', 'linux'])
      assert.equal(refused.status, 1)
      assert.match(refused.stderr, /^engine-key: .*engine\/\*\*\/tests is not a relative path pattern with \*\* only at its end/)
    }),
  )

  test(
    'a build file that names a file a test path leaves out has no key on any platform',
    withFixture(async ({ root, write, git, run }) => {
      const base = await git('rev-parse', 'HEAD')
      const builds = [
        [`${ardia}/BUILD.gn`, 'source_set("harness") {\n  sources = [ "tests/harness.h" ]\n}\n', `${ardia}/tests/harness.h`],
        [`${win}/src/ardia/win/BUILD.gn`, 'source_set("policy") {\n  sources = [ "../../../tests/webui_policy_test.cc" ]\n}\n', `${win}/tests/webui_policy_test.cc`],
      ]
      for (const [build, target, named] of builds) {
        const existing = existsSync(join(root, build)) ? readFileSync(join(root, build), 'utf8') : ''
        write(build, `${existing}\n${target}`)
        await git('add', '-A')
        await git('commit', '-q', '-m', `build ${named}`)
        const platforms = build.startsWith(win) ? ['win'] : ['macos', 'linux', 'win']
        for (const platform of platforms) {
          for (const args of [['--platform', platform], ['--platform', platform, '--paths']]) {
            const refused = await run(args)
            assert.equal(refused.status, 1, `${build} ${args.join(' ')}`)
            assert.ok(
              refused.stderr.startsWith(`engine-key: ${build} names ${named}, which engine/engine-key.test-paths leaves out of every engine key`),
              refused.stderr,
            )
          }
        }
        await git('reset', '--hard', '-q', base)
        await git('clean', '-fdq')
      }
    }),
  )

  test(
    'series lines, comments, ordering, CRLF, validation and platform tagging',
    withFixture(async ({ root, keys, write, change, commit, run, git }) => {
      const base = await git('rev-parse', 'HEAD')
      const before = await keys()
      write('engine/patches/chromium-linux-new.patch', 'new\n')
      const linuxLine = await change(
        'engine/patches/series',
        series.replace('chromium chromium-linux-only.patch linux\n', 'chromium chromium-linux-only.patch linux\nchromium chromium-linux-new.patch linux\n'),
      )
      assertKeys(before, linuxLine, { macos: false, linux: true, win: false })
      write('engine/patches/chromium-mac-new.patch', 'new\n')
      const macLine = await change(
        'engine/patches/series',
        readFileSync(join(root, 'engine/patches/series'), 'utf8').replace(
          'chromium chromium-mac-only.patch mac\n',
          'chromium chromium-mac-only.patch mac\nchromium chromium-mac-new.patch mac\n',
        ),
      )
      assertKeys(linuxLine, macLine, { macos: true, linux: false, win: false })

      await git('reset', '--hard', '-q', base)
      await git('clean', '-fd', '-q')
      const commented = await change(
        'engine/patches/series',
        `${series}\n# another comment\n`.replace('chromium chromium-shared.patch', 'chromium chromium-shared.patch  # why'),
      )
      assertKeys(before, commented, { macos: false, linux: false, win: false })
      const reordered = await change(
        'engine/patches/series',
        series.replace('layer engine/chromium\n', '').replace('chromium chromium-shared.patch\n', 'layer engine/chromium\nchromium chromium-shared.patch\n'),
      )
      assertKeys(commented, reordered, { macos: true, linux: true, win: false })

      await git('reset', '--hard', '-q', base)
      const crlf = await change('engine/patches/series', series.replaceAll('\n', '\r\n'))
      assert.deepEqual(crlf, before)
      assertKeys(crlf, await change('engine/patches/chromium-linux-only.patch', 'linux, changed\n'), { macos: false, linux: true, win: false })

      await git('reset', '--hard', '-q', base)
      assertKeys(
        before,
        await change('engine/patches/series', series.replace('chromium chromium-shared.patch\n', 'chromium chromium-shared.patch linux\n')),
        { macos: true, linux: false, win: true },
      )

      await git('reset', '--hard', '-q', base)
      write('engine/patches/series', series.replace('chromium chromium-linux-only.patch linux', 'chromium chromium-linux-only.patch windows'))
      await assert.rejects(() => commit())
      const unknown = await run(['--platform', 'macos'])
      assert.equal(unknown.status, 1)
      assert.match(unknown.stderr, /^engine-key: .*engine\/patches\/series is invalid: series:4: unknown platform windows/)
      write('engine/patches/series', series)
      write('engine/patches/chromium-unlisted.patch', 'unlisted\n')
      await assert.rejects(() => commit())
      const unlisted = await run(['--platform', 'linux'])
      assert.equal(unlisted.status, 1)
      assert.match(unlisted.stderr, /^engine-key: .*patches missing from series: chromium-unlisted\.patch/)
    }),
  )

  test(
    'the Linux layer apply.sh copies exactly what copies.tsv lists and rejects malformed rows',
    { skip: spawnSync('rsync', ['--version']).status !== 0 && 'needs rsync' },
    withFixture(async ({ root, keys, write, commitOnly, batch, git, change, run }) => {
      const src = mkdtempSync(join(tmpdir(), 'engine-key-src-'))
      try {
        for (const [, target] of copies.filter(([source]) => source.startsWith('engine/chromium/'))) {
          mkdirSync(dirname(join(src, target)), { recursive: true })
          writeFileSync(join(src, target), 'helium\n')
        }
        const applied = await spawnAsync(join(root, 'engine/ardiacore-linux/apply.sh'), [], { env: { ...gitEnv, CHROMIUM_SRC: src } })
        assert.equal(applied.status, 0, applied.stderr)
        const written = []
        const walk = (dir) => {
          for (const name of readdirSync(dir)) {
            const path = join(dir, name)
            if (statSync(path).isDirectory()) walk(path)
            else written.push(relative(src, path))
          }
        }
        walk(src)
        const own = Object.keys(files)
          .filter((path) => path.startsWith('engine/ardiacore-linux/src/'))
          .map((path) => path.slice('engine/ardiacore-linux/src/'.length))
        assert.deepEqual(written.sort(), [...copies.map(([, target]) => target), ...own].sort())
        for (const [source, target] of copies) {
          assert.equal(readFileSync(join(src, target), 'utf8'), readFileSync(join(root, source), 'utf8'))
        }
        const listed = await spawnAsync(join(root, 'engine/ardiacore-linux/apply.sh'), ['--paths'])
        assert.deepEqual(listed.stdout.trim().split('\n'), copies.map(([, target]) => target))
        let before = await keys()
        for (const [source] of copies) {
          const after = await change(source, `${readFileSync(join(root, source), 'utf8')}more\n`)
          assert.notEqual(after.linux, before.linux, `${source} should move the Linux key`)
          before = after
        }
        const base = await git('rev-parse', 'HEAD')
        const badRows = [
          'packages/ardiacore/ios/page_script.js\tardia/core/page_script.js\r',
          'packages/ardiacore/ios/page_script.js\tardia/core/page_script.js\textra',
          'engine/ardiacore-linux/../../README.md\tardia/core/readme',
          'packages/ardiacore/ios/page_script.js\t/ardia/core/page_script.js',
          '\tpackages/ardiacore/ios/page_script.js\tardia/core/page_script.js',
          'engine/input\\literal.cc\tardia/core/literal.cc',
        ]
        const badRevs = []
        for (const line of badRows) {
          write('engine/ardiacore-linux/copies.tsv', `engine/ardiacore/src/ardia/core/ac_hooks.h\tardia/core/ac_hooks.h\n${line}\n`)
          const badListed = await spawnAsync(join(root, 'engine/ardiacore-linux/apply.sh'), ['--paths'])
          assert.notEqual(badListed.status, 0)
          assert.match(badListed.stderr, /copies\.tsv:2/)
          badRevs.push(await commitOnly('bad copies'))
          await git('reset', '--hard', '-q', base)
        }
        for (const msg of await batch(badRevs.map((rev) => ['linux', rev]))) {
          assert.match(msg, /^error .*copies\.tsv:2/)
        }
        const badRowCli = await run(['--platform', 'linux', badRevs[0]])
        assert.equal(badRowCli.status, 1)
        assert.match(badRowCli.stderr, /^engine-key: .*copies\.tsv:2/)
      } finally {
        rmSync(src, { recursive: true, force: true })
      }
    }),
  )

  test('the real Linux layer names its copies only in copies.tsv', () => {
    const script = readFileSync(join(repo, 'engine/ardiacore-linux/apply.sh'), 'utf8')
    const parents = script.split('\n').filter((line) => /\$\{?here\}?\/\.\./.test(line))
    assert.deepEqual(parents, ['repo=$(cd "$here/../.." && pwd)'])
    assert.doesNotMatch(script, /packages\/ardiacore|\.\.\/ardiacore|\.\.\/chromium|page_script|ac_hooks|product_logo/)
    const table = readFileSync(join(repo, 'engine/ardiacore-linux/copies.tsv'), 'utf8').trim().split('\n')
    for (const row of table) {
      const [source] = row.split('\t')
      assert.ok(existsSync(join(repo, source)), `${source} is in copies.tsv but not in the checkout`)
    }
  })

  test(
    'platforms, aliases, commit/tree args and missing key paths',
    withFixture(async ({ key, run, change, git, write, commit }) => {
      const [macos, linux, windows] = await Promise.all([key('macos'), key('linux'), key('win')])
      assert.match(macos, /^[0-9a-f]{40}$/)
      assert.match(linux, /^[0-9a-f]{40}$/)
      assert.notEqual(macos, linux)
      assert.match(windows, /^[0-9a-f]{40}$/)
      assert.notEqual(windows, macos)
      assert.notEqual(windows, linux)
      const [macAlias, winAlias, envLinux, envMac, envWin, eqLinux, native, badPlat, bogus, help, platHelp] = await Promise.all([
        key('mac'),
        key('windows'),
        run([], { AC_TARGET_OS: 'linux' }),
        run([], { AC_TARGET_OS: 'mac' }),
        run([], { AC_TARGET_OS: 'win' }),
        run(['--platform=linux']),
        run([]),
        run(['--platform', 'bsd']),
        run(['--bogus']),
        run(['--help']),
        run(['--platform', 'linux', '--help']),
      ])
      assert.equal(macAlias, macos)
      assert.equal(winAlias, windows)
      assert.equal(envLinux.stdout.trim(), linux)
      assert.equal(envMac.stdout.trim(), macos)
      assert.equal(envWin.stdout.trim(), windows)
      assert.equal(eqLinux.stdout.trim(), linux)
      if (process.platform === 'darwin') assert.equal(native.stdout.trim(), macos)
      if (process.platform === 'linux') assert.equal(native.stdout.trim(), linux)
      assert.equal(badPlat.status, 1)
      assert.match(badPlat.stderr, /^engine-key: unknown platform bsd: macos, linux or win/)
      assert.notEqual(bogus.status, 0)
      assert.match(bogus.stderr, /unrecognized arguments: --bogus/)
      assert.equal(help.status, 0)
      assert.match(platHelp.stdout, /--platform macos\|linux\|win/)
      const badRev = await run(['--platform', 'macos', 'no-such-commit'])
      assert.equal(badRev.status, 1)
      assert.match(badRev.stderr, /^engine-key: no-such-commit isn't a commit or tree/)

      await change('engine/patches/chromium-shared.patch', 'later\n')
      assert.equal(await key('macos', 'HEAD~1'), macos)
      assert.equal(await key('linux', 'HEAD~1'), linux)
      assert.equal(await key('linux', await git('rev-parse', 'HEAD~1^{tree}')), linux)

      await git('rm', '-q', 'packages/ardiacore/ios/page_script.js')
      await git('commit', '-q', '-m', 'no page script')
      const noPageScript = await run(['--platform', 'linux'])
      assert.equal(noPageScript.status, 1)
      assert.match(noPageScript.stderr, /^engine-key: .*copies packages\/ardiacore\/ios\/page_script\.js, which is not there/)
      assert.equal((await run(['--platform', 'macos'])).status, 0)
      write('packages/ardiacore/ios/page_script.js', 'page\n')
      await commit()
      await git('rm', '-q', '-r', '--cached', 'apps/browser/assets/offline-game')
      await git('commit', '-q', '-m', 'no game')
      const result = await run(['--platform', 'macos'])
      assert.equal(result.status, 1)
      assert.match(result.stderr, /^engine-key: .*has no apps\/browser\/assets\/offline-game/)
    }),
  )

  test('the real checkout scopes --paths to each platform', async () => {
    const pathsOf = async (platform) => {
      const { stdout } = await execFileAsync(join(repo, 'engine/engine-key.sh'), ['--platform', platform, '--paths'], { encoding: 'utf8' })
      return stdout.trim().split('\n')
    }
    const [macos, linux] = await Promise.all([pathsOf('macos'), pathsOf('linux')])
    for (const specs of [macos, linux]) {
      assert.deepEqual(specs.slice(0, 3), ['engine', 'apps/browser/assets/offline-game', 'apps/browser/assets/offline-game-pipeline'])
      assert.ok(specs.includes(':(exclude,glob)engine/engine-key.*'))
    }
    assert.ok(macos.includes(':(exclude)engine/ardiacore-linux'))
    assert.ok(macos.includes(`:(exclude)${ardia}/ac_external_apps_linux.cc`))
    assert.ok(macos.includes(':(exclude)engine/patches/chromium-linux-window-state.patch'))
    assert.ok(!macos.includes('packages/ardiacore/ios/page_script.js'))
    assert.ok(linux.includes('packages/ardiacore/ios/page_script.js'))
    assert.ok(linux.includes(`:(exclude)${ardia}/ac_external_apps.mm`))
    assert.ok(linux.includes(':(exclude)engine/patches/chromium-window-hosted-mac.patch'))
    assert.ok(!linux.includes(':(exclude)engine/ardiacore'))
    assert.ok(!linux.some((spec) => spec === ':(exclude)engine/ardiacore/src/ardia/core/ac_hooks.h' || spec === ':(exclude)engine/ardiacore/src/ardia/core' || spec === ':(exclude)engine/ardiacore/src'))
    assert.ok(linux.includes(':(exclude)engine/ardiacore/apply.sh'))
    assert.ok(!linux.includes(`:(exclude)${ardia}/ac_external_apps.h`))
  })

  test('the real checkout keys no engine tooling file that no build file names', async () => {
    assert.deepEqual(
      await keyInputsNoBuildNames(repo),
      [],
      'no build step names these, so an edit to one would move an engine key without changing the engine: list it in ' +
        'engine/engine-key.test-paths, or a Windows-only one in key-inputs.json excluded',
    )
  })

  test(
    'a dropped exclusion or a new dev-only file brings back a key input that no build file names',
    withFixture(async ({ root, write, git }) => {
      const allowlist = 'engine/desktop-unsupported-ops.json'
      const heliumCheck = 'engine/patches/build/helium-check-build.py'
      const syntaxCheck = `${win}/syntax_check.py`
      const flaggedNow = async () => {
        await git('add', '-A')
        await git('commit', '-q', '--allow-empty', '-m', 'state')
        return keyInputsNoBuildNames(root)
      }
      write('scripts/engine/op-coverage.test.mjs', `read("${allowlist}")\n`)
      const clean = await flaggedNow()
      for (const path of [allowlist, heliumCheck, syntaxCheck]) {
        assert.ok(!clean.some((line) => line.startsWith(`${path} `)), clean.join('\n'))
      }

      const patterns = readFileSync(join(root, 'engine/engine-key.test-paths'), 'utf8')
      write('engine/engine-key.test-paths', patterns.replace(`${allowlist}\n`, '').replace(`${heliumCheck}\n`, ''))
      declare(root, write, (declared) => {
        declared.excluded = declared.excluded.filter((path) => path !== syntaxCheck)
      })
      write('engine/new-allowlist.json', '[]\n')
      write('scripts/engine/new-allowlist.test.mjs', 'read("engine/new-allowlist.json")\n')
      write('engine/patches/build/01-sync.sh', 'python3 "$(dirname "$0")/chromium-pin.py"\n')
      write('engine/patches/build/chromium-pin.py', 'pin\n')
      write('engine/patches/build/pin.py', 'a dev-only pin check\n')
      write('engine/patches/build/02-gn-args.sh', 'cp "$(dirname "$0")/pin.py.bak" pin.py~ pin.py.-backup .\nrun chromium-pin.py.\n')
      write('scripts/engine/new-allowlist.test.py', 'open("engine/new-allowlist.json")\n')
      write('scripts/engine/new-allowlist.test.sh', 'cat engine/new-allowlist.json\n')
      write('apps/docs/docs/ops.mdx', 'The allowlist is `engine/new-allowlist.json`.\n')
      write('engine/patches/build/tools/check-symbols.py', 'a dev-only symbol check\n')
      const dropped = await flaggedNow()
      assert.ok(dropped.includes(`${allowlist} (linux, macos)`), dropped.join('\n'))
      assert.ok(dropped.includes(`${heliumCheck} (linux, macos, win)`), dropped.join('\n'))
      assert.ok(dropped.includes(`${syntaxCheck} (win)`), dropped.join('\n'))
      assert.ok(dropped.includes('engine/new-allowlist.json (linux, macos)'), dropped.join('\n'))
      assert.ok(dropped.includes('engine/patches/build/pin.py (linux, macos, win)'), dropped.join('\n'))
      assert.ok(dropped.includes('engine/patches/build/tools/check-symbols.py (linux, macos, win)'), dropped.join('\n'))
      assert.ok(!dropped.some((line) => line.startsWith('engine/patches/build/chromium-pin.py ')), dropped.join('\n'))

      write(`${win}/05-build.sh`, 'python3 "$(dirname "$0")/syntax_check.py"\n')
      const namedByBuild = await flaggedNow()
      assert.ok(!namedByBuild.some((line) => line.startsWith(`${syntaxCheck} `)), namedByBuild.join('\n'))
    }),
  )

  test('every workflow names the platform of each engine key it computes', () => {
    const dir = join(repo, '.github/workflows')
    for (const name of readdirSync(dir).filter((file) => file.endsWith('.yml'))) {
      for (const line of readFileSync(join(dir, name), 'utf8').split('\n')) {
        if (line.includes('$(engine/engine-key.sh')) {
          assert.match(line, /engine\/engine-key\.sh --platform (macos|linux|win)\b/, `${name}: ${line.trim()}`)
        }
      }
    }
  })

  for (const table of PREBUILT_TABLES) {
    test(`${table} rows are key, tag, SHA-256 and an optional built key, each key once`, () => {
      const seen = new Set()
      for (const fields of rows(table)) {
        assert.ok(fields.length === 3 || fields.length === 4, fields.join('\t'))
        const [key, tag, sha, built] = fields
        assert.match(key, /^[0-9a-f]{40}$/)
        assert.match(tag, /^(engine-[0-9a-f]{12}|\d+\.\d+\.\d+(-nightly\.\d+)?)$/)
        assert.match(sha, /^[0-9a-f]{64}$/)
        if (built !== undefined) {
          assert.match(built, /^[0-9a-f]{40}$/)
          assert.notEqual(built, key)
          if (tag.startsWith('engine-')) assert.equal(tag, `engine-${built.slice(0, 12)}`)
        } else if (tag.startsWith('engine-')) {
          assert.equal(tag, `engine-${key.slice(0, 12)}`)
        }
        assert.ok(!seen.has(key), `${key} is listed twice`)
        seen.add(key)
      }
    })
  }

  test(
    'the macOS fetch-engine.sh downloads the archive a row names by its built key',
    { skip: !(shasum && xz) && 'needs shasum and xz' },
    withFixture(async ({ root, key, git }) => {
      const script = 'packages/ardiacore/scripts/fetch-engine.sh'
      mkdirSync(join(root, 'packages/ardiacore/scripts'), { recursive: true })
      copyFileSync(join(repo, script), join(root, script))
      copyFileSync(join(repo, 'packages/ardiacore/scripts/engine-match.sh'), join(root, 'packages/ardiacore/scripts/engine-match.sh'))
      writeFileSync(join(root, '.gitignore'), 'apps/browser/build-ardiacore/\n')
      const built = 'f'.repeat(40)
      const tag = `engine-${built.slice(0, 12)}`
      const assets = `${root}-assets`
      const framework = join(assets, 'pack', 'Chromium Framework.framework', 'Versions', 'Current')
      mkdirSync(framework, { recursive: true })
      writeFileSync(join(framework, 'Chromium Framework'), 'engine')
      mkdirSync(join(assets, tag), { recursive: true })
      const archive = join(assets, tag, `ArdiaCore-${built.slice(0, 12)}.tar.xz`)
      await execFileAsync('tar', ['-cJf', archive, '-C', join(assets, 'pack'), 'Chromium Framework.framework'])
      const sha = createHash('sha256').update(readFileSync(archive)).digest('hex')
      const macos = await key('macos')
      writeFileSync(join(root, 'packages/ardiacore/prebuilt-engines.tsv'), `# fixture\n${macos}\t${tag}\t${sha}\t${built}\n`)
      await git('add', '-A')
      await git('commit', '-q', '-m', 'table')
      const fetch = (env = {}) =>
        spawnAsync(join(root, script), [], {
          cwd: root,
          env: { ...gitEnv, ARDIACORE_PREBUILT_REPO: 'invalid/invalid', ARDIACORE_ENGINE_TAG_REMOTE: `${root}-no-remote`, ...env },
        })
      try {
        const fetched = await fetch({ ARDIACORE_PREBUILT_ASSETS: `file://${assets}` })
        assert.equal(fetched.status, 0, fetched.stderr)
        assert.equal(fetched.stdout.trim(), join(root, 'apps/browser/build-ardiacore/prebuilt', macos.slice(0, 12), 'Chromium Framework.framework'))
        assert.match(
          readFileSync(join(root, 'apps/browser/build-ardiacore/prebuilt', macos.slice(0, 12), 'engine-match'), 'utf8'),
          new RegExp(`^match=exact key=${macos} version=${tag} source= public_tree=[0-9a-f]{64}\n$`),
        )
        appendFileSync(join(root, ardia, 'ac_external_apps_linux.cc'), 'uncommitted\n')
        const dirtyLinux = await fetch()
        assert.equal(dirtyLinux.status, 0, dirtyLinux.stderr)
        appendFileSync(join(root, ardia, 'ac_external_apps.mm'), 'uncommitted\n')
        const dirtyMac = await fetch()
        assert.notEqual(dirtyMac.status, 0)
        assert.match(dirtyMac.stderr, /ac_external_apps\.mm \(in the macOS engine key\) have uncommitted changes/)
      } finally {
        rmSync(assets, { recursive: true, force: true })
      }
    }),
  )

  test(
    'a layer copy of a foreign GN unit stays in --paths for that platform',
    withFixture(async ({ root, key, pathspecs, dirty, git }) => {
      const borrowed = `${ardia}/ac_external_apps.mm`
      appendFileSync(join(root, 'engine/ardiacore-linux/copies.tsv'), `${borrowed}\tborrowed/ac_external_apps.mm\n`)
      await git('add', '-A')
      await git('commit', '-q', '-m', 'copy foreign unit')
      const before = await key('linux')
      const linuxPaths = await pathspecs('linux')
      assert.ok(!linuxPaths.includes(`:(exclude)${borrowed}`), linuxPaths.join('\n'))
      appendFileSync(join(root, borrowed), 'edit\n')
      assert.match(await dirty('linux'), /ac_external_apps\.mm/)
      await git('add', '-A')
      await git('commit', '-q', '-m', 'edit borrowed unit')
      assert.notEqual(await key('linux'), before)
    }),
  )

  test(
    'the macOS and Linux keys of every revision that added a prebuilt row and HEAD match the two-platform code',
    { skip: !inRepo(frozenBase) && `needs the history back to ${frozenBase.slice(0, 12)} (fetch-depth: 0)` },
    async () => {
      prefetchKeyHistory()
      const revisions = pinnedRevisions()
      assert.ok(revisions.length >= 100, `found ${revisions.length} revisions that added a prebuilt row`)
      const frozen = frozenScript()
      try {
        const current = join(repo, 'engine/engine-key.py')
        const batchCheck = spawnSync('git', ['cat-file', '--batch-check'], {
          cwd: repo,
          env: gitEnv,
          input: revisions.map((rev) => `${rev}:engine/engine-key.test-paths\n`).join(''),
          encoding: 'utf8',
        })
          .stdout.trim()
          .split('\n')
        const hasRule = new Set(revisions.filter((_, i) => batchCheck[i] && !batchCheck[i].endsWith(' missing')))
        const keyed = new Map(revisions.map((rev) => [rev, rev]))
        await Promise.all(splitChunks([...hasRule], 8).map(async (chunk) => {
          for (const rev of chunk) keyed.set(rev, await treeWithoutAsync('engine/engine-key.test-paths', rev))
        }))
        const headWithoutRule = await treeWithoutAsync('engine/engine-key.test-paths', 'HEAD')
        const curItems = [
          ...revisions.flatMap((rev) => ['macos', 'linux'].map((p) => [p, keyed.get(rev)])),
          ['macos', headWithoutRule],
          ['linux', headWithoutRule],
          ['macos', 'HEAD'],
          ['linux', 'HEAD'],
        ]
        const frzItems = [
          ...revisions.flatMap((rev) => ['macos', 'linux'].map((p) => [p, rev])),
          ['macos', 'HEAD'],
          ['linux', 'HEAD'],
        ]
        const patterns = execFileSync('git', ['show', 'HEAD:engine/engine-key.test-paths'], { cwd: repo, env: gitEnv, encoding: 'utf8' })
          .split('\n')
          .filter(Boolean)
        const pathsOf = (script, platform) =>
          execFileAsync('python3', ['-I', script, '--platform', platform, '--paths'], { cwd: repo, env: gitEnv }).then((r) => r.stdout)

        const [curChunks, frzChunks, curMacPaths, frzMacPaths, curLinPaths, frzLinPaths] = await Promise.all([
          Promise.all(splitChunks(curItems, 8).map((chunk) => runBatch(current, chunk, repo))),
          Promise.all(splitChunks(frzItems, 8).map((chunk) => runBatch(frozen.script, chunk, repo))),
          pathsOf(current, 'macos'),
          pathsOf(frozen.script, 'macos'),
          pathsOf(current, 'linux'),
          pathsOf(frozen.script, 'linux'),
        ])
        const curGot = curChunks.flat()
        const frzGot = frzChunks.flat()
        const wrong = []
        for (let i = 0; i < frzItems.length; i++) {
          if (curGot[i] !== frzGot[i] || !/^[0-9a-f]{40}$/.test(curGot[i])) {
            wrong.push(`${frzItems[i][1]} ${frzItems[i][0]}: ${frzGot[i]} -> ${curGot[i]}`)
          }
        }
        assert.deepEqual(wrong, [])
        assert.match(curGot.at(-2), /^[0-9a-f]{40}$/, 'macos key of HEAD')
        assert.match(curGot.at(-1), /^[0-9a-f]{40}$/, 'linux key of HEAD')
        const suffix = patterns.map((pattern) => `:(exclude,glob)${pattern}\n`).join('')
        assert.equal(curMacPaths, frzMacPaths + suffix, 'macos --paths')
        assert.equal(curLinPaths, frzLinPaths + suffix, 'linux --paths')
      } finally {
        frozen.cleanup()
      }
    },
  )

  test('the real checkout has a Windows key and --paths scoped to the Windows build', async () => {
    const runWin = async (...args) => {
      const { stdout } = await execFileAsync(join(repo, 'engine/engine-key.sh'), ['--platform', 'win', ...args], {
        cwd: repo,
        env: gitEnv,
        encoding: 'utf8',
      })
      return stdout.trim()
    }
    const [winKey, rawSpecs] = await Promise.all([runWin(), runWin('--paths')])
    assert.match(winKey, /^[0-9a-f]{40}$/)
    const specs = rawSpecs.split('\n')
    for (const spec of [
      'engine/chromium/src',
      'engine/patches/build',
      'scripts/windows/engine',
      'engine/patches/series.py',
      `:(exclude)${win}/prebuilt.json`,
      `:(exclude)${win}/check_inputs.py`,
    ]) {
      assert.ok(specs.includes(spec), spec)
    }
    assert.ok(!specs.includes('engine'))
    const linux = specs.filter((spec) => spec.startsWith('engine/ardiacore-linux'))
    assert.ok(linux.length > 0)
    assert.ok(linux.every((spec) => spec.startsWith('engine/ardiacore-linux/src/ardia/linux/')), linux.join(', '))
    assert.ok(!specs.includes('engine/ardiacore-linux/src/ardia/linux/ac_linux_host.cc'))
    assert.ok(!specs.includes('engine/patches/chromium-linux-window-state.patch'))
    assert.ok(!specs.includes('engine/patches/chromium-window-hosted-mac.patch'))
    for (const line of readFileSync(join(repo, 'engine/patches/series'), 'utf8').split('\n')) {
      const fields = line.split('#')[0].trim().split(/\s+/)
      if (fields[0] !== 'chromium') continue
      const platforms = (fields[2] ?? 'all').split(',')
      const onWindows = platforms.includes('all') || platforms.includes('win')
      assert.equal(specs.includes(`engine/patches/${fields[1]}`), onWindows, `${fields[1]} on Windows`)
    }
  })

  test(
    'Windows key-inputs evolution, fallback plan, trees, resources, exclusions and security',
    withFixture(async (fx) => {
      const base = await fx.git('rev-parse', 'HEAD')
      const first = await fx.key('win')
      declare(fx.root, fx.write, (declared) => declared.files.push('engine/ardiacore/src/ardia/core/ac_later_hooks.h'))
      fx.write('engine/ardiacore/src/ardia/core/ac_later_hooks.h', 'later\n')
      const later = await fx.commit('later inputs')
      assert.notEqual(later.win, first)
      assert.equal(await fx.key('win', 'HEAD~1'), first)
      fx.write('engine/ardiacore/src/ardia/core/ac_later_hooks.h', 'changed\n')
      assert.notEqual((await fx.commit('a file the later inputs list')).win, later.win)

      await fx.git('reset', '--hard', '-q', base)
      await fx.git('clean', '-fd', '-q')
      await fx.git('rm', '-q', declarationsPath)
      mkdirSync(join(fx.root, 'apps/browser/windows/Ardia'), { recursive: true })
      await fx.git('mv', 'scripts/windows/engine/inputs/EngineApi.h', 'apps/browser/windows/Ardia/EngineApi.h')
      const old = await fx.commit('no key inputs')
      assert.match(old.win, /^[0-9a-f]{40}$/)
      const shared = await fx.change('engine/patches/chromium-shared.patch', 'changed shared\n')
      assertKeys(old, shared, { macos: true, linux: true, win: true })
      assertKeys(shared, await fx.change('engine/patches/chromium-linux-only.patch', 'changed linux\n'), { macos: false, linux: true, win: false })
      await fx.git('rm', '-q', 'apps/browser/windows/Ardia/EngineApi.h')
      await fx.git('commit', '-q', '-m', 'no engine api')
      const refused = await fx.run(['--platform', 'win'])
      assert.notEqual(refused.status, 0)
      assert.match(refused.stderr, /keys commits from 991f98e9e on, and HEAD lacks apps\/browser\/windows\/Ardia\/EngineApi\.h/)

      await fx.git('reset', '--hard', '-q', base)
      await fx.git('clean', '-fd', '-q')
      fx.write('packages/winshared/core.cc', 'shared\n')
      fx.write('packages/winshared/scripts/windows/engine/key-inputs.json', '{"trees": ["packages/winnested"]}\n')
      fx.write('packages/winnested/deep.cc', 'nested\n')
      const beforeTree = await fx.commit('undeclared trees')
      assertKeys(beforeTree, await fx.change('packages/winshared/core.cc', 'before\n'), { macos: false, linux: false, win: false })
      assert.ok(!(await fx.pathspecs('win')).includes('packages/winshared'))
      declare(fx.root, fx.write, (declared) => declared.trees.push('packages/winshared'))
      const declaredTree = await fx.commit('declare a tree')
      const specs = await fx.pathspecs('win')
      assert.ok(specs.includes('packages/winshared'))
      assert.ok(!specs.some((spec) => spec.includes('winnested')))
      const editedTree = await fx.change('packages/winshared/core.cc', 'after\n')
      assertKeys(declaredTree, editedTree, { macos: false, linux: false, win: true })
      assertKeys(editedTree, await fx.change('packages/winnested/deep.cc', 'changed\n'), { macos: false, linux: false, win: false })

      await fx.git('reset', '--hard', '-q', base)
      await fx.git('clean', '-fd', '-q')
      const marker = join(fx.root, '..', `${relative(dirname(fx.root), fx.root)}-ran`)
      const hostile = `open(${JSON.stringify(marker)}, 'w').write('ran')\n`
      fx.write(`${win}/series_win.py`, hostile + readFileSync(join(fx.root, win, 'series_win.py'), 'utf8'))
      fx.write(`${win}/key_inputs.py`, hostile)
      await fx.commit('a plan that writes a file when it is run')
      await fx.key('win')
      await fx.key('win', 'HEAD~1')
      await fx.pathspecs('win')
      assert.ok(!existsSync(marker), 'engine-key ran a file from the keyed revision')
      const source = readFileSync(join(repo, 'engine/engine-key.py'), 'utf8')
      assert.doesNotMatch(source, /\b(exec|eval|compile|__import__)\s*\(/)
      assert.deepEqual(source.match(/spec_from_file_location\([^)]*\)/g), ["spec_from_file_location('ardia_series', path)"])
      assert.match(source, /path = CHECKOUT \/ 'engine\/patches\/series\.py'/)

      await fx.git('reset', '--hard', '-q', base)
      await fx.git('clean', '-fd', '-q')
      fx.write(`${win}/ardia_resources_win.txt`, './scripts/windows/engine/inputs/Ardia.ico chrome/app/theme/chromium/win/chromium.ico\n')
      const dotted = await fx.commit('a ./ resource')
      assert.ok((await fx.pathspecs('win')).includes('scripts/windows/engine'))
      assertKeys(dotted, await fx.change('scripts/windows/engine/inputs/Ardia.ico', 'new icon\n'), { macos: false, linux: false, win: true })
      fx.write(`${win}/ardia_resources_win.txt`, 'apps/../scripts/windows/engine/inputs/Ardia.ico chrome/app/theme/chromium/win/chromium.ico\n')
      await assert.rejects(() => fx.commit('a resource with ..'))

      await fx.git('reset', '--hard', '-q', base)
      await fx.git('clean', '-fd', '-q')
      assert.equal(await fx.dirty('win'), '')
      rmSync(join(fx.root, win, 'prebuilt_test.py'))
      rmSync(join(fx.root, win, 'check_inputs.py'))
      rmSync(join(fx.root, win, 'patches/chromium-win-unlisted.patch'))
      assert.equal(await fx.dirty('win'), '')
      rmSync(join(fx.root, win, 'patches/chromium-win-own.patch'))
      assert.notEqual(await fx.dirty('win'), '')

      await fx.git('reset', '--hard', '-q', base)
      await fx.git('clean', '-fd', '-q')
      const beforeRes = await fx.keys()
      assertKeys(
        beforeRes,
        await fx.change(`${win}/ardia_resources_win.txt`, 'scripts/windows/engine/inputs/Ardia.ico chrome/app/other.ico\n'),
        { macos: false, linux: false, win: true },
      )
      await fx.git('rm', '-q', `${win}/ardia_resources_win.txt`)
      await fx.git('commit', '-q', '-m', 'no resource list')
      const missingRes = await fx.run(['--platform', 'win'])
      assert.notEqual(missingRes.status, 0)
      assert.match(missingRes.stderr, /reads scripts\/windows\/engine\/ardia_resources_win\.txt, which is not there/)
      fx.write(`${win}/ardia_resources_win.txt`, 'scripts/windows/engine/inputs/Ardia.ico chrome/app/theme/chromium/win/chromium.ico\n')
      declare(fx.root, fx.write, (declared) => declared.excluded.push(`${win}/ardia_resources_win.txt`))
      await fx.git('add', '-A')
      await fx.git('commit', '-q', '-m', 'exclude the resource list')
      const excludedRes = await fx.run(['--platform', 'win'])
      assert.notEqual(excludedRes.status, 0)
      assert.match(excludedRes.stderr, /reads scripts\/windows\/engine\/ardia_resources_win\.txt, which the key inputs exclude/)
    }),
  )

  test(
    'invalid Windows key-inputs.json, extra layers and symlinks have no Windows key',
    withFixture(async (fx) => {
      const base = await fx.git('rev-parse', 'HEAD')
      const invalidCases = [
        ['a path with ..', (declared) => declared.trees.push('../outside'), /trees must be a list of relative paths/],
        ['an absolute path', (declared) => declared.files.push('/etc/passwd'), /files must be a list of relative paths/],
        ['an unknown field', (declared) => Object.assign(declared, { run: 'x' }), /expected exactly the fields/],
        ['a file under an excluded path', (declared) => declared.files.push('engine/patches/build/tests/test_tooling.py'), /reads engine\/patches\/build\/tests\/test_tooling\.py, which the key inputs exclude/],
        ['a file an excluded pattern matches', (declared) => declared.files.push(`${win}/prebuilt_test.py`), /which the key inputs exclude/],
        ['an exclusion outside every declared tree', (declared) => declared.excluded.push('engine/chromium/src'), /excluded must name paths inside a declared tree, not engine\/chromium\/src/],
      ]
      const badRevs = []
      for (const [name, edit] of invalidCases) {
        declare(fx.root, fx.write, edit)
        const pathsRes = await fx.run(['--platform', 'win', '--paths'])
        assert.notEqual(pathsRes.status, 0, `${name} --paths`)
        badRevs.push(await fx.commitOnly(name))
        await fx.git('reset', '--hard', '-q', base)
      }
      const extraLines = [
        'layer engine/ardiacore-extra',
        'layer engine/ardiacore-extra all',
        'layer engine/ardiacore-extra mac,linux,win',
        'layer engine/ardiacore-extra win',
      ]
      const extraRevs = []
      for (const line of extraLines) {
        fx.write('engine/ardiacore-extra/apply.sh', '#!/usr/bin/env bash\n')
        fx.write('engine/ardiacore-extra/src/ardia/extra/host.cc', 'extra host\n')
        fx.write('engine/patches/series', `${series}${line}\n`)
        extraRevs.push(await fx.commitOnly(line))
        await fx.git('reset', '--hard', '-q', base)
        await fx.git('clean', '-fd', '-q')
      }
      const query = [
        ...badRevs.map((rev) => ['win', rev]),
        ...extraRevs.flatMap((rev) => [
          ['win', rev],
          ['macos', rev],
          ['linux', rev],
        ]),
      ]
      const out = await fx.batch(query)
      invalidCases.forEach(([name, , message], i) => {
        assert.match(out[i], /^error /, name)
        assert.match(out[i], message, name)
      })
      extraLines.forEach((line, i) => {
        const off = badRevs.length + i * 3
        assert.match(out[off], /engine\/ardiacore-extra` is a layer for win, and the Windows build runs no series layer yet but engine\/chromium, engine\/ardiacore-desktop/, line)
        assert.match(out[off + 1], /^[0-9a-f]{40}$/, `${line} macos`)
        assert.match(out[off + 2], /^[0-9a-f]{40}$/, `${line} linux`)
      })
      const [invalidCli, extraCli] = await Promise.all([
        fx.run(['--platform', 'win', badRevs[0]]),
        fx.run(['--platform', 'win', extraRevs[0]]),
      ])
      assert.equal(invalidCli.status, 1)
      assert.match(invalidCli.stderr, /^engine-key: .*trees must be a list of relative paths/)
      assert.equal(extraCli.status, 1)
      assert.match(extraCli.stderr, /^engine-key: .*engine\/ardiacore-extra` is a layer for win/)

      if (process.platform !== 'win32') {
        rmSync(join(fx.root, 'scripts/windows/engine/inputs/Ardia.ico'))
        symlinkSync('EngineApi.h', join(fx.root, 'scripts/windows/engine/inputs/Ardia.ico'))
        const symIcon = await fx.commitOnly('a symlinked icon')
        await fx.git('reset', '--hard', '-q', base)
        const listed = join(fx.root, win, 'series-win')
        writeFileSync(join(fx.root, win, 'series-win.real'), readFileSync(listed))
        rmSync(listed)
        symlinkSync('series-win.real', listed)
        const symSeries = await fx.commitOnly('a symlinked series-win')
        const [iconRes, seriesRes, iconCli] = await Promise.all([
          fx.batch([
            ['win', symIcon],
            ['win', symSeries],
          ]),
          fx.run(['--platform', 'win', symSeries]),
          fx.run(['--platform', 'win', symIcon]),
        ])
        assert.match(iconRes[0], /scripts\/windows\/engine\/inputs\/Ardia\.ico are symlinks/)
        assert.match(iconRes[1], /scripts\/windows\/engine\/series-win is a symlink/)
        assert.equal(iconCli.status, 1)
        assert.match(iconCli.stderr, /^engine-key: .*scripts\/windows\/engine\/inputs\/Ardia\.ico are symlinks/)
        assert.equal(seriesRes.status, 1)
        assert.match(seriesRes.stderr, /^engine-key: .*scripts\/windows\/engine\/series-win is a symlink/)
      }
    }),
  )

  test('the first plan engine-key falls back to is the key-inputs.json Windows keys began with', () => {
    const first = JSON.parse(readFileSync(join(repo, 'engine/engine-key.win-v1.json'), 'utf8'))
    assert.deepEqual(Object.keys(first).sort(), [
      'excluded',
      'excluded_patterns',
      'files',
      'resource_lists',
      'series',
      'series_tags',
      'series_win',
      'trees',
      'win_patches',
    ])
    assert.ok(first.files.includes('apps/browser/windows/Ardia/EngineApi.h'))
  })

  test(
    'a revision whose series-win skips and takes keys Windows from the Mac set as it did then',
    withFixture(async (fx) => {
      declare(fx.root, fx.write, (declared) => {
        declared.series_tags = ['all', 'mac', 'win']
      })
      fx.write('engine/patches/series', series.replace('chromium-linux-taken.patch linux,win', 'chromium-linux-taken.patch linux'))
      fx.write(`${win}/series-win`, 'skip chromium-skipped-on-win.patch\ntake chromium-linux-taken.patch\nchromium chromium-win-own.patch\n')
      const legacy = await fx.commit('the skip and take series-win')
      const mac = await fx.change('engine/patches/chromium-mac-only.patch', 'mac, changed\n')
      assertKeys(legacy, mac, { macos: true, linux: false, win: true })
      const skipped = await fx.change('engine/patches/chromium-skipped-on-win.patch', 'skipped, changed\n')
      assertKeys(mac, skipped, { macos: true, linux: false, win: false })
      assertKeys(skipped, await fx.change('engine/patches/chromium-linux-taken.patch', 'taken, changed\n'), { macos: false, linux: true, win: true })
    }),
  )

  test(
    'a series-win of today refuses skip and take lines as series_win.py does, and keys nothing for Windows',
    withFixture(async (fx) => {
      for (const line of ['skip chromium-shared.patch', 'take chromium-linux-only.patch']) {
        fx.write(`${win}/series-win`, `${line}\nchromium chromium-win-own.patch\n`)
        await fx.commitOnly(`a series-win with ${line}`)
        const refused = await fx.run(['--platform', 'win'])
        assert.notEqual(refused.status, 0, line)
        assert.match(refused.stderr, /series-win:1: expected a `chromium` or `layer` line/, line)
        const mac = await fx.run(['--platform', 'macos'])
        assert.equal(mac.status, 0, mac.stderr)
      }
    }),
  )

  test(
    'series multi-platform selectors, retagging, dirty --paths and invalid selectors',
    withFixture(async (fx) => {
      const base = await fx.git('rev-parse', 'HEAD')
      const selectorCases = [
        ['linux,win', { macos: false, linux: true, win: true }],
        ['win', { macos: false, linux: false, win: true }],
        ['mac,win', { macos: true, linux: false, win: true }],
        ['mac,linux', { macos: true, linux: true, win: false }],
        ['mac,linux,win', { macos: true, linux: true, win: true }],
        ['win,linux', { macos: false, linux: true, win: true }],
      ]
      const selSpecs = []
      for (const [selector] of selectorCases) {
        const listedIdx = selSpecs.length
        selSpecs.push({
          from: base,
          message: `list ${selector}`,
          files: [
            ['engine/patches/chromium-set.patch', 'set\n'],
            [
              'engine/patches/series',
              series.replace('chromium chromium-linux-only.patch linux\n', `chromium chromium-linux-only.patch linux\nchromium chromium-set.patch ${selector}\n`),
            ],
          ],
        })
        selSpecs.push({
          from: `:${listedIdx + 1}`,
          message: `edit ${selector}`,
          files: [['engine/patches/chromium-set.patch', 'set, changed\n']],
        })
      }
      selSpecs.push({
        from: base,
        message: 'retag shared linux,win',
        files: [['engine/patches/series', series.replace('chromium chromium-shared.patch\n', 'chromium chromium-shared.patch linux,win\n')]],
      })
      const badSelectors = ['windows', 'linux,', ',win', 'linux,linux', 'all,win', 'linux;win', 'Linux']
      for (const selector of badSelectors) {
        selSpecs.push({
          from: base,
          message: `bad ${selector}`,
          files: [['engine/patches/series', series.replace('chromium chromium-linux-only.patch linux', `chromium chromium-linux-only.patch ${selector}`)]],
        })
      }
      const imported = await importCommits(fx, selSpecs)
      const selCount = selectorCases.length * 2 + 1
      const allRevs = [base, ...imported.slice(0, selCount)]
      const badRevs = imported.slice(selCount)
      const out = (await Promise.all(splitChunks(allRevs.flatMap((rev) => ['macos', 'linux', 'win'].map((p) => [p, rev])), 4).map((chunk) => fx.batch(chunk)))).flat()
      const at = (idx) => ({ macos: out[idx * 3], linux: out[idx * 3 + 1], win: out[idx * 3 + 2] })
      const before = at(0)
      selectorCases.forEach(([sel, expected], i) => {
        assertKeys(before, at(1 + i * 2), expected, `${sel} listed`)
        assertKeys(at(1 + i * 2), at(2 + i * 2), expected, `${sel} edited`)
      })
      assertKeys(before, at(1 + selectorCases.length * 2), { macos: true, linux: false, win: false }, 'retag shared linux,win')

      fx.write('engine/patches/chromium-set.patch', 'set\n')
      await fx.change(
        'engine/patches/series',
        series.replace('chromium chromium-linux-only.patch linux\n', 'chromium chromium-linux-only.patch linux\nchromium chromium-set.patch linux,win\n'),
      )
      for (const platform of ['macos', 'linux', 'win']) assert.equal(await fx.dirty(platform), '', platform)
      appendFileSync(join(fx.root, 'engine/patches/chromium-set.patch'), 'uncommitted\n')
      assert.equal(await fx.dirty('macos'), '')
      assert.notEqual(await fx.dirty('linux'), '')
      assert.notEqual(await fx.dirty('win'), '')
      assert.ok((await fx.pathspecs('macos')).includes(':(exclude)engine/patches/chromium-set.patch'))

      const badOut = (await Promise.all(splitChunks(badRevs.flatMap((rev) => ['macos', 'linux', 'win'].map((p) => [p, rev])), 4).map((chunk) => fx.batch(chunk)))).flat()
      for (const msg of badOut) assert.match(msg, /^error .*unknown platform/)
      const badSelCli = await fx.run(['--platform', 'macos', badRevs[0]])
      assert.equal(badSelCli.status, 1)
      assert.match(badSelCli.stderr, /^engine-key: .*unknown platform/)
    }),
  )

  test(
    'desktop layer linux,win and win-only layer behavior',
    withFixture(async (fx) => {
      const before = await fx.keys()
      assertKeys(before, await fx.change('engine/ardiacore-desktop/src/ardia/desktop/host.cc', 'desktop host\n'), { macos: false, linux: true, win: true })
      const added = await fx.keys()
      fx.write('engine/patches/series', series.replace('layer engine/ardiacore-desktop linux\n', 'layer engine/ardiacore-desktop linux,win\n'))
      await fx.git('add', '-A')
      await fx.git('commit', '-q', '-m', 'the desktop layer for linux,win')
      assert.deepEqual(await fx.keys(), added)
      assert.ok((await fx.pathspecs('macos')).includes(':(exclude)engine/ardiacore-desktop'))
      assert.ok(!(await fx.pathspecs('linux')).some((spec) => spec.includes('ardiacore-desktop')))
      assert.ok((await fx.pathspecs('win')).includes('engine/ardiacore-desktop/src'))
      appendFileSync(join(fx.root, 'engine/ardiacore-desktop/src/ardia/desktop/host.cc'), 'uncommitted\n')
      assert.equal(await fx.dirty('macos'), '')
      assert.notEqual(await fx.dirty('linux'), '')
      assert.notEqual(await fx.dirty('win'), '')
      await fx.git('checkout', '--', '.')

      const snap = { macos: await fx.key('macos'), linux: await fx.key('linux') }
      fx.write('engine/ardiacore-win/apply.sh', '#!/usr/bin/env bash\n')
      fx.write('engine/ardiacore-win/src/ardia/win/host.cc', 'windows host\n')
      fx.write('engine/patches/series', `${series}layer engine/ardiacore-win win\n`)
      const r1 = await fx.commitOnly('a windows layer')
      fx.write('engine/ardiacore-win/src/ardia/win/host.cc', 'windows host, changed\n')
      const r2 = await fx.commitOnly('edit the windows layer')
      const [m1, l1, m2, l2] = await fx.batch([
        ['macos', r1],
        ['linux', r1],
        ['macos', r2],
        ['linux', r2],
      ])
      assert.deepEqual({ macos: m1, linux: l1 }, snap)
      assert.deepEqual({ macos: m2, linux: l2 }, snap)
    }),
  )

  test(
    'GN platform sets, nested blocks, parentheses in strings/comments and unclosed conditions',
    withFixture(async (fx) => {
      const gnSetCases = [
        ['is_linux || is_win', 'ac_desktop.cc', { macos: false, linux: true, win: true }],
        ['!is_mac', 'ac_not_mac.cc', { macos: false, linux: true, win: true }],
        ['is_win', 'ac_win_only.cc', { macos: false, linux: false, win: true }],
        ['!is_linux', 'ac_not_linux_set.cc', { macos: true, linux: false, win: true }],
        ['is_mac || is_win', 'ac_mac_or_win.cc', { macos: true, linux: false, win: true }],
        ['is_mac || is_linux', 'ac_posix.cc', { macos: true, linux: true, win: true }],
        ['!(is_mac || is_linux)', 'ac_neither.cc', { macos: false, linux: false, win: true }],
        ['is_linux && use_ozone', 'ac_ozone.cc', { macos: false, linux: true, win: true }],
        ['(is_linux || is_win) && !is_win', 'ac_grouped.cc', { macos: false, linux: true, win: true }],
        ['!(is_linux && use_ozone)', 'ac_not_ozone.cc', { macos: true, linux: true, win: true }],
        ['is_mac == use_ozone', 'ac_compared.cc', { macos: true, linux: true, win: true }],
        ['defined(invoker.mac) && is_mac', 'ac_defined.cc', { macos: true, linux: false, win: true }],
        ['is_linux ||', 'ac_unreadable.cc', { macos: true, linux: true, win: true }],
        ['enable_desktop', 'ac_flag.cc', { macos: true, linux: true, win: true }],
      ]
      const nestedSetCases = [
        ['ac_nested_win.cc', 'is_linux || is_win', 'is_win', { macos: false, linux: false, win: true }],
        ['ac_nested_flag.cc', 'is_linux || is_win', 'use_ozone', { macos: false, linux: true, win: true }],
      ]
      let blocks = ''
      for (const [condition, unit] of gnSetCases) {
        blocks += `if (${condition}) {\n  ardia_sources += [ "${unit}" ]\n}\n\n`
        fx.write(`${ardia}/${unit}`, `${unit}\n`)
      }
      for (const [unit, outer, inner] of nestedSetCases) {
        blocks += `if (${outer}) {\n  if (${inner}) {\n    ardia_sources += [ "${unit}" ]\n  }\n}\n\n`
        fx.write(`${ardia}/${unit}`, `${unit}\n`)
      }
      const parenUnits = ['ac_quoted.cc', 'ac_escaped.cc', 'ac_commented.cc']
      for (const unit of parenUnits) fx.write(`${ardia}/${unit}`, `${unit}\n`)
      blocks += [
        'if (is_linux || is_win) {\n  ardia_sources += [ "ac_quoted.cc", "ac_escaped.cc", "ac_commented.cc" ]\n}\n',
        'if (is_mac && marker == "(") {\n  ardia_sources += [ "ac_quoted.cc" ]\n}\n',
        'if (is_mac && marker == "\\"(") {\n  ardia_sources += [ "ac_escaped.cc" ]\n}\n',
        'if (is_mac  # (\n) {\n  ardia_sources += [ "ac_commented.cc" ]\n}\n',
      ].join('\n')
      const baseBuild = readFileSync(join(fx.root, ardia, 'BUILD.gn'), 'utf8')
      fx.write(`${ardia}/BUILD.gn`, baseBuild.replace('source_set("ardia") {', `${blocks}\nsource_set("ardia") {`))
      const setBase = await fx.commitOnly('platform sets and paren cases')

      assert.ok((await fx.pathspecs('macos')).includes(`:(exclude)${ardia}/ac_desktop.cc`))
      appendFileSync(join(fx.root, ardia, 'ac_desktop.cc'), 'uncommitted\n')
      assert.equal(await fx.dirty('macos'), '')
      assert.notEqual(await fx.dirty('linux'), '')
      assert.notEqual(await fx.dirty('win'), '')
      await fx.git('checkout', '--', '.')

      const checks = [
        ...gnSetCases.map(([, unit, expected]) => [unit, expected]),
        ...nestedSetCases.map(([unit, , , expected]) => [unit, expected]),
        ...parenUnits.map((unit) => [unit, { macos: true, linux: true, win: true }]),
      ]
      const editRevs = await importCommits(
        fx,
        checks.map(([unit]) => ({
          from: setBase,
          message: `edit ${unit}`,
          files: [[`${ardia}/${unit}`, `${unit}, changed\n`]],
        })),
      )
      const out = (await Promise.all(splitChunks([setBase, ...editRevs].flatMap((rev) => ['macos', 'linux', 'win'].map((p) => [p, rev])), 4).map((chunk) => fx.batch(chunk)))).flat()
      const before = { macos: out[0], linux: out[1], win: out[2] }
      checks.forEach(([unit, expected], i) => {
        const offset = (i + 1) * 3
        assertKeys(before, { macos: out[offset], linux: out[offset + 1], win: out[offset + 2] }, expected, unit)
      })

      const orig = await fx.git('rev-parse', 'HEAD~1')
      await fx.git('reset', '--hard', '-q', orig)
      await fx.git('clean', '-fd', '-q')
      fx.write(`${ardia}/lost/lost_linux.cc`, 'lost\n')
      fx.write(`${ardia}/lost/BUILD.gn`, 'if (is_linux) {\n  sources = [ "lost_linux.cc" ]\n}\n\nif (is_mac && (use_ozone\n')
      const lostBefore = await fx.commit('a condition that never closes')
      assert.ok(!(await fx.pathspecs('macos')).includes(`:(exclude)${ardia}/lost/lost_linux.cc`))
      assertKeys(lostBefore, await fx.change(`${ardia}/lost/lost_linux.cc`, 'lost, changed\n'), { macos: true, linux: true, win: true })
    }),
  )

  test(
    'GN string interpolation',
    withFixture(async (fx) => {
      const orig = await fx.git('rev-parse', 'HEAD')
      const baseBuild = readFileSync(join(fx.root, ardia, 'BUILD.gn'), 'utf8')
      const broadCases = [
        ['a unit suffix', '"${prefix}.cc"'],
        ['a bare variable', '"$unit"'],
        ['a braced variable', '"${unit}"'],
        ['a source-root path', '"//chrome/browser/ardia/${prefix}_mac.mm"'],
      ]
      const targetedCases = [
        ['a suffix finished after the interpolation', '"${stem}c"', { macos: true, linux: true, win: true }],
        ['a hex escape', '"ac_desktop.c$0x63"', { macos: true, linux: true, win: true }],
        ['an interpolated directory and a unit name', '"$target_gen_dir/ac_generated.cc"', { macos: true, linux: true, win: true }],
        ['a header after the interpolation', '"${stem}.h"', { macos: false, linux: true, win: true }],
        ['a generated include', '"$target_gen_dir/ac_dispatch.inc"', { macos: false, linux: true, win: true }],
      ]
      const interpSpecs = []
      for (const [name, expr] of broadCases) {
        const blocks = `if (is_linux || is_win) {\n  ardia_sources += [ "ac_desktop.cc" ]\n}\n\nif (is_mac) {\n  ardia_sources += [ ${expr} ]\n}\n\n`
        const idx0 = interpSpecs.length
        interpSpecs.push({
          from: orig,
          message: `broad ${name}`,
          files: [
            [`${ardia}/ac_desktop.cc`, 'desktop\n'],
            [`${ardia}/BUILD.gn`, baseBuild.replace('source_set("ardia") {', `${blocks}source_set("ardia") {`)],
          ],
        })
        interpSpecs.push({ from: `:${idx0 + 1}`, message: `broad desktop ${name}`, files: [[`${ardia}/ac_desktop.cc`, 'desktop, changed\n']] })
        interpSpecs.push({ from: `:${idx0 + 2}`, message: `broad linux ${name}`, files: [[`${ardia}/ac_external_apps_linux.cc`, 'linux external apps, changed\n']] })
      }
      const outputBlocks =
        'if (is_linux || is_win) {\n  ardia_sources += [ "ac_desktop.cc" ]\n}\n\nif (is_mac) {\n  outputs = [ "$target_gen_dir/ac_dispatch.inc", "${root_gen_dir}/ac_header.h" ]\n}\n\n'
      const outIdx = interpSpecs.length
      interpSpecs.push({
        from: orig,
        message: 'generated outputs under is_mac',
        files: [
          [`${ardia}/ac_desktop.cc`, 'desktop\n'],
          [`${ardia}/BUILD.gn`, baseBuild.replace('source_set("ardia") {', `${outputBlocks}source_set("ardia") {`)],
        ],
      })
      interpSpecs.push({ from: `:${outIdx + 1}`, message: 'edit desktop after generated outputs', files: [[`${ardia}/ac_desktop.cc`, 'desktop, changed\n']] })
      for (const [name, expr] of targetedCases) {
        const blocks = `if (is_linux || is_win) {\n  ardia_sources += [ "ac_desktop.cc" ]\n}\n\nif (is_mac) {\n  ardia_sources += [ ${expr} ]\n}\n\n`
        const idx0 = interpSpecs.length
        interpSpecs.push({
          from: orig,
          message: `targeted ${name}`,
          files: [
            [`${ardia}/ac_desktop.cc`, 'desktop\n'],
            [`${ardia}/BUILD.gn`, baseBuild.replace('source_set("ardia") {', `${blocks}source_set("ardia") {`)],
          ],
        })
        interpSpecs.push({ from: `:${idx0 + 1}`, message: `targeted desktop ${name}`, files: [[`${ardia}/ac_desktop.cc`, 'desktop, changed\n']] })
      }
      const allRevs = await importCommits(fx, interpSpecs)
      const out = (await Promise.all(splitChunks(allRevs.flatMap((rev) => ['macos', 'linux', 'win'].map((p) => [p, rev])), 4).map((chunk) => fx.batch(chunk)))).flat()
      const at = (idx) => ({ macos: out[idx * 3], linux: out[idx * 3 + 1], win: out[idx * 3 + 2] })
      let cursor = 0
      for (const [name] of broadCases) {
        assertKeys(at(cursor), at(cursor + 1), { macos: true, linux: true, win: true }, `${name} desktop`)
        assertKeys(at(cursor), at(cursor + 2), { macos: true, linux: true, win: true }, `${name} linux`)
        cursor += 3
      }
      assertKeys(at(cursor), at(cursor + 1), { macos: false, linux: true, win: true }, 'generated outputs under is_mac')
      cursor += 2
      for (const [name, , expected] of targetedCases) {
        assertKeys(at(cursor), at(cursor + 1), expected, name)
        cursor += 2
      }
    }),
  )

  test('promisor history prefetch retries transient fetch failures with backoff and fails immediately on permanent errors', () => {
    const oids = ['a'.repeat(40), 'b'.repeat(40)]
    let calls = 0
    const waits = []
    fetchPromisorObjects(oids, {
      run: (cmd, args, opts) => {
        calls += 1
        assert.equal(cmd, 'git')
        assert.equal(opts.input, `${oids.join('\n')}\n`)
        if (calls < 3) throw Object.assign(new Error('Command failed'), { stderr: 'fatal: remote did not send all necessary objects\n' })
      },
      wait: (ms) => waits.push(ms),
    })
    assert.equal(calls, 3)
    assert.deepEqual(waits, [1000, 2000])

    let exhaustedCalls = 0
    const exhaustedWaits = []
    assert.throws(
      () =>
        fetchPromisorObjects(oids, {
          run: () => {
            exhaustedCalls += 1
            throw Object.assign(new Error('Command failed'), { stderr: 'fatal: remote did not send all necessary objects\n' })
          },
          wait: (ms) => exhaustedWaits.push(ms),
        }),
      /Command failed/,
    )
    assert.equal(exhaustedCalls, 3)
    assert.deepEqual(exhaustedWaits, [1000, 2000])

    let permanentCalls = 0
    const permanentWaits = []
    assert.throws(
      () =>
        fetchPromisorObjects(oids, {
          run: () => {
            permanentCalls += 1
            throw Object.assign(new Error('fatal: not a git repository'), { stderr: 'fatal: not a git repository\n' })
          },
          wait: (ms) => permanentWaits.push(ms),
        }),
      /not a git repository/,
    )
    assert.equal(permanentCalls, 1)
    assert.deepEqual(permanentWaits, [])
  })

  test('inRepo requires local ancestry and never lazily fetches an unreached commit in a shallow partial clone', () => {
    const dir = mkdtempSync(join(tmpdir(), 'engine-key-inrepo-'))
    try {
      const originDir = join(dir, 'origin')
      const shallowDir = join(dir, 'shallow')
      const fullDir = join(dir, 'full')
      mkdirSync(originDir)
      const gitAt = (cwd, ...args) => {
        const res = spawnSync('git', args, { cwd, env: gitEnv, encoding: 'utf8' })
        assert.equal(res.status, 0, `git ${args.join(' ')}: ${res.stderr}`)
        return res.stdout.trim()
      }
      gitAt(originDir, 'init', '-q', '-b', 'main')
      gitAt(originDir, 'config', 'uploadpack.allowFilter', 'true')
      gitAt(originDir, 'config', 'uploadpack.allowAnySHA1InWant', 'true')
      writeFileSync(join(originDir, 'a.txt'), 'one\n')
      gitAt(originDir, 'add', 'a.txt')
      gitAt(originDir, 'commit', '-q', '-m', 'first')
      const base = gitAt(originDir, 'rev-parse', 'HEAD')
      writeFileSync(join(originDir, 'a.txt'), 'two\n')
      gitAt(originDir, 'commit', '-qam', 'second')
      gitAt(dir, 'clone', '-q', '--depth=1', '--filter=blob:none', `file://${originDir}`, shallowDir)
      gitAt(dir, 'clone', '-q', '--filter=blob:none', `file://${originDir}`, fullDir)
      assert.equal(inRepo(base, shallowDir), false)
      assert.equal(
        spawnSync('git', ['cat-file', '-e', `${base}^{commit}`], {
          cwd: shallowDir,
          env: { ...gitEnv, GIT_NO_LAZY_FETCH: '1' },
        }).status !== 0,
        true,
      )
      assert.equal(inRepo(base, fullDir), true)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })
})
