#!/usr/bin/env python3
import pathlib
import re
import shutil
import subprocess
import unittest

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
WIN = HERE / 'src/ardia/win'
DESKTOP = REPO / 'engine/ardiacore-desktop/src/ardia/desktop'
LINUX_HOST = REPO / 'engine/ardiacore-linux/src/ardia/linux/ac_linux_app_host.cc'
RULE = REPO / 'tools/lint-rules/rules/desktop-host-reimplements-shared-op.yml'
LAYER = REPO / 'engine/chromium/src/chrome/browser/ardia'
SERIES = REPO / 'engine/patches/series'

LINUX_ONLY_ENGINE_OPS = {
    'askBeforeTerminating': 'Windows has no quit confirmation gate yet (#6646); it is a prompt op',
    'answerTerminate': 'answers the askBeforeTerminating prompt, so it lands with that gate (#6646)',
}
LINUX_ONLY_ENGINE_HOOKS = {
    'set_pip_close_pauses_video': 'Windows does not build pip/ac_pip_window.cc, which owns the switch (#8567)',
}
LINUX_ONLY_TAB_HOOKS = {
    'focus': 'Windows answers tab.call focus in Host::CallTab, where GiveKeyboard owns the HWND focus dance',
    'native_view': 'the Windows host places page HWNDs itself; a handed-out handle made the app embed it too (#6646)',
    'notify_zoom_without_change': 'Linux re-sends zoomChanged when a zoom step lands on the same level',
}
BANNED_IN_HOSTS = ('ui::ScopedClipboardWriter', 'ui::Clipboard::GetForCurrentThread',
                   'TemplateURLServiceFactory::GetForProfile')


def strip_comments(text):
    return re.sub(r'//[^\n]*|/\*.*?\*/', '', text, flags=re.S)


def body(text, signature):
    match = re.search(signature, text)
    if not match:
        raise AssertionError(f'cannot find {signature}')
    start = text.index('{', match.end() - 1)
    depth = 0
    for at in range(start, len(text)):
        if text[at] == '{':
            depth += 1
        elif text[at] == '}':
            depth -= 1
            if depth == 0:
                return text[start + 1:at]
    raise AssertionError(f'unbalanced body for {signature}')


def compared(text, var):
    return set(re.findall(rf'\b{var}\s*==\s*"([A-Za-z0-9_]+)"', text))


def assigned_hooks(text):
    return set(re.findall(r'\bhooks\.([a-z0-9_]+)\s*=', text))


class DesktopHostParityTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.linux = strip_comments(LINUX_HOST.read_text())
        cls.win_host = strip_comments((WIN / 'host.cc').read_text())
        cls.win_tabs = strip_comments((WIN / 'tab_calls.cc').read_text())
        cls.win_profile_ops = strip_comments((WIN / 'profile_ops.cc').read_text())
        tab_calls = strip_comments((DESKTOP / 'ac_desktop_tab_calls.cc').read_text())
        cls.shared = {
            'window': compared(body(strip_comments((DESKTOP / 'ac_desktop_window_ops.cc').read_text()),
                                    r'std::optional<base::Value> DispatchDesktopWindowOp\('), 'op'),
            'engine': compared(body(strip_comments((DESKTOP / 'ac_desktop_engine_ops.cc').read_text()),
                                    r'std::optional<base::Value> DispatchDesktopEngineOp\('), 'op'),
            'tab': compared(body(tab_calls, r'bool DispatchDesktopTabOp\('), 'op'),
        }
        cls.host_core = strip_comments((DESKTOP / 'ac_desktop_host_core.cc').read_text())

    def linux_dispatch(self, kind):
        return body(self.linux, rf'void Dispatch{kind}Op\(')

    def win_dispatch(self, kind):
        return body(self.win_host, rf'void Host::Dispatch{kind}Op\(')

    def test_both_hosts_fall_through_to_every_shared_dispatcher(self):
        for host, window, engine, refusal in (
            ('linux', self.linux_dispatch('Window'), self.linux_dispatch('Engine'), 'reply.SendError("unsupported")'),
            ('windows', self.win_dispatch('Window'), self.win_dispatch('Engine'), 'Error("unsupported")'),
        ):
            with self.subTest(host=host):
                self.assertLess(window.index('ardia::desktop::DispatchDesktopWindowOp('), window.index(refusal))
                self.assertLess(engine.index('ardia::desktop::DispatchDesktopEngineOp('), engine.index(refusal))
        self.assertIn('ardia::desktop::DispatchDesktopTabOp(', self.linux_dispatch('Tab'))
        self.assertIn('CallTabOp(', self.win_dispatch('Tab'))
        self.assertIn('ardia::desktop::DispatchDesktopTabOp(', body(self.win_tabs, r'bool CallTabOp\('))
        self.assertIn('ardia::desktop::DispatchDesktopProfileOp(', body(self.linux, r'void DispatchProfileOp\('))
        self.assertIn('ardia::desktop::DispatchDesktopProfileOp(', body(self.win_profile_ops, r'void RunProfileOp\('))

    def test_no_host_reimplements_an_op_the_shared_handler_owns(self):
        shared = set().union(*self.shared.values())
        for host, source, prefix in (('linux', self.linux, ''), ('windows', self.win_host, 'Host::')):
            for kind in ('Window', 'Engine', 'Tab'):
                with self.subTest(host=host, kind=kind):
                    local = compared(body(source, rf'void {prefix}Dispatch{kind}Op\('), 'op')
                    self.assertEqual(sorted(local & shared), [])
        for name, source in (('ac_linux_app_host.cc', self.linux), ('host.cc', self.win_host),
                             ('tab_calls.cc', self.win_tabs)):
            for banned in BANNED_IN_HOSTS:
                with self.subTest(file=name, banned=banned):
                    self.assertNotIn(banned, source)

    def test_hosts_keep_the_same_local_ops_apart_from_documented_gaps(self):
        self.assertEqual(compared(self.linux_dispatch('Window'), 'op'), compared(self.win_dispatch('Window'), 'op'))
        linux_engine = compared(self.linux_dispatch('Engine'), 'op')
        win_engine = compared(self.win_dispatch('Engine'), 'op')
        self.assertEqual(sorted(win_engine - linux_engine), [])
        self.assertEqual(sorted(linux_engine - win_engine), sorted(LINUX_ONLY_ENGINE_OPS))
        for op, reason in LINUX_ONLY_ENGINE_OPS.items():
            self.assertNotIn(op, self.shared['engine'], f'{op} moved into the shared handler; drop its gap entry')
            self.assertGreaterEqual(len(reason), 20)

    def test_windows_wires_every_hook_linux_wires(self):
        self.assertIn('DispatchDesktopEngineOp(op, args, EngineOpHooks())', self.linux_dispatch('Engine'))
        linux_engine = assigned_hooks(body(self.linux, r'DesktopEngineOpHooks EngineOpHooks\(\)'))
        self.assertIn('ardia::desktop::DesktopEngineOpHooks())', self.win_dispatch('Engine'))
        self.assertEqual(sorted(linux_engine), sorted(LINUX_ONLY_ENGINE_HOOKS))
        linux_window = assigned_hooks(body(self.linux, r'DesktopWindowOpHooks WindowOpHooks\(\)'))
        win_window = assigned_hooks(body(self.win_host, r'DesktopWindowOpHooks Host::WindowOpHooks\(\)'))
        self.assertEqual(sorted(linux_window - win_window), [])
        linux_tabs = assigned_hooks(body(self.linux, r'DesktopTabCallHooks TabCallHooks\(\)'))
        win_tabs = assigned_hooks(body(self.win_tabs, r'DesktopTabCallHooks BuildTabCallHooks\('))
        self.assertEqual(sorted(linux_tabs - win_tabs), sorted(LINUX_ONLY_TAB_HOOKS))
        self.assertNotIn('discard', linux_tabs | win_tabs)

    def test_both_hosts_own_the_extension_install_prompt_for_their_lifetime(self):
        for host, start, stop in (
            ('linux', body(self.linux, r'bool StartLibrary\('), self.linux),
            ('windows', body(self.win_host, r'void Host::Start\(\)'), body(self.win_host, r'void Host::Stop\(\)')),
        ):
            with self.subTest(host=host):
                self.assertIn('ardia::desktop::InstallDesktopExtensionInstallPrompt(', start)
                self.assertIn('Emit("bridge", std::move(event));', start)
                self.assertIn('ardia::desktop::UninstallDesktopExtensionInstallPrompt();', stop)

    def test_windows_install_prompts_name_profiles_the_way_the_host_does(self):
        profiles = strip_comments((WIN / 'profiles.cc').read_text())
        naming = re.search(r'DesktopNameOfProfile\(\s*profile,\s*base::BindRepeating\(&(\w+)\)',
                           body(profiles, r'std::string NameOfProfile\('))
        self.assertIsNotNone(naming, 'NameOfProfile must decode Windows profile directories')
        self.assertIn(f'base::BindRepeating(&{naming.group(1)})',
                      body(profiles, r'ProfileDisplayNameFn ProfileDisplayNames\(\)'))
        start = body(self.win_host, r'void Host::Start\(\)')
        opened = start.index('InstallDesktopExtensionInstallPrompt(') + len('InstallDesktopExtensionInstallPrompt')
        depth = 0
        for at in range(opened, len(start)):
            depth += {'(': 1, ')': -1}.get(start[at], 0)
            if depth == 0:
                break
        self.assertRegex(start[opened:at + 1], r',\s*ProfileDisplayNames\(\)\)$')

    def test_containers_are_advertised_once_and_reach_windows_tab_creation(self):
        self.assertIn('result.Set("tabContainers", true);', body(self.host_core, r'DesktopHostCore::BuildHostInfo\('))
        for host, info in (('linux', self.linux), ('windows', body(self.win_host, r'base::DictValue Host::Info\(\)'))):
            with self.subTest(host=host):
                self.assertNotIn('"tabContainers"', info)
        self.assertIn('BuildHostInfo(', body(self.win_host, r'base::DictValue Host::Info\(\)'))
        create = body(self.win_host, r'void Host::CreateTab\(')
        self.assertIn('Text(args, "container")', create)
        self.assertIn('InPartition(existing, container)', create)
        in_profile = body(self.win_host, r'void Host::CreateTabInProfile\(')
        self.assertIn('core_.OpenNewTab(\n      browser, key, url, container,', in_profile)

    def test_the_host_says_crashes_stay_in_their_profile_only_with_the_patch_that_keeps_them_there(self):
        info = body(self.win_host, r'base::DictValue Host::Info\(\)')
        self.assertEqual(info.count('return'), 1)
        self.assertRegex(info, r'result\.Set\("crashesStayInProfile", true\);\s*return result;')
        self.assertIn('chromium-win-data-dir-picks-profile.patch', (HERE / 'accepted-patches.txt').read_text().split())
        self.assertNotIn('crashesStayInProfile', self.host_core)

    def test_every_global_the_shared_layer_touches_is_built_on_windows(self):
        windows_patches = set((HERE / 'accepted-patches.txt').read_text().split())
        windows_layer = set((HERE / 'accepted-layer-sources.txt').read_text().split())
        patches = []
        for step in (line.split() for line in SERIES.read_text().splitlines() if line.startswith('chromium ')):
            if step[1] in windows_patches and (len(step) < 3 or 'win' in step[2].split(',')):
                added = '\n'.join(line[1:] for line in (REPO / 'engine/patches' / step[1]).read_text().splitlines()
                                  if line.startswith('+') and not line.startswith('+++'))
                patches.append((step[1], added))
        layer = [(str(path.relative_to(LAYER)), path.read_text()) for path in LAYER.rglob('*.cc')
                 if str(path.relative_to(LAYER)) in windows_layer]
        hosts = [(str(path.relative_to(WIN)), path.read_text()) for path in WIN.rglob('*.cc')]
        used = set()
        for path in DESKTOP.rglob('*.cc'):
            used |= set(re.findall(r'\b(g_ardia_\w+)\b', strip_comments(path.read_text())))
        self.assertTrue(used)
        for name in sorted(used):
            definition = re.compile(rf'^(?!extern\b)[A-Za-z_][^;\n]*\b{name}\b[^;\n]*(=|;|\()', re.M)
            with self.subTest(name=name):
                built = [where for where, text in patches + layer + hosts if definition.search(text)]
                self.assertTrue(built, f'{name} is used by the shared desktop layer but defined in nothing Windows builds')

    def test_the_lint_rule_names_exactly_the_shared_ops(self):
        rule = RULE.read_text()
        listed = re.search(r'NAME:\s*\n\s*regex: \^"\(([^)]*)\)"\$', rule)
        self.assertIsNotNone(listed, 'the rule must constrain NAME to the shared op list')
        self.assertEqual(sorted(listed.group(1).split('|')), sorted(set().union(*self.shared.values())))
        for banned in BANNED_IN_HOSTS:
            self.assertIn(banned, rule)

    @unittest.skipUnless(shutil.which('ast-grep'), 'ast-grep is not installed')
    def test_the_lint_rule_finds_nothing_in_either_host(self):
        scan = subprocess.run(
            ['ast-grep', 'scan', '--filter', 'desktop-host-reimplements-shared-op',
             'engine/ardiacore-linux/src', 'scripts/windows/engine/src'],
            cwd=REPO, capture_output=True, text=True, timeout=120)
        self.assertEqual(scan.returncode, 0, scan.stdout + scan.stderr)


if __name__ == '__main__':
    unittest.main()
