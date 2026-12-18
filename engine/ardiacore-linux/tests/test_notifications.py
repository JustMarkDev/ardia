import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from support import ROOT, REPO, SOURCE, LINUX, DESKTOP_SOURCE, DESKTOP


class NotificationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory(prefix='ardia-notifications-')
        cls.binary = Path(cls.directory.name) / 'notifications-core'
        subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g',
                        '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE),
                        str(ROOT / 'tests/notifications_core_test.cc'), '-o', str(cls.binary)],
                       check=True, text=True, timeout=180)

    @classmethod
    def tearDownClass(cls):
        cls.directory.cleanup()

    def run_case(self, scenario):
        result = subprocess.run([str(self.binary), scenario], text=True, timeout=60, capture_output=True,
                                env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(result.stdout, 'ok\n')

    def test_ids_references_and_text_are_bounded_and_clipped_on_character_boundaries(self):
        self.run_case('text')

    def test_a_click_always_answers_and_a_close_answers_only_for_a_dismissible_one_the_user_closed(self):
        self.run_case('responses')

    def test_the_oldest_notification_gives_way_at_the_limit(self):
        self.run_case('limit')

    def test_the_reply_and_event_shapes_are_the_macs(self):
        notifications = (
            (REPO / 'crates/ardia-app/src/notifications/mod.rs').read_text()
            + '\n'
            + (REPO / 'crates/ardia-webkit/src/notification.rs').read_text()
        )
        for field in ('pub id: String,', 'pub title: String,', 'pub body: String,', 'pub subtitle: Option<String>,', 'pub silent: bool,', 'pub dismissible: bool,', 'pub action: String,'):
            self.assertIn(field, notifications)
        freedesktop = (REPO / 'crates/ardia-app/src/notifications_freedesktop.rs').read_text()
        self.assertIn('action: "click".into(),', freedesktop)
        self.assertIn('action: "close".into(),', freedesktop)
        glue = (LINUX / 'ac_linux_notifications.cc').read_text()
        report = glue[glue.index('void Report('):glue.index('class Handler')]
        for key in ('"id"', '"action"', '"tabId"', '"windowId"', '"data"'):
            self.assertIn(f'.Set({key},', report)
        post = glue[glue.index('void PostNotification('):glue.index('void RemoveNotifications(')]
        for key in ('"id"', '"title"', '"body"', '"subtitle"', '"silent"', '"dismissible"', '"tabId"', '"windowId"', '"data"'):
            self.assertIn(key, post)
        self.assertIn('std::move(done).Run(true, base::Value(std::move(id)));', post)
        self.assertIn('kResponseEvent[] = "onNotificationResponse"', (DESKTOP / 'ac_desktop_notifications_core.h').read_text())

    def test_notifications_go_through_chromiums_system_bridge_and_come_back_through_ardias_handler(self):
        glue = (LINUX / 'ac_linux_notifications.cc').read_text()
        self.assertIn('constexpr NotificationHandler::Type kArdiaType = NotificationHandler::Type::EXTENSION_REQUEST;', glue)
        self.assertNotIn('Type::TRANSIENT', glue)
        service = glue[glue.index('NotificationDisplayServiceImpl* Service('):glue.index('std::optional<std::string> Text(')]
        self.assertIn('profile->GetOriginalProfile()', service)
        self.assertLess(service.index('!service->GetNotificationHandler(kArdiaType)'),
                        service.index('service->AddNotificationHandler(kArdiaType, std::make_unique<Handler>());'))
        handler = glue[glue.index('class Handler'):glue.index('NotificationDisplayServiceImpl* Service(')]
        self.assertEqual(handler.count('std::move(completed_closure).Run();'), 2)
        self.assertIn('Posted().Closed(*id, by_user)', handler)
        self.assertIn('Posted().Clicked(*id)', handler)
        self.assertIn('service->Close(kArdiaType, notification_id);', handler)
        post = glue[glue.index('void PostNotification('):glue.index('void RemoveNotifications(')]
        self.assertIn('service->Display(kArdiaType, notification, nullptr);', post)
        self.assertLess(post.index('if (BackgroundInstance())'), post.index('Service(profile)'))
        self.assertLess(post.index('notifications::ValidId(post.id)'), post.index('if (BackgroundInstance())'))
        remove = glue[glue.index('void RemoveNotifications('):glue.index('void InitLinuxNotifications(')]
        self.assertIn('BackgroundInstance() ? nullptr : Service(profile)', remove)
        self.assertNotIn('getenv', glue)
        build = (LINUX / 'BUILD.gn').read_text()
        for name in ('ac_linux_notifications.cc', 'ac_linux_notifications.h', '//ardia/desktop', '//chrome/browser/notifications',
                     '//ui/message_center/public/cpp'):
            self.assertIn(f'"{name}"', build)
        for name in ('ac_desktop_notifications_core.cc', 'ac_desktop_notifications_core.h'):
            self.assertIn(f'"{name}"', (DESKTOP / 'BUILD.gn').read_text())

    def test_the_host_routes_the_calls_and_sends_the_response_to_the_window_that_posted(self):
        host = (LINUX / 'ac_linux_host.cc').read_text()
        self.assertIn('if (ardiacore::LinuxNotificationsInvokes(method)) {\n    return ardiacore::LinuxNotificationsInvoke(method, values, profile(), id_, std::move(done));', host)
        self.assertIn('for (const char* capability : ardia::desktop_notifications::kNotificationCapabilities) capabilities.Append(capability);', host)
        self.assertIn('ardiacore::InitLinuxNotifications(base::BindRepeating(&ReportNotificationResponse));', host)
        report = host[host.index('void ReportNotificationResponse('):host.index('void BroadcastProfileLoaded(')]
        self.assertLess(report.index('posted->second->ShellLive()'), report.index('host->TakesOpenUrls()'))
        self.assertLess(report.index('if (!chosen) return;'), report.index('if (clicked) chosen->FocusWindow();'))
        self.assertIn('chosen->Event("ArdiaApp", ardia::desktop_notifications::kResponseEvent, std::move(response));', report)
        core = (DESKTOP / 'ac_desktop_notifications_core.h').read_text()
        for name in ('notificationPermission', 'requestNotificationPermission', 'postNotification', 'removeNotifications'):
            self.assertIn(f'"ArdiaApp.{name}"', core)


if __name__ == '__main__':
    unittest.main()
