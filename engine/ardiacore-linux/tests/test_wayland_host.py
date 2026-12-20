import pathlib
import re
import tempfile
import unittest

from support import compile_and_run, ROOT, REPO, LINUX

PATCH = REPO / 'engine/patches/chromium-linux-wayland-hosted-pages.patch'


def file_sections(patch_text):
    sections = {}
    current = None
    lines = patch_text.splitlines()
    index = 0
    while index < len(lines):
        line = lines[index]
        following = lines[index + 1] if index + 1 < len(lines) else ''
        if line.startswith('--- ') and following.startswith('+++ b/') and (
                index + 2 < len(lines) and lines[index + 2].startswith('@@')):
            current = following[len('+++ b/'):]
            sections.setdefault(current, [])
            index += 2
            continue
        if current is not None:
            sections[current].append(line)
        index += 1
    return sections


def added_lines(patch_text, path):
    sections = file_sections(patch_text)
    assert path in sections, f'{path} is not in the patch'
    return '\n'.join(line[1:] for line in sections[path] if line.startswith('+'))


def patched_function(patch_text, path, signature):
    sections = file_sections(patch_text)
    assert path in sections, f'{path} is not in the patch'
    patched = '\n'.join(line[1:] for line in sections[path] if line[:1] in (' ', '+'))
    body = patched[patched.index(signature):]
    return body[:body.index('\n}\n') + 2]


