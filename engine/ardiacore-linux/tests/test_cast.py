import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from support import ROOT, REPO, SOURCE, LINUX, DESKTOP_SOURCE, between as body


class CastTests(unittest.TestCase):
    def test_requests_parse_exactly_and_the_test_sink_needs_its_switch_and_an_own_data_dir(self):
        with tempfile.TemporaryDirectory(prefix='ardia-cast-') as directory:
            binary = Path(directory) / 'cast'
            subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g',
                            '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE),
                            str(ROOT / 'tests/cast_core_test.cc'), '-o', str(binary)], check=True, text=True, timeout=180)
            result = subprocess.run([str(binary)], text=True, timeout=60, capture_output=True,
                                    env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'})
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(result.stdout, 'ok\n')

    def test_the_six_calls_and_two_events_are_the_ones_the_mac_uses(self):
        core = (LINUX / 'ac_linux_cast_core.h').read_text()
        calls = re.findall(r'inline constexpr char k\w+Call\[\] = "(media\.\w+)";', core)
        self.assertEqual(len(calls), 6)
        bridge = (REPO / 'crates/ardia-engine/src/macos/bridge.mm').read_text()
        for call in calls:
            method = call.removeprefix('media.')
            self.assertIn(f'@"{method}" :', bridge, call)
        events = (REPO / 'crates/ardia-engine/src/bridge_event.rs').read_text()
        for event in ('media.castDialog', 'media.castRoutes'):
            self.assertIn(f'"{event}"', core)
            name = event.removeprefix('media.')
            self.assertIn(f'"{name}" =>', events, event)

    def test_the_port_keeps_the_macs_dialog_and_route_logic(self):
        linux = (LINUX / 'ac_linux_cast.cc').read_text()
        mac = (REPO / 'engine/ardiacore/src/ardia/core/ac_cast_dialog.mm').read_text()
        for line in ('ui_->StartCasting(sink_id, static_cast<media_router::MediaCastMode>(cast_mode));',
                     '->HideMediaRouterDialog();', 'media_router::MediaRouterDialogActivationLocation::TOOLBAR',
                     'watcher->media_router()->TerminateRoute(route_id);', 'fullscreen_blocker_.RunAndReset();',
                     'MaybeRegisterTestMediaRouteProvider('):
            self.assertIn(line, linux)
            self.assertIn(line.replace('ui_->StartCasting(sink_id, static_cast', 'ui_->StartCasting(sink_id, static_cast'), mac)
        for key in ('"id"', '"open"', '"header"', '"permissionRejected"', '"castingStarted"', '"sinks"', '"name"', '"status"',
                    '"state"', '"icon"', '"modes"', '"routeId"', '"issue"', '"sink"', '"description"', '"source"'):
            self.assertIn(key, linux)
        install = body(linux, 'void InstallLinuxCast(', 'bool ShowLinuxCastDialog(')
        self.assertIn('g_ardia_wants_cast_dialog = &WantsCastDialog;', install)
        self.assertIn('g_ardia_cast_dialog = &HandleCastDialog;', install)
        self.assertNotIn('#import', linux)

    def test_the_host_routes_the_calls_delivers_both_events_and_advertises_the_calls(self):
        host = (LINUX / 'ac_linux_host.cc').read_text()
        route = body(host, 'if (ardiacore::linux_cast::IsCastCall(name)) {', 'if (name == ardiacore::linux_capture::kChangeCaptureSourceCall ||')
        self.assertIn('ardiacore::linux_cast::ParseCastRequest(', route)
        self.assertIn('host_->BindingForKey(request->tab)', route)
        self.assertIn('ardiacore::ShowLinuxCastDialog(binding->contents())', route)
        self.assertIn('!watched->IsOffTheRecord() && !private_request', route)
        self.assertIn('for (const char* capability : ardiacore::linux_cast::kCastCapabilities) capabilities.Append(capability);', host)
        start = body(host, 'ardiacore::InstallLinuxCast(', 'g_ardia_auto_picture_in_picture_off = true;')
        self.assertIn('host->BindingForContents(contents)', start)
        self.assertIn('state.Set("tabId", binding->key());', start)
        self.assertEqual(start.count('host->Event("ArdiaMedia", "media",'), 2)
        self.assertIn('ardiacore::LinuxProfileNameForPath(profile->GetPath().value())', start)
        self.assertIn('if (host->private_window()) continue;', start)

    def test_the_test_provider_is_built_into_the_linux_layer_behind_its_switch(self):
        build = (LINUX / 'BUILD.gn').read_text()
        for name in ('ac_linux_cast.cc', 'ac_linux_cast_core.h', '//ardia/core/ac_test_media_route_provider.cc', '//components/media_router/browser'):
            self.assertIn(f'"{name}"', build)
        copies = (ROOT / 'copies.tsv').read_text().splitlines()
        for name in ('ac_test_media_route_provider.h', 'ac_test_media_route_provider.cc'):
            self.assertIn(f'engine/ardiacore/src/ardia/core/{name}\tardia/core/{name}', copies)
        paths = subprocess.run(['bash', str(ROOT / 'apply.sh'), '--paths'], check=True, capture_output=True, text=True).stdout.splitlines()
        for name in ('ac_test_media_route_provider.h', 'ac_test_media_route_provider.cc'):
            self.assertIn(f'ardia/core/{name}', paths)
        provider = (REPO / 'engine/ardiacore/src/ardia/core/ac_test_media_route_provider.cc').read_text()
        self.assertIn('TestFlag("mediaRouteProvider")', provider)
        switches = (SOURCE / 'ardia/core/ac_launch_switches_linux.cc').read_text()
        flag = body(switches, 'bool TestFlag(std::string_view key) {', '\n}\n')
        self.assertIn('linux_cast::kTestProviderFlag', flag)
        self.assertIn('linux_cast::kTestSinkSwitch', flag)
        self.assertIn('switches::kUserDataDir', flag)
        self.assertIn('switches::kProcessType', flag)


if __name__ == '__main__':
    unittest.main()
