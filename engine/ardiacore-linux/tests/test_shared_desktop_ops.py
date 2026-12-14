import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
REPO = ROOT.parents[1]
LINUX = ROOT / 'src/ardia/linux'
DESKTOP = REPO / 'engine/ardiacore-desktop/src/ardia/desktop'


def body(source, signature):
    start = source.index(signature)
    return source[start:source.index('\n  }\n', start)]


class SharedDesktopOpsWiringTests(unittest.TestCase):
    def setUp(self):
        self.host = (LINUX / 'ac_linux_app_host.cc').read_text()
        self.observer = (DESKTOP / 'ac_desktop_tab_observer.cc').read_text()

    def test_linux_app_host_dispatches_shared_window_and_engine_ops(self):
        window_op = body(self.host, 'void DispatchWindowOp(')
        self.assertIn('ardia::desktop::DispatchDesktopWindowOp(', window_op)
        self.assertLess(
            window_op.index('ardia::desktop::DispatchDesktopWindowOp('),
            window_op.index('reply.SendError("unsupported")'),
        )
        engine_op = body(self.host, 'void DispatchEngineOp(')
        self.assertIn('ardia::desktop::DispatchDesktopEngineOp(', engine_op)
        self.assertLess(
            engine_op.index('ardia::desktop::DispatchDesktopEngineOp('),
            engine_op.index('reply.SendError("unsupported")'),
        )
        engine_hooks = body(self.host, 'ardia::desktop::DesktopEngineOpHooks EngineOpHooks(')
        self.assertIn('g_ardia_pip_close_pauses_video = pauses;', engine_hooks)
        window_hooks = body(self.host, 'ardia::desktop::DesktopWindowOpHooks WindowOpHooks(')
        for expected in (
            'hooks.core = &core_;',
            '&LinuxAppHost::ExistingBrowserIn',
            '&LinuxAppHost::NewPage',
            '&LinuxAppHost::CloseNewPage',
            'AppTabObserver::Attach(',
            'extension_views_.contains(key)',
        ):
            self.assertIn(expected, window_hooks)

    def test_linux_app_host_manages_extension_install_prompt_lifecycle(self):
        start = body(self.host, 'bool StartLibrary(')
        self.assertIn('ardia::desktop::InstallDesktopExtensionInstallPrompt(', start)
        self.assertIn('host->Emit("bridge", std::move(event));', start)
        self.assertIn('ardia::desktop::UninstallDesktopExtensionInstallPrompt();', start)
        stop = body(self.host, 'void StopLibrary(')
        self.assertIn('ardia::desktop::UninstallDesktopExtensionInstallPrompt();', stop)
        fail = body(self.host, 'void FailStart(')
        self.assertIn('ardia::desktop::UninstallDesktopExtensionInstallPrompt();', fail)

    def test_desktop_tab_observer_tracks_autofill_focus_on_attach(self):
        attach_start = self.observer.index('DesktopTabObserver* DesktopTabObserver::Attach(')
        attach = self.observer[attach_start:self.observer.index('\n}\n', attach_start)]
        self.assertIn('TrackDesktopAutofillFocus(contents);', attach)


if __name__ == '__main__':
    unittest.main()