class WaylandHostTests(unittest.TestCase):
    def test_the_page_compositor_never_draws_the_empty_hidden_widget_during_a_switch(self):
        source = (LINUX / 'ac_linux_app_host.cc').read_text()
        hide = source[source.index('  void HidePage('):source.index('  bool PlacePage(')]
        show = source[source.index('  base::DictValue ShowTab('):source.index('  base::DictValue CloseTab(')]
        self.assertIn('IsRunningOnWayland() && hosted.app_owned_placement && !reparent_to_root', hide)
        self.assertLess(hide.index('compositor->SetVisible(false);'), hide.index('NoteShownTabLeft(browser, shown);'))
        self.assertIn('std::exchange(hosted.page_compositor_paused, false)', show)
        self.assertLess(show.index('contents->UpdateWebContentsVisibility(content::Visibility::VISIBLE);'),
                        show.index('compositor->SetVisible(true);'))
        self.assertLess(show.index('compositor->SetVisible(true);'), show.index('compositor->ScheduleFullRedraw();'))

    def test_claimed_keys_page_notices_and_placements(self):
        output = compile_and_run(self, 'wayland-keys', [ROOT / 'tests/wayland_keys_test.cc'])
        self.assertEqual(output, 'ok\n')

    def test_the_engine_answers_every_call_the_app_makes_on_wayland(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        for verb in ('keyboard.claim', 'wayland.watchPages', 'wayland.dragTab', 'wayland.cancelTabDrag',
                     'page.place', 'page.attached', 'keyboard.native'):
            self.assertIn(f'verb == "{verb}"', host, verb)

    def test_internal_tab_drags_use_the_shared_device_and_keep_selection_separate(self):
        patch = PATCH.with_name('chromium-linux-wayland-tab-drag.patch').read_text()
        host = 'ui/ozone/platform/wayland/host/'
        device = added_lines(patch, host + 'wayland_data_device.cc')
        self.assertIn('data_device_manager()->GetDevice()', added_lines(patch, host + 'wayland_hosted_window.cc'))
        self.assertIn('wl_data_device_start_drag(data_device_.get()', device)
        self.assertNotIn('get_data_device(', patch)
        self.assertNotIn('set_selection', device)
        self.assertIn('source->Offer({TabDrag::kMime})', device)
        self.assertIn('std::ranges::contains(self->new_offer_->mime_types(), TabDrag::kMime)', device)
        self.assertIn('drag->offer->Receive(TabDrag::kMime)', device)
        self.assertIn('drag->offer->FinishOffer()', device)

    def test_only_unhandled_drags_can_become_desktop_drops(self):
        patch = PATCH.with_name('chromium-linux-wayland-tab-drag.patch').read_text()
        device = added_lines(patch, 'ui/ozone/platform/wayland/host/wayland_data_device.cc')
        self.assertIn('OnDataSourceDropPerformed', device)
        self.assertIn('drop_performed = true;', device)
        self.assertIn('drag->received_drop = true;', device)
        self.assertRegex(device, r'if \(completed && received_drop\) \{\s*std::move\(done\).Run\(surface,')
        self.assertRegex(device, r'if \(!completed && !drop_performed && !offer\) \{\s*std::move\(done\).Run\(0, 0, 0\)')

    def test_a_page_is_shown_inactive_only_after_it_is_attached_and_sized(self):
        source = (LINUX / 'ac_linux_wayland_host.cc').read_text()
        body = source[source.index('bool ShowWaylandPageInParent('):]
        body = body[:body.index('\n}\n')]
        attach = body.index('ArdiaWaylandHostedAttach(')
        bounds = body.index('SetBoundsInPixels(')
        show = body.index('ShowInactiveIfHidden(browser)')
        self.assertLess(attach, bounds)
        self.assertLess(bounds, show)
        helper = source[source.index('bool ShowInactiveIfHidden('):]
        helper = helper[:helper.index('\n}\n')]
        self.assertIn('window->ShowInactive();', helper)
        self.assertIn('return window->IsVisible();', helper)

    def test_the_shared_display_is_advertised_only_with_threaded_polling(self):
        platform = added_lines(PATCH.read_text(), 'ui/ozone/platform/wayland/ozone_platform_wayland.cc')
        calls = re.findall(r'SetArdiaWaylandConnection\((.*?)\);', platform, re.S)
        self.assertEqual(len(calls), 1, calls)
        registered = ' '.join(calls[0].split())
        self.assertEqual(registered, 'shares_display ? connection_.get() : nullptr')
        self.assertRegex(platform, r'if \(shares_display\) \{\s*use_threaded_polling = true;')

    def test_a_shared_display_is_read_before_chromium_has_a_window(self):
        platform = added_lines(PATCH.read_text(), 'ui/ozone/platform/wayland/ozone_platform_wayland.cc')
        shared = platform.index('SetArdiaWaylandConnection(')
        started = platform.index('connection_->event_source()->StartProcessingEvents();')
        self.assertLess(shared, started)
        self.assertRegex(
            platform[shared:],
            r'if \(shares_display\) \{\s*connection_->event_source\(\)->StartProcessingEvents\(\);\s*\}',
        )

    def test_the_polling_thread_never_waits_on_a_ui_thread_that_is_stopping_it(self):
        watcher = added_lines(PATCH.read_text(), 'ui/events/platform/wayland/wayland_event_watcher.cc')
        self.assertIn('base::WaitableEvent& ui_thread_stopping() { return ui_thread_stopping_; }', watcher)
        wait = watcher[watcher.index('base::MakeRefCounted<base::RefCountedData<base::WaitableEvent>>()'):]
        wait = wait[:wait.index('base::WaitableEvent::WaitMany(waits);')]
        self.assertIn('&UiThreadStopping(thread_.get())', wait)
        self.assertIn('weak_this_, dispatched));', wait)
        self.assertNotIn('event.Wait();', watcher)
        stop = watcher[watcher.index('base::WaitableEvent& ui_thread_stopping = UiThreadStopping(thread_.get());'):]
        signal = stop.index('ui_thread_stopping.Signal();')
        posted = stop.index('watcher->StopProcessingEventsInternal();')
        waited = stop.index('stopped.Wait();')
        reset = stop.index('ui_thread_stopping.Reset();')
        self.assertLess(signal, posted)
        self.assertLess(posted, waited)
        self.assertLess(waited, reset)

    def test_the_ui_thread_stops_a_running_polling_thread_without_reading_its_watching_flag(self):
        stop = patched_function(PATCH.read_text(), 'ui/events/platform/wayland/wayland_event_watcher.cc',
                                'void WaylandEventWatcher::StopProcessingEvents() {')
        threaded = stop[stop.index('  if (!thread_) {'):]
        before_polling_check = threaded[:threaded.index('if (polling_task_runner->BelongsToCurrentThread()) {')]
        self.assertNotIn('watching_', before_polling_check)
        ui_side = threaded[threaded.index('if (!thread_->IsRunning()) {'):threaded.index('[](WaylandEventWatcher* watcher,')]
        self.assertNotIn('watching_', ui_side)
        self.assertIn('ui_thread_stopping.Signal();', ui_side)
        polling_side = threaded[threaded.index('[](WaylandEventWatcher* watcher,'):]
        self.assertLess(polling_side.index('if (watcher->watching_) {'), polling_side.index('stopped->Signal();'))
        self.assertLess(polling_side.index('stopped->Signal();'), polling_side.index('stopped.Wait();'))

    def test_a_popup_with_no_hosted_parent_fails_instead_of_crashing(self):
        popup = added_lines(PATCH.read_text(), 'ui/ozone/platform/wayland/host/xdg_popup.cc')
        self.assertIn('return false;', popup)
        self.assertIn('host_xdg_surface()', popup)


    def test_the_shared_libwayland_links_one_exported_copy_of_its_sources(self):
        gn = added_lines(PATCH.read_text(), 'third_party/wayland/BUILD.gn')
        shared = gn[gn.index('shared_library("wayland_client_shared")'):]
        shared = shared[:shared.index('\n    }\n')]
        deps = shared[shared.index('deps = ['):]
        deps = deps[:deps.index(']')]
        for linked in (':wayland_client_protocol"', ':wayland_util"', ':wayland_private"', ':wayland_protocol_c"'):
            self.assertNotIn(linked, deps, linked)
        for source in ('src/src/wayland-util.c', 'src/src/connection.c', 'src/src/wayland-client.c'):
            self.assertIn(source, shared, source)
        self.assertIn(':wayland_client_protocol_shared_header', deps)

    def test_the_hosted_window_header_includes_only_headers_that_exist(self):
        header = added_lines(PATCH.read_text(), 'ui/ozone/platform/wayland/host/wayland_hosted_window.h')
        self.assertNotIn('ui/gfx/native_widget_types.h', header)
        self.assertIn('ui/gfx/native_ui_types.h', header)


    def test_drags_over_a_page_cut_at_its_left_or_top_land_where_the_page_draws(self):
        text = PATCH.read_text()
        cc = 'ui/ozone/platform/wayland/host/wayland_hosted_window.cc'
        header = added_lines(text, 'ui/ozone/platform/wayland/host/wayland_hosted_window.h')
        self.assertIn('void OnDragEnter(const gfx::PointF& point, int operations) override;', header)
        self.assertIn('int OnDragMotion(const gfx::PointF& point, int operations) override;', header)
        enter = patched_function(text, cc, 'void WaylandHostedWindow::OnDragEnter(')
        self.assertIn('WaylandWindow::OnDragEnter(PointInPage(point), operations);', enter)
        motion = patched_function(text, cc, 'int WaylandHostedWindow::OnDragMotion(')
        self.assertIn('return WaylandWindow::OnDragMotion(PointInPage(point), operations);', motion)
        shift = patched_function(text, cc, 'gfx::PointF WaylandHostedWindow::PointInPage(')
        self.assertIn('gfx::Vector2dF(applied_clip_dip_.x(), applied_clip_dip_.y())', shift)
        self.assertIn('applied_state().ui_scale', shift)
        pointer = patched_function(text, cc, 'uint32_t WaylandHostedWindow::DispatchEvent(')
        self.assertIn('located->set_location_f(PointInPage(located->location_f()));', pointer)
        committed = patched_function(text, cc, 'void WaylandHostedWindow::ClipRootSurface(')
        self.assertIn('applied_clip_dip_ = clip;', committed)

    def test_placed_pages_and_extension_views_are_sized_in_logical_units_before_the_surface_knows_its_scale(self):
        source = (LINUX / 'ac_linux_wayland_host.cc').read_text()
        for signature in ('bool PlaceWaylandPage(', 'bool PlaceWaylandNative('):
            body = source[source.index(signature):]
            body = body[:body.index('\n}\n')]
            self.assertIn('ui::ArdiaWaylandHostedSetGeometry(widget, frame.size(), clip_in_frame);', body, signature)
            self.assertNotIn('SetBoundsInPixels(', body, signature)
            self.assertNotIn('scale', body, signature)
        geometry = patched_function(PATCH.read_text(), 'ui/ozone/platform/wayland/host/wayland_hosted_window.cc',
                                    'void ArdiaWaylandHostedSetGeometry(')
        self.assertIn('hosted->SetBoundsInDIP(', geometry)
        self.assertIn('1.f / hosted->applied_state().ui_scale', geometry)
        self.assertNotIn('window_scale', geometry)

    def test_a_hosted_page_never_attaches_a_buffer_that_lost_its_acquire_fence(self):
        path = 'ui/ozone/platform/wayland/host/wayland_surface.cc'
        text = PATCH.read_text()
        lines = file_sections(text)[path]
        surface = '\n'.join(line[1:] for line in lines if line[:1] in (' ', '+'))
        start = 'case WaylandBufferHandle::SyncMethod::kSyncobj:'
        self.assertIn(start, surface)
        branch = surface.split(start, 1)[1].split('break;', 1)[0].lstrip().removeprefix('{')
        cc = 'ui/ozone/platform/wayland/host/wayland_hosted_window.cc'
        record = patched_function(text, cc, 'void WaylandHostedWindow::RecordSyncResult(')
        fallback = patched_function(text, cc, 'void WaylandHostedWindow::FallBackIfStillFailing(')
        harness = r'''
#include <cassert>
#include <cstdio>
#include <functional>
#include <optional>
#include <vector>
namespace gfx {
struct GpuFenceHandle {
  bool present = false;
  bool is_null() const { return !present; }
};
}
int fallbacks = 0;
void (*g_ardia_wayland_sync_failed)() = [] { ++fallbacks; };
std::function<void()> posted;
constexpr int FROM_HERE = 0;
namespace base {
struct SequencedTaskRunner {
  static SequencedTaskRunner* GetCurrentDefault() {
    static SequencedTaskRunner runner;
    return &runner;
  }
  void PostTask(int, std::function<void()> task) {
    assert(!posted);
    posted = task;
  }
};
template<class T> auto BindOnce(void (T::*method)(), T* target) {
  return [=] { (target->*method)(); };
}
}
struct Surface;
struct WaylandHostedWindow {
  Surface* root;
  bool hosted;
  Surface* root_surface() { return root; }
  WaylandHostedWindow* AsWaylandHostedWindow() { return hosted ? this : nullptr; }
  WaylandHostedWindow* AsHostedWeakPtr() { return this; }
  static constexpr unsigned kSyncFailureLimit = 3;
  unsigned sync_failures_ = 0;
  void RecordSyncResult(bool);
  void FallBackIfStillFailing();
};
''' + record + '\n' + fallback + r'''
struct Surface {
  WaylandHostedWindow* root_window_ = nullptr;
  bool surface_sync_ = false;
  struct {
    gfx::GpuFenceHandle acquire_fence;
    std::vector<int> damage_px;
    int buffer_id = 0;
  } pending_state_;
  int attached = 0;
  void AttachBuffer(std::nullptr_t) { pending_state_.buffer_id = 0; }
  std::optional<bool> Apply(int id, bool fence, std::optional<bool> result) {
    pending_state_.buffer_id = id;
    pending_state_.damage_px.push_back(id);
    if (fence) pending_state_.acquire_fence.present = true;
    auto SetExplicitSync = [&] { return result; };
''' + branch + r'''
    attached = pending_state_.buffer_id;
    pending_state_ = {};
    return true;
  }
};
int main() {
  Surface page;
  WaylandHostedWindow window{&page, true};
  page.root_window_ = &window;
  assert(!page.Apply(1, true, false).has_value());
  assert(page.attached == 0);
  assert(page.pending_state_.buffer_id == 0);
  assert(page.pending_state_.acquire_fence.is_null());
  assert(page.pending_state_.damage_px.empty());
  assert(page.Apply(2, false, false).value());
  assert(page.Apply(3, true, true).value());
  page.surface_sync_ = true;
  assert(!page.Apply(4, true, std::nullopt).has_value());
  assert(page.pending_state_.acquire_fence.is_null());
  assert(!page.Apply(5, false, false).has_value());
  assert(page.attached == 3);
  assert(page.Apply(6, true, true).value());
  assert(page.attached == 6);
  assert(!posted);
  for (int id = 7; id <= 9; ++id) assert(!page.Apply(id, true, false));
  assert(posted && fallbacks == 0);
  assert(page.Apply(10, true, true).value());
  posted();
  posted = {};
  assert(fallbacks == 0);
  for (int id = 11; id <= 15; ++id) assert(!page.Apply(id, true, false));
  assert(posted && fallbacks == 0 && page.attached == 10);
  posted();
  assert(fallbacks == 1);
  Surface child;
  child.root_window_ = &window;
  assert(child.Apply(16, true, false).value());
  window.hosted = false;
  assert(page.Apply(17, true, false).value());
  std::puts("ok");
}
'''
        with tempfile.TemporaryDirectory() as tmp:
            source = pathlib.Path(tmp) / 'wayland_fence_test.cc'
            source.write_text(harness)
            self.assertEqual(compile_and_run(self, 'wayland-fence', [source]), 'ok\n')

    def test_a_buffer_that_misses_a_held_resize_keeps_the_crop_it_was_drawn_for(self):
        text = PATCH.read_text()
        clip = patched_function(text, 'ui/ozone/platform/wayland/host/wayland_hosted_window.cc', 'void WaylandHostedWindow::ClipRootSurface(')
        self.assertIn('const bool matches_held = held && buffer_size_px == expected_commit_size_px_;', clip)
        self.assertIn('if (held && !matches_held) {\n      clip = applied_clip_dip_;', clip)
        self.assertIn('const gfx::Rect visible = gfx::IntersectRects(clip, gfx::Rect(size_dip));', clip)
        self.assertNotIn('IntersectRects(clip_dip_', clip)

    def test_chrome_links_one_wayland_util_through_the_shared_library(self):
        gn = added_lines(PATCH.read_text(), 'third_party/wayland/BUILD.gn')
        group = gn[gn.index('group("wayland_util")'):]
        group = group[:group.index('\n  }\n')]
        self.assertIn('current_toolchain == default_toolchain', group)
        self.assertIn('":wayland_client_shared"', group)
        self.assertIn('":wayland_util_static"', group)
        self.assertIn(':wayland_util_static', gn[gn.index('deps = [ "//third_party/expat" ]'):])

    def test_page_popups_anchor_on_the_placed_frame_not_its_visible_part(self):
        source = (LINUX / 'ac_linux_wayland_host.cc').read_text()
        place = source[source.index('bool PlaceWaylandPage('):]
        place = place[:place.index('\n}\n')]
        self.assertIn('host->toplevel, frame.x(), frame.y())', place)
        self.assertIn('ui::ArdiaWaylandHostedHostSurface(widget) != host->surface', place)
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        apply = host[host.index('bool ApplyPlacement('):]
        apply = apply[:apply.index('\n  }\n')]
        self.assertIn('PopupAnchorOffset(placement)', apply)
        show = host[host.index('base::DictValue ShowTab('):]
        show = show[:show.index('\n  }\n')]
        self.assertLess(show.index('PlacePage('), show.index('ApplyPlacement(browser, hosted, parent)'))

    def test_a_deleted_line_that_looks_like_a_file_header_keeps_later_additions(self):
        patch = (
            '--- a/x.cc\n+++ b/x.cc\n@@ -1,3 +1,3 @@\n context\n--- count;\n+++ total;\n+after\n'
            '--- a/y.cc\n+++ b/y.cc\n@@ -1 +1 @@\n+why\n')
        self.assertEqual(added_lines(patch, 'x.cc'), '++ total;\nafter')
        self.assertEqual(added_lines(patch, 'y.cc'), 'why')

    def test_the_hosted_frame_view_answers_every_frame_question_chromium_asks(self):
        header = (LINUX / 'ac_linux_hosted_frame_view.h').read_text()
        for method in ('RestoredMirroredFrameBorderInsets() const override',
                       'GetInputInsets() const override',
                       'GetRestoredClipRegion() const override'):
            self.assertIn(method, header, method)

    def test_a_wayland_page_is_shown_only_once_the_app_attached_it(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        show = host[host.index('base::DictValue ShowTab('):]
        show = show[:show.index('\n  }\n')]
        self.assertIn('!AppAttachedPage(browser, parent)', show)
        self.assertIn('waiting for the app to attach', show)
        self.assertLess(show.index('AppAttachedPage'), show.index('PlacePage('))


    def test_a_page_focused_before_its_first_show_gets_the_keyboard_once_shown(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        keyboard = host[host.index('bool SetNativeKeyboard('):]
        keyboard = keyboard[:keyboard.index('\n  }\n')]
        self.assertIn('wanted_keyboard_pages_.Want(window_handle, target ? page : 0)', keyboard)
        self.assertLess(keyboard.index('HostedBrowserWithSurface(page)'),
                        keyboard.index('wanted_keyboard_pages_.Want('))
        self.assertLess(keyboard.index('wanted_keyboard_pages_.Want('),
                        keyboard.index('SetWaylandPageKeyboard(target, true)'))
        show = host[host.index('base::DictValue ShowTab('):]
        show = show[:show.index('\n  }\n')]
        self.assertIn('wanted_keyboard_pages_.Wants(', show)
        self.assertLess(show.index('ApplyPlacement(browser, hosted, parent)'),
                        show.index('wanted_keyboard_pages_.Wants('))
        self.assertLess(show.index('hosted.parent = parent'),
                        show.index('wanted_keyboard_pages_.Wants('))
        self.assertIn('wanted_keyboard_pages_.ForgetPage(page)', host)
        self.assertIn('wanted_keyboard_pages_.ForgetWindow(window_handle)', host)

    def test_focus_moving_to_a_pending_page_releases_the_shown_page_at_once(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        keyboard = host[host.index('bool SetNativeKeyboard('):]
        keyboard = keyboard[:keyboard.index('\n  }\n')]
        pending = keyboard[keyboard.index('KeyboardRequest::kReleaseOtherPagesUntilShown'):]
        pending = pending[:pending.index('return true;')]
        self.assertIn('ReleasePageKeyboards(window_handle, target)', pending)
        self.assertIn('ReleasePageKeyboards(window_handle, nullptr)', keyboard)
        self.assertIn('state.shown = !hosted.shown.empty()', keyboard)
        self.assertIn('state.attached_here = WaylandPageAttachedTo(target, window_handle)', keyboard)
        self.assertIn('PlanKeyboardRequest(state)', keyboard)
        release = host[host.index('void ReleasePageKeyboards('):]
        release = release[:release.index('\n  }\n')]
        self.assertIn('browser != keep && hosted.parent == window_handle', release)
        self.assertIn('++hosted.focus_generation', release)
        self.assertIn('SetWaylandPageKeyboard(browser, false)', release)

    def test_a_hosted_page_holds_the_full_screen_chromium_asks_for_until_it_leaves(self):
        text = PATCH.read_text()
        header = added_lines(text, 'ui/ozone/platform/wayland/host/wayland_hosted_window.h')
        self.assertIn('void SetFullscreen(bool fullscreen, int64_t target_display_id) override;', header)
        body = patched_function(text, 'ui/ozone/platform/wayland/host/wayland_hosted_window.cc',
                                'void WaylandHostedWindow::SetFullscreen(')
        self.assertNotIn('xdg_toplevel', body)
        harness = '\n'.join([
            '#include <cassert>',
            '#include <cstdint>',
            '#include <cstdio>',
            '#include <utility>',
            '#include <vector>',
            'enum class PlatformWindowState { kNormal, kFullScreen };',
            'struct PlatformWindowDelegate {',
            '  struct State {',
            '    PlatformWindowState window_state = PlatformWindowState::kNormal;',
            '    int width = 800;',
            '    int height = 600;',
            '    bool operator==(const State& other) const {',
            '      return window_state == other.window_state && width == other.width && height == other.height;',
            '    }',
            '  };',
            '  const State* applied = nullptr;',
            '  std::vector<std::pair<PlatformWindowState, PlatformWindowState>> transitions;',
            '  void OnStateUpdate(const State& old_state, const State& latest_state) {',
            '    assert(*applied == latest_state);',
            '    if (old_state.window_state != latest_state.window_state) {',
            '      transitions.emplace_back(old_state.window_state, latest_state.window_state);',
            '    }',
            '  }',
            '};',
            'class WaylandHostedWindow {',
            ' public:',
            '  WaylandHostedWindow() { delegate_.applied = &applied_state_; }',
            '  void SetFullscreen(bool fullscreen, int64_t target_display_id);',
            '  void SetBoundsInPixels(int width, int height) {',
            '    PlatformWindowDelegate::State state = GetLatestRequestedState();',
            '    state.width = width;',
            '    state.height = height;',
            '    RequestStateFromClient(state);',
            '  }',
            '  const PlatformWindowDelegate::State& applied_state() const { return applied_state_; }',
            '  PlatformWindowDelegate::State GetLatestRequestedState() const {',
            '    return in_flight_requests_.empty() ? applied_state_ : in_flight_requests_.back();',
            '  }',
            '  void RequestStateFromClient(PlatformWindowDelegate::State state) {',
            '    in_flight_requests_.push_back(state);',
            '    PlatformWindowDelegate::State old_state = applied_state_;',
            '    applied_state_ = in_flight_requests_.back();',
            '    delegate_.OnStateUpdate(old_state, applied_state_);',
            '  }',
            '  PlatformWindowDelegate* delegate() { return &delegate_; }',
            ' private:',
            '  PlatformWindowDelegate::State applied_state_;',
            '  std::vector<PlatformWindowDelegate::State> in_flight_requests_;',
            '  PlatformWindowDelegate delegate_;',
            '};',
            '#pragma GCC diagnostic push',
            '#pragma GCC diagnostic ignored "-Wunused-parameter"',
            body,
            '#pragma GCC diagnostic pop',
            'int main() {',
            '  WaylandHostedWindow window;',
            '  assert(window.applied_state().window_state == PlatformWindowState::kNormal);',
            '  window.SetBoundsInPixels(900, 600);',
            '  window.SetFullscreen(true, 0);',
            '  assert(window.applied_state().window_state == PlatformWindowState::kFullScreen);',
            '  assert(window.GetLatestRequestedState().window_state == PlatformWindowState::kFullScreen);',
            '  assert(window.applied_state().width == 900);',
            '  assert(window.delegate()->transitions.size() == 1);',
            '  assert(window.delegate()->transitions[0].first == PlatformWindowState::kNormal);',
            '  assert(window.delegate()->transitions[0].second == PlatformWindowState::kFullScreen);',
            '  window.SetBoundsInPixels(1000, 600);',
            '  assert(window.applied_state().window_state == PlatformWindowState::kFullScreen);',
            '  assert(window.applied_state().width == 1000);',
            '  assert(window.delegate()->transitions.size() == 1);',
            '  window.SetFullscreen(true, 0);',
            '  assert(window.applied_state().window_state == PlatformWindowState::kFullScreen);',
            '  assert(window.delegate()->transitions.size() == 1);',
            '  window.SetFullscreen(false, 0);',
            '  assert(window.applied_state().window_state == PlatformWindowState::kNormal);',
            '  assert(window.GetLatestRequestedState().window_state == PlatformWindowState::kNormal);',
            '  assert(window.delegate()->transitions.size() == 2);',
            '  assert(window.delegate()->transitions[1].first == PlatformWindowState::kFullScreen);',
            '  assert(window.delegate()->transitions[1].second == PlatformWindowState::kNormal);',
            '  window.SetBoundsInPixels(800, 600);',
            '  assert(window.applied_state().window_state == PlatformWindowState::kNormal);',
            '  assert(window.applied_state().width == 800);',
            '  assert(window.delegate()->transitions.size() == 2);',
            '  window.SetFullscreen(false, 0);',
            '  assert(window.applied_state().window_state == PlatformWindowState::kNormal);',
            '  assert(window.delegate()->transitions.size() == 2);',
            '  std::puts("ok");',
            '  return 0;',
            '}',
            '',
        ])
        with tempfile.TemporaryDirectory() as tmp:
            source = pathlib.Path(tmp) / 'wayland_fullscreen_test.cc'
            source.write_text(harness)
            output = compile_and_run(self, 'wayland-fullscreen', [source])
            self.assertEqual(output, 'ok\n')

    def test_hosted_subsurface_keyboard_and_text_input_focus_route_through_host(self):
        text = PATCH.read_text()
        hosted_cc = added_lines(text, 'ui/ozone/platform/wayland/host/wayland_hosted_window.cc')
        self.assertIn('g_keyboard_entered_surface = entered_surface;', hosted_cc)
        self.assertIn('g_text_input_entered_surface = entered_surface;', hosted_cc)
        self.assertIn('g_keyboard_entered_surface == entered_surface', hosted_cc)
        self.assertIn('g_text_input_entered_surface == entered_surface', hosted_cc)
        self.assertIn('void WaylandHostedWindow::OnHostedKeyboardFocus(', hosted_cc)
        self.assertIn('void WaylandHostedWindow::OnHostedTextInputFocus(', hosted_cc)
        self.assertEqual(hosted_cc.count('(!host && !entered_surface) ||'), 2)

        keyboard = added_lines(text, 'ui/ozone/platform/wayland/host/wayland_keyboard.cc')
        self.assertEqual(keyboard.count('WaylandHostedWindow::OnHostedKeyboardFocus('), 3)
        self.assertIn('.hosted_surface = is_hosted,', keyboard)

        text_input = added_lines(text, 'ui/ozone/platform/wayland/host/zwp_text_input_v3.cc')
        self.assertEqual(text_input.count('WaylandHostedWindow::OnHostedTextInputFocus('), 2)


if __name__ == '__main__':
    unittest.main()
