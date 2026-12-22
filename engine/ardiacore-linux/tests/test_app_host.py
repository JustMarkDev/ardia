import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tempfile
import unittest
from support import ROOT, REPO, SOURCE, LINUX, DESKTOP_SOURCE, method


PLUGIN_SOURCE = r'''
#include "ardia/linux/public/ardia_engine_api.h"

static const char* g_failure = "";
static int g_stopped = 0;

extern "C" {

uint32_t ARDIA_CALL ArdiaAppAbiVersion(void) {
  return ARDIA_APP_ABI_VERSION;
}

int32_t ARDIA_CALL ArdiaAppStart(const ArdiaEngineApi* engine) {
  if (!engine || engine->version < 2 || engine->size < sizeof(ArdiaEngineApi)) {
    g_failure = "v2 required";
    return 1;
  }
  g_failure = "";
  return ARDIA_APP_START_OK;
}

void ARDIA_CALL ArdiaAppStop(void) {
  g_stopped = 1;
}

const char* ARDIA_CALL ArdiaAppStartFailureText(void) {
  return g_failure;
}

}
'''


APP_POINTER_TYPES = r'(?:ArdiaEngine(?:Reply|EventSink|Task|FdReady|Ask)|ArdiaApp\w+Function)'
APP_ENTRY_POINTS = {'abi_version_fn', 'start_fn', 'stop_fn_', 'failure_text_fn_', 'event_sink_'}
NON_CODE = re.compile(
    r'(\b\d[\w.\']*)|//[^\n]*|/\*.*?\*/|R"(\w*)\(.*?\)\2"|"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])+\'', re.S)
APP_POINTER_NAMES = (
    r'(?:const\s+)?' + APP_POINTER_TYPES + r'[\s*&]+(\w+)\s*(?=[=;,)({])',
    r'\b(\w+)\s*=(?:\s*\()*\s*(?:reinterpret_cast|static_cast)\s*<\s*(?:const\s+)?' + APP_POINTER_TYPES,
    r'\b(\w+)\s*=(?:\s*\()*\s*\(\s*(?:const\s+)?' + APP_POINTER_TYPES + r'\s*\)',
)
WRAPPER_DECLARATION = re.compile(
    r'\s*(?:const\s+)?(?:' + APP_POINTER_TYPES + r'|std::unique_ptr<AppReply>|AppReply)\s+')
CONSTRUCTOR_COLON = re.compile(r'\)\s*(?:noexcept\s*)?(?<!:):(?!:)')
CONSTRUCTOR_BODY = re.compile(r'\s*\{')
INITIALIZER_NAME = re.compile(r'\s*\w+\s*')
COMMA = re.compile(r'\s*,')
PLAIN_ARGUMENT = re.compile(r'\(\s*(?:\w+|std::exchange\(\s*[\w.]+\s*,\s*nullptr\s*\))\s*\)')


def opening_of(code, close):
    depth = 0
    for index in range(close, -1, -1):
        depth += (code[index] == code[close]) - (code[index] == {')': '(', '}': '{'}[code[close]])
        if depth == 0:
            return index
    return -1


def initializer_end(code, index):
    name = INITIALIZER_NAME.match(code, index)
    if not name or code[name.end():name.end() + 1] not in ('(', '{'):
        return -1
    depth = 0
    for end in range(name.end(), len(code)):
        depth += (code[end] in '({') - (code[end] in ')}')
        if code[end] == ';':
            return -1
        if depth == 0:
            return end + 1
    return -1


def follows_constructor_head(statement):
    for head in CONSTRUCTOR_COLON.finditer(statement):
        index = head.end()
        while index >= 0 and statement[index:].strip():
            end = initializer_end(statement, index)
            comma = COMMA.match(statement, end) if end >= 0 else None
            index = comma.end() if comma else -1
        if index >= 0:
            return True
    return False


def precedes_constructor_body(code, index):
    while not CONSTRUCTOR_BODY.match(code, index):
        comma = COMMA.match(code, index)
        index = initializer_end(code, comma.end()) if comma else -1
        if index < 0:
            return False
    return True


def statement_before(code, position):
    index = position - 1
    while index >= 0 and code[index] not in ';{':
        opening = opening_of(code, index) if code[index] in ')}' else index
        braced = (re.search(r'\w\s*$', code[max(opening - 80, 0):max(opening, 0)]) and ';' not in code[opening:index]
                  and re.match(r'\s*,', code[index + 1:position]))
        if opening < 0 or (code[index] == '}' and not braced):
            break
        index = opening - 1
    return code[index + 1:position]


def direct_app_calls(source):
    code = NON_CODE.sub(lambda match: match.group(1) or re.sub(r'[^\n]', ' ', match.group(0)), source)
    names = APP_ENTRY_POINTS | {name for pattern in APP_POINTER_NAMES for name in re.findall(pattern, code)}
    call = re.compile(r'\b(?:' + '|'.join(sorted(names)) + r')(?:\s*\))*\s*(?=\()')
    lines = set()
    for match in call.finditer(code):
        bare = ')' not in match.group()
        condition = -1 if bare else opening_of(code, match.start() + match.group().rindex(')'))
        if condition >= 0 and re.search(r'\b(?:if|while|for|switch|catch)\s*$', code[max(condition - 20, 0):condition]):
            continue
        statement = statement_before(code, match.start())
        declaration = re.match(r'(\((?:[^;]*)\))\s*;', code[match.end():])
        argument = PLAIN_ARGUMENT.match(code, match.end())
        wrapped = bool(bare and WRAPPER_DECLARATION.fullmatch(statement) and declaration
                       and not call.search(declaration.group(1)))
        initialized = bool(bare and argument and follows_constructor_head(statement)
                           and precedes_constructor_body(code, argument.end()))
        if not (wrapped or initialized):
            lines.add(code.count('\n', 0, match.start()) + 1)
    return sorted(lines)


class LinuxAppHostTests(unittest.TestCase):
    def test_devtools_uses_shared_tab_observation_and_close(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        self.assertIn('using AppTabObserver = ardia::desktop::DesktopTabObserver;', host)
        self.assertIn('AppTabObserver::Attach(tab,', host)
        self.assertIn('delegate.send = base::BindRepeating(&LinuxAppHost::Emit,', host)
        self.assertIn('ardia::desktop::DispatchDesktopTabOp(', host)
        self.assertNotIn('"closeDevTools"', host)


    def test_copied_engine_api_header_matches_canonical_crate_header(self):
        canonical = (REPO / 'crates/ardia-engine/include/ardia_engine_api.h').read_bytes()
        copied = (LINUX / 'public/ardia_engine_api.h').read_bytes()
        self.assertEqual(copied, canonical)

    def test_core_state_machines_abi_layout_and_dlopen_lifecycle(self):
        compiler = os.environ.get('CXX', 'c++')
        shared_flag = '-dynamiclib' if platform.system() == 'Darwin' else '-shared'
        plugin_name = 'libardia_app_test.dylib' if platform.system() == 'Darwin' else 'libardia_app_test.so'
        link_dl = [] if platform.system() == 'Darwin' else ['-ldl', '-lpthread']
        with tempfile.TemporaryDirectory(prefix='ardia-linux-app-host-') as directory:
            root = Path(directory)
            plugin_cc = root / 'plugin.cc'
            plugin_cc.write_text(PLUGIN_SOURCE)
            plugin_lib = root / plugin_name
            subprocess.run(
                [compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-fPIC', shared_flag,
                 '-I', str(SOURCE), str(plugin_cc), '-o', str(plugin_lib)],
                check=True, text=True, timeout=120,
            )
            binary = root / 'app-host-core'
            subprocess.run(
                [compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g',
                 '-fsanitize=address,undefined', '-fno-omit-frame-pointer',
                 '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE),
                 str(ROOT / 'tests/app_host_core_test.cc'),
                 str(LINUX / 'ac_linux_app_core.cc'),
                 *link_dl, '-o', str(binary)],
                check=True, text=True, timeout=180,
            )
            result = subprocess.run(
                [str(binary), str(plugin_lib)],
                text=True, timeout=60, capture_output=True,
                env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(result.stdout, 'ok\n')

    def test_glib_fd_watcher_readiness_unwatch_and_stop_all(self):
        pkg_config = shutil.which('pkg-config')
        if not pkg_config:
            if platform.system() == 'Linux':
                self.fail('pkg-config is required on Linux')
            self.skipTest('pkg-config is unavailable')
        glib = subprocess.run(
            [pkg_config, '--cflags', '--libs', 'glib-2.0'],
            capture_output=True, text=True, timeout=30,
        )
        if glib.returncode != 0:
            if platform.system() == 'Linux':
                self.fail(f'glib-2.0 is required on Linux: {glib.stderr}')
            self.skipTest('glib-2.0 is unavailable')
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-linux-fd-watch-') as directory:
            binary = Path(directory) / 'fd-watch-test'
            subprocess.run(
                [compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g',
                 '-DUSE_GLIB', '-fsanitize=address,undefined', '-fno-omit-frame-pointer',
                 '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE),
                 str(ROOT / 'tests/fd_watch_test.cc'),
                 str(LINUX / 'ac_linux_fd_watch.cc'),
                 str(LINUX / 'ac_linux_app_core.cc'),
                 *glib.stdout.split(), '-o', str(binary)],
                check=True, text=True, timeout=180,
            )
            result = subprocess.run(
                [str(binary)],
                text=True, timeout=60, capture_output=True,
                env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(result.stdout, 'ok\n')

    def test_a_tab_an_extension_opens_stays_in_the_window_it_was_opened_in(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        adopt = host[host.index('content::WebContents* offered = FindOffered(adopt);'):]
        adopt = adopt[:adopt.index('core_.EraseOffer(*adopt_id);')]
        stays = adopt.index('!StaysWhereOpened(offered, parent) &&')
        self.assertLess(stays, adopt.index('!PlaceTabInParent(offered, parent, key)'))
        rule = host[host.index('bool StaysWhereOpened(content::WebContents* contents, uint64_t parent) {'):]
        rule = rule[:rule.index('\n  }\n')]
        for condition in (
            'found == hosted_.end()',
            'found->second.parent != parent',
            'found->second.profile !=',
            '!model->GetOpenerOfTabAt(index)',
            '!contents->GetFirstWebContentsInLiveOriginalOpenerChain()',
        ):
            self.assertIn(condition, rule)

    def test_moving_a_tab_to_another_window_leaves_the_tabs_that_share_its_browser(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        place = host[host.index('bool PlaceTabInParent(content::WebContents* contents,'):]
        place = place[:place.index('\n  }\n')]
        whole = place.index('if (owns_browser && from->GetTabStripModel()->count() == 1) {')
        moved = place.index('if (!MoveTab(contents, from, target)) {')
        self.assertLess(whole, moved)
        self.assertIn('left->second.owner_key.clear();', place[moved:])

    def test_showing_a_tab_that_shares_a_browser_leaves_the_tab_shown_before_it_hidden(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        show = host[host.index('base::DictValue ShowTab(const base::DictValue& args, uint64_t parent) {'):]
        show = show[:show.index('base::DictValue CloseTab(')]
        left = show.index('if (!hosted.shown.empty() && hosted.shown != key) {')
        self.assertIn('previous && previous != contents && BrowserOf(previous) == browser', show[left:left + 300])
        self.assertIn('NoteShownTabLeft(browser, previous);', show[left:left + 300])
        self.assertLess(show.index('model->ActivateTabAt(index);'), left)
        self.assertLess(left, show.index('hosted.shown = key;'))
        self.assertLess(show.index('hosted.shown = key;'), show.index('NoteTabShownByHost(contents, true);'))

    def test_a_bound_tab_already_in_the_window_it_is_placed_in_does_not_move(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        place = host[host.index('bool PlaceTabInParent(content::WebContents* contents,'):]
        place = place[:place.index('\n  }\n')]
        stays = place.index('current->second.parent == parent &&\n'
                            '        (current->second.owner_key == key || (bound && bound->key() == key))) {\n'
                            '      return true;')
        self.assertLess(stays, place.index('Browser* target = NewPage(parent, profile);'))
        self.assertIn('current->second.profile == profile &&', place[stays - 120:stays])

    def test_every_call_into_the_app_library_skips_cfi(self):
        helper = (LINUX / 'ac_linux_app_call.h').read_text()
        self.assertIn('clang::no_sanitize("cfi-icall")', helper)
        self.assertIn('gnu::noinline', helper)
        self.assertIn('CallIntoApp(Function function', helper)
        for name in ('ac_linux_app_host.cc', 'ac_linux_app_core.cc', 'ac_linux_fd_watch.cc'):
            calls = direct_app_calls((LINUX / name).read_text())
            self.assertEqual(calls, [], f'{name} calls app pointers directly at lines {calls}; '
                             'call them through CallIntoApp so cfi-icall does not trap on a pointer from dlsym')

    def test_the_cfi_guard_flags_every_direct_call_it_does_not_explicitly_allow(self):
        source = """
void Api(ArdiaEngineReply reply, ArdiaEngineFdReady ready, const ArdiaEngineTask& done, ArdiaEngineTask incoming);
event_sink_(context, "t", "{}");
source->ready(nullptr, 1, 2);
this->event_sink_(nullptr, "t", "{}");
quiet ? Skip() : event_sink_(nullptr, "t", "{}");
Note(context, event_sink_(context, "t", "{}"));
switch (code) { case (Code()): stop_fn_(); }
static_assert(ok && abi_version_fn());
bool flag = (ok && abi_version_fn());
    : version(ok && abi_version_fn()) {}
auto Run(bool ok) -> struct Result { if (ok && abi_version_fn()) return {}; }
void Fire() const & { done(nullptr); }
Holder(ArdiaEngineReply callback) : callback_(callback(nullptr, "{}")) {}
for (ArdiaEngineTask step = Next(); step; step(nullptr)) {}
for (int i = 0; abi_version_fn() > i; ++i) {}
ArdiaEngineTask task(incoming); task(nullptr);
ArdiaEngineTask listed{incoming}; listed(nullptr);
low<true> abi_version_fn();
AppReply wrapped(stop_fn_());
ArdiaEngineTask nested(abi_version_fn());
    : ready(ready(nullptr, 1, 2)),
stop_fn_
();
void F(ArdiaEngineTask task) {
  task(context),
  Finish(); }
void G(ArdiaEngineTask task) {
  task(context)
; }
auto stop = reinterpret_cast<ArdiaAppStopFunction>(dlsym(h, "x")); stop();
Check(1'000, (task(0), 2'000));
Entry(int fd) : fd_(fd) { switch (fd) { case (Code()): task(context), Finish(); } }
(task)(nullptr);
((task))(nullptr);
(*task)(nullptr);
auto stop = (reinterpret_cast<ArdiaAppStopFunction>(p)); stop();
std::move(task)(nullptr);
void H(ArdiaEngineTask task) { if (ok) { Run(); } else { Skip(); } task(context), Finish(); }
if (task) (task)(nullptr);
while (ok) ((task))(nullptr);
Entry(ArdiaEngineTask task) : task_(task), fd_{Fd{RawFd{task(0)}}} {}
Entry(ArdiaEngineTask task) : fd_(Fd(Raw(Wrap(task(0))))), task_(task) {}
"""
        self.assertEqual(direct_app_calls(source), list(range(3, 24)) + [26, 29, 31, 32] + list(range(33, 44)))

    def test_the_cfi_guard_allows_call_into_app_wrapper_declarations_and_plain_member_initializers(self):
        source = """
void Api(ArdiaEngineReply reply, ArdiaEngineFdReady ready, ArdiaEngineTask incoming);
CallIntoApp(event_sink_, context, "t", "{}");
CallIntoApp(source->ready, nullptr, 1, 2);
const uint32_t app_abi = abi_version_fn ? CallIntoApp(abi_version_fn) : 1u;
AppReply reply(reply_cb, context, inline_flag);
std::unique_ptr<AppReply> reply(static_cast<AppReply*>(context));
ArdiaEngineTask task(incoming);
const ArdiaEngineFdReady watcher(ready);
ArdiaEngineTask task_ = nullptr;
Entry(ArdiaEngineTask task) : fd_{0}, task_(task) {}
Entry(ArdiaEngineTask task) : fd_{Fd{0}}, task_(task) {}
Entry(ArdiaEngineTask task) : fd_{Fd{RawFd{0}}}, task_(task) {}
Entry(ArdiaEngineTask task) : fd_(Fd{RawFd{0}}), task_(task) {}
Entry(ArdiaEngineTask task) : fd_{Fd(0)}, task_(task) {}
Entry(ArdiaEngineTask task) : fd_(Fd{Raw(Wrap{0})}), size_{Size(Fd{1})},
      task_(task) {}
Entry(ArdiaEngineTask task) : task_(task), fd_{Fd{RawFd{0}}} {}
Entry(ArdiaEngineTask task) : size_(Size(Wrap(Raw(1)))), task_(task), fd_(Fd(Raw(Wrap(0)))) {}
void Guarded(ArdiaEngineTask task) { if (task) (void)CallIntoApp(task, nullptr); }
Entry(ArdiaEngineTask task, int) : fd_{0},
      task_(task),
      size_{1}, flag_(true) {}
Entry(ArdiaEngineFdReady ready, Entry&& other) noexcept
    : fd_(0),
      ready(ready),
      stop_fn_(nullptr),
      callback_(std::exchange(other.callback_, nullptr)),
      context_{nullptr} {}
Log("stop_fn_(now)", 'x', 1'000);
"""
        self.assertEqual(direct_app_calls(source), [])

    def test_the_tab_scoped_popup_blocker_is_only_reached_through_a_live_lookup(self):
        desktop = (REPO / 'engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_observer.cc').read_text()
        self.assertIn('popups_ != blocked_content::PopupBlockerTabHelper::FromWebContents(', desktop)
        self.assertIn('if (auto* popups = LivePopups()) {', desktop)
        self.assertNotIn('popups_->', desktop)

    def test_the_app_library_stops_once_and_keeps_no_browser_it_stopped_watching(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()

        def body(signature):
            start = host.index(signature)
            return host[start:host.index('\n  }\n', start)]

        self.assertIn('if (std::exchange(library_stopped_, true)) {', body('  void StopLibrary() {'))
        self.assertEqual(host.count('browser_observation_.Reset();'), 1)
        def in_order(text, calls, where):
            places = [text.find(call) for call in calls]
            self.assertNotIn(-1, places, f'{where} is missing one of {calls}')
            self.assertEqual(places, sorted(places), f'{where} must run {calls} in this order')

        for stop in ('  void StopLibrary() {', '  void FailStart('):
            in_order(body(stop), ('DetachAllWindows();', 'StopWatchingBrowsers();', 'weak_factory_.InvalidateWeakPtrs();'), stop)
        watching = body('  void StopWatchingBrowsers() {')
        for cleared in ('hosted_.clear();', 'core_.ClearBrowsers();', 'browser_observation_.Reset();'):
            in_order(watching, ('TabStripModelObserver::StopObservingAll(this);', cleared), 'StopWatchingBrowsers()')
        host_core = (REPO / 'engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_host_core.cc').read_text()
        self.assertIn('void DesktopHostCore::ClearBrowsers() {\n  foreign_.clear();\n  popup_browsers_.clear();\n}', host_core)
        create = body('  void FinishCreateTab(')
        guard = create.index('if (library_stopped_ || quit_committed_) {')
        guard_open = create.index('{', guard)
        guard_close = create.index('}', guard_open)
        self.assertNotIn('{', create[guard_open + 1:guard_close])
        send_error = create.index('reply.SendError(', guard_open)
        early_return = create.index('return;', send_error)
        first_work = min(create.index(later) for later in ('if (!profile) {', 'FindTab(key)', 'NewPage('))
        self.assertLess(guard_open, send_error)
        self.assertLess(send_error, early_return)
        self.assertLess(early_return, guard_close)
        self.assertLess(guard_close, first_work)

    def test_container_profile_ops_reach_the_container_engine_services(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        dispatch = host[host.index('void DispatchProfileOp('):host.index('void DispatchWindowOp(')]
        self.assertIn('DispatchDesktopProfileOp(', dispatch)
        profile_ops = (REPO / 'engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_profile_ops.cc').read_text()
        shared = profile_ops[profile_ops.index('void DispatchDesktopProfileOp('):]
        flat = re.sub(r'\s+', ' ', shared)
        self.assertIn('op == "clearBrowsingData" || op == "container_clear" || op == "container_delete"', flat)
        self.assertIn(
            'op == "clearBrowsingData" ? "ac_browsing_data_clear" '
            ': op == "container_clear" ? "ac_container_clear" : "ac_container_delete"',
            flat,
        )
        self.assertIn('RunEngineServiceCall', profile_ops)

    def test_a_shown_page_is_shown_to_chromium_without_taking_focus_whoever_placed_it(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        show = host[host.index('base::DictValue ShowTab('):host.index('base::DictValue CloseTab(')]
        self.assertIn('window && !window->IsVisible()) {\n      window->ShowInactive();', show)
        self.assertNotIn('->Show()', show)
        placement = show.index('if (has_frame && (!hosted.app_owned_placement || IsRunningOnWayland())) {')
        placement_end = show.index('hosted.parent = parent;', placement)
        self.assertLess(placement_end, show.index('ShowInactive()'))
        self.assertLess(show.index('ShowInactive()'), show.index('NoteTabShownByHost(contents, true);'))
        self.assertLess(show.index('NoteTabShownByHost(contents, true);'), show.index('contents->UpdateWebContentsVisibility(content::Visibility::VISIBLE);'))

    def test_a_hosted_page_chromium_shows_or_activates_asks_the_app_instead_of_mapping_itself(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        self.assertIn('extern bool (*g_ardia_linux_present_companion)(BrowserWindowInterface*,', host)
        start = method(host, '  bool StartLibrary(')
        self.assertIn('return TheHost().PresentsHostedPage(browser, activate);', start)
        self.assertLess(start.index('g_ardia_linux_present_companion ='), start.index('dlopen('))
        for stop in ('  void StopLibrary() {', '  void FailStart('):
            self.assertIn('g_ardia_linux_present_companion = nullptr;', method(host, stop), stop)

        present = method(host, '  bool PresentsHostedPage(')
        self.assertIn('if (!activate || !window) {\n      return false;\n    }', present)
        loop = present.index('for (const auto& [browser, hosted] : hosted_) {')
        self.assertIn('if (browser != window) {\n        continue;\n      }', present[loop:])
        emit = present[present.index('Emit("bridge"', loop):]
        flat = re.sub(r'\s+', ' ', emit[:emit.index(';')])
        self.assertIn('.Set("event", "activation")', flat)
        self.assertIn('.Set("key", observer->key())', flat)
        self.assertIn('.Set("reason", pip ? "pictureInPicture" : "page")', flat)
        self.assertNotIn('->Show(', present)
        self.assertNotIn('->Activate(', present)
        self.assertNotIn('hosted.shown', present)
        self.assertTrue(present.rstrip().endswith('return true;\n    }\n    return false;\n  }'))

        patch = (REPO / 'engine/patches/chromium-linux-companion-browsers.patch').read_text()
        asks = []
        function = None
        for line in patch.splitlines():
            named = re.search(r'(?:^@@ .* @@ |^[ +])[\w:<>* ]*\bBrowserView::(\w+)\(', line)
            if named:
                function = named.group(1)
            if line.startswith('--- '):
                function = None
            asked = re.search(r'g_ardia_linux_present_companion\(browser_\.get\(\), (true|false)\)', line)
            if asked and function:
                asks.append((function, asked.group(1)))
        activating = {name for name, activate in asks if activate == 'true'}
        self.assertEqual(activating, {'Show', 'Activate'})
        self.assertIn('ShowInactive', {name for name, activate in asks if activate == 'false'})


    def test_the_shell_reads_paste_text_from_chromiums_copy_paste_clipboard(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        ops = host[host.index('void DispatchEngineOp('):host.index('void CloseBrowsersOfProfile(')]
        self.assertIn('if (op == "readClipboardText") {\n      ardia::desktop::ReadDesktopClipboardText(', ops)
        self.assertNotIn('ui::Clipboard', host)
        shared = (DESKTOP_SOURCE / 'ardia/desktop/ac_desktop_clipboard.cc').read_text()
        read = shared[shared.index('void ReadOutsideTheCaller('):shared.index('void WriteOutsideTheCaller(')]
        posted = shared[shared.index('void ReadDesktopClipboardText('):shared.index('void WriteDesktopClipboardText(')]
        self.assertIn('GetCurrentDefault()->PostTask(', posted)
        self.assertIn('base::BindOnce(&ReadOutsideTheCaller, std::move(reply))', posted)
        self.assertNotIn('ReadText(', posted)
        self.assertIn('clipboard->ReadText(\n      ui::ClipboardBuffer::kCopyPaste,', read)
        self.assertIn('result.Set("text", base::UTF16ToUTF8(text));', read)

    def test_the_shell_writes_the_apps_copies_to_chromiums_copy_paste_clipboard(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        ops = host[host.index('void DispatchEngineOp('):host.index('void CloseBrowsersOfProfile(')]
        self.assertIn('if (op == "writeClipboardText") {\n      ardia::desktop::WriteDesktopClipboardText(', ops)
        self.assertNotIn('ScopedClipboardWriter', host)
        shared = (DESKTOP_SOURCE / 'ardia/desktop/ac_desktop_clipboard.cc').read_text()
        posted = shared[shared.index('void WriteDesktopClipboardText('):]
        write = shared[shared.index('void WriteOutsideTheCaller('):shared.index('void ReadDesktopClipboardText(')]
        self.assertIn('args.FindString("text")', posted)
        self.assertIn('GetCurrentDefault()->PostTask(', posted)
        self.assertNotIn('ScopedClipboardWriter', posted)
        self.assertIn('ui::ScopedClipboardWriter writer(ui::ClipboardBuffer::kCopyPaste);\n    writer.WriteText(std::move(text));', write)
        self.assertLess(write.index('writer.WriteText('), write.index('std::move(reply).Run(base::Value(OkDict()));'))

    def test_a_hidden_page_stops_rendering_but_its_window_stays_mapped_for_gpui(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        left = host[host.index('void NoteShownTabLeft('):host.index('void HidePage(')]
        self.assertIn('NoteTabShownByHost(shown, false);\n    shown->UpdateWebContentsVisibility(content::Visibility::HIDDEN);', left)
        hide = host[host.index('void HidePage('):host.index('void CreateTab(')]
        self.assertLess(hide.index('if (content::WebContents* shown = FindTab(hosted.shown)) {'),
                        hide.index('NoteShownTabLeft(browser, shown);'))
        self.assertNotIn('->Hide()', hide)
        self.assertNotIn('->Hide()', left)
        self.assertIn('ReleaseBrowserCapture(browser);', hide)
        release = host[host.index('static void ReleaseBrowserCapture('):host.index('void HidePage(')]
        self.assertIn('aura::client::GetCaptureClient(root)', release)
        self.assertIn('capture && root->Contains(capture)', release)
        self.assertIn('capture_client->ReleaseCapture(capture);', release)
        observer_src = (REPO / 'engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_observer.cc').read_text()
        rehide = observer_src[observer_src.index('void DesktopTabObserver::OnVisibilityChanged('):observer_src.index('void DesktopTabObserver::OnRecentlyAudibleChanged(')]
        self.assertIn('ShownByHost(web_contents()) != false) {\n    return;', rehide)
        self.assertIn('PostTask(', rehide)
        self.assertIn('ShownByHost(contents.get()) == false', rehide)
        self.assertIn('contents->UpdateWebContentsVisibility(\n                  content::Visibility::HIDDEN);', rehide)
        replace = host[host.index('void ReplaceTabContents('):host.index('void OnTabStripModelChanged(')]
        self.assertIn('const bool was_hidden =\n        !shown_in_browser && old_contents && ShownByHost(old_contents) == false;', replace)
        self.assertIn('} else if (hidden) {\n                NoteTabShownByHost(contents, false);\n              }', replace)

    def test_hosted_link_previews_move_to_the_top_of_the_page(self):
        patch = (REPO / 'engine/patches/chromium-hosted-link-preview.patch').read_text()
        self.assertIn('chromium chromium-hosted-link-preview.patch linux',
                      (REPO / 'engine/patches/series').read_text().splitlines())

        def added_code(marker):
            hunk, = (part for part in patch.split('\n@@ ')[1:] if marker in part)
            return ''.join(line[1:] for line in hunk.splitlines(keepends=True)
                           if line.startswith('+') and not line.startswith('+++'))

        configure = next(line for line in patch.splitlines() if 'bubble->SetStayInPage' in line)
        probe = r"""
#include <cassert>

namespace gfx {
struct Rect { int x, y, width, height; };
}
struct Point { int left, top; int x() const { return left; } int y() const { return top; } };
struct Size { int w = 236; int width() const { return w; } int height() const { return 45; } };
struct Page { int h = 661; Page bounds() const { return *this; } int height() const { return h; } };
struct Bubble {
  Page page;
  Point top_left{272, 130}, position_{-1, 617};
  Size size_;
  gfx::Rect bounds{};
  bool rtl = false, contains_mouse_ = false;
  int moves = 0, ordinary_moves = 0;
""" + added_code('bool stay_in_page_') + added_code('void SetStayInPage') + r"""
  void SetBounds(gfx::Rect rect) { bounds = rect; ++moves; }
  void RepositionPopup() {
    const int kWindowMargin = 8, kBubblePaintMargin = 9;
    auto* popup_ = this;
""" + added_code('popup_->SetBounds') + r"""
  }
  void HideInstantly() {
    auto* status_bubble_ = this;
""" + added_code('status_bubble_->show_at_top_') + r"""
  }
  void Exit() {
    contains_mouse_ = false;
""" + added_code('if (left_content)') + r"""
  }
  void ReplaceExpandedLink(Point last_mouse_moved_location_) {
""" + added_code('if (is_expanded_ && !url.is_empty())') + r"""
  }
  void CheckMove(int x, int y, int expected_y) {
    contains_mouse_ = true;
    AvoidMouse({x, y});
    assert(bounds.y == expected_y);
  }
  void AvoidMouse(Point location) {
    const int kMousePadding = 20;
    auto* base_view_ = &page;
    const int x = location.x() - top_left.x();
    Point relative_location{rtl ? 881 - x : x - position_.x(),
                            location.y() - top_left.y() - position_.y()};
""" + added_code('const bool at_top') + r"""
    ++ordinary_moves;
  }
};
void check(bool normal, bool supports_strip, bool hosted, bool rtl = false) {
  const auto GetIsNormalType = [=] { return normal; };
  const auto GetSupportsTabStrip = [=] { return supports_strip; };
  Bubble preview;
  auto* bubble = &preview;
""" + configure[1:] + r"""
  if (!hosted) {
    preview.CheckMove(356, 769, 0);
    assert(preview.ordinary_moves == 1 && !preview.moves);
    preview.Exit();
    assert(preview.bounds.y == 747);
    return;
  }
  preview.rtl = rtl;
  preview.position_.left = rtl ? 646 : -1;
  const int x = rtl ? 1069 : 356;
  preview.RepositionPopup();
  constexpr int top = 129, bottom = 747;
  preview.CheckMove(x, 727, bottom);
  preview.CheckMove(x, 728, top);
  assert(preview.bounds.x == (rtl ? 918 : 271));
  const int moves = preview.moves;
  preview.CheckMove(x, 724, top);
  assert(preview.moves == moves);
  preview.CheckMove(x, 723, bottom);
  preview.CheckMove(rtl ? 897 : 527, 769, bottom);
  preview.CheckMove(rtl ? 898 : 526, 769, top);
  preview.CheckMove(rtl ? 894 : 530, 769, top);
  preview.CheckMove(rtl ? 893 : 531, 769, bottom);
  preview.ReplaceExpandedLink({x, 769});
  assert(preview.bounds.y == top);
  const int moves_before_exit = preview.moves;
  preview.Exit();
  preview.ReplaceExpandedLink({x, 400});
  assert(preview.moves == moves_before_exit && preview.bounds.y == top);
  preview.size_.w = 480;
  preview.RepositionPopup();
  assert(preview.bounds.y == top && preview.bounds.width == 480);
  preview.HideInstantly();
  preview.size_.w = 236;
  preview.RepositionPopup();
  assert(preview.bounds.y == bottom);
  preview.page.h = 90;
  preview.position_.top = 46;
  preview.RepositionPopup();
  preview.CheckMove(x, 160, 176);
  assert(!preview.ordinary_moves);
}
int main() {
  check(true, false, true);
  check(true, false, true, true);
  check(true, true, false);
  check(false, false, false);
}
"""
        with tempfile.TemporaryDirectory(prefix='ardia-link-preview-') as directory:
            binary = Path(directory) / 'preview'
            subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                            '-x', 'c++', '-', '-o', str(binary)], input=probe, text=True, check=True, timeout=30)
            subprocess.run([str(binary)], check=True, timeout=10)

    def test_a_hosted_page_draws_no_contents_separator_above_its_page(self):
        patch = (REPO / 'engine/patches/chromium-linux-hosted-browser-windows.patch').read_text()
        self.assertNotIn(
            'browser_view_tabbed_layout_impl.cc',
            patch,
            'the series base archive has no copy of the tabbed layout, so the fix stays in files it holds',
        )
        view = re.search(
            r'(?ms)^\+\+\+ b/chrome/browser/ui/views/frame/browser_view\.cc\n(.*?)(?=^--- |\Z)',
            patch,
        )
        self.assertIsNotNone(view, 'the hosted-window patch changes BrowserView')
        hunk = view.group(1)
        added = '\n'.join(line[1:] for line in hunk.splitlines() if line.startswith('+'))
        self.assertIn('extern bool g_ardia_linux_hosts_normal_windows;', added)
        self.assertIn(
            '  void OnViewLayoutInvalidated(views::View* observed_view) override {\n'
            '    view_->SetShouldShowTopSeparator(false);\n'
            '  }',
            added,
            'the separator is turned off in the same invalidation that turned it on, before the view lays out',
        )
        self.assertIn(
            '  multi_contents_view_ = AddChildView(std::move(multi_contents_view));\n'
            '+#if BUILDFLAG(IS_LINUX)\n'
            '+  if (g_ardia_linux_hosts_normal_windows && GetIsNormalType()) {\n'
            '+    new ArdiaLinuxHostedSeparatorSuppressor(multi_contents_view_);\n'
            '+  }',
            hunk,
            'only app-hosted normal windows watch their multi-contents view',
        )
        self.assertNotIn('DeprecatedLayoutImmediately', added, 'no second layout per pass')

    def test_app_host_wires_v2_api_never_dlcloses_and_hooks_lifecycle(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()
        self.assertIn('dlopen(library_path.value().c_str(), RTLD_NOW | RTLD_LOCAL)', host)
        self.assertNotIn('dlclose(', host)
        for symbol in (
            'ARDIA_APP_START_SYMBOL',
            'ARDIA_APP_ABI_VERSION_SYMBOL',
            'ARDIA_APP_STOP_SYMBOL',
            'ARDIA_APP_START_FAILURE_TEXT_SYMBOL',
        ):
            self.assertIn(symbol, host)
        for slot in (
            '&ApiSetEventSink',
            '&ApiHostCall',
            '&ApiEngineCall',
            '&ApiTestGateRefusal',
            '&ApiPostTask',
            '&ApiWatchFd',
            '&ApiUnwatchFd',
            '&ApiDisplay',
            '&ApiAttachWindow',
            '&ApiDetachWindow',
            '&ApiSetQuestionHandler',
            '&ApiSetDisplayDispatch',
        ):
            self.assertIn(slot, host)
        self.assertIn('CallIntoApp(stop_fn_)', host)
        observer_h = (REPO / 'engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_observer.h').read_text()
        self.assertIn('blocked_content::UrlListManager::Observer', observer_h)
        self.assertNotIn('PopupBlockerTabHelper::Observer', host)
        self.assertNotIn('PopupBlockerTabHelper::Observer', observer_h)
        self.assertIn('#include "chrome/browser/lifetime/application_lifetime.h"', host)
        self.assertIn('#include "components/find_in_page/find_types.h"', host)
        self.assertIn('TabStripModelChange::kReplaced', host)
        self.assertIn('g_ardia_linux_hosts_normal_windows = true;', host)
        self.assertIn('g_ardia_linux_frame_view = &CreateLinuxHostedFrameView;', host)
        self.assertIn('g_ardia_linux_before_shutdown = &StopLinuxAppHost;', host)
        self.assertIn('g_ardia_linux_defer_quit =', host)
        self.assertIn('SendSecretJson(ardia::Secret(', host)
        self.assertIn('DesktopPrivateSessions::Get()->Release(', host)
        self.assertIn('ResolveDesktopProfile(\n        profile_name, false,', host)

        x11_host = (LINUX / 'ac_linux_x11_host.cc').read_text()
        self.assertIn('ReparentWindow', x11_host)
        self.assertIn('.Sync()', x11_host)
        self.assertIn('X11WindowIsDescendantOf', x11_host)
        self.assertIn('ConfigureWindow', x11_host)
        self.assertIn('ARDIA_ENGINE_SURFACE_X11', x11_host)
        self.assertIn('ARDIA_ENGINE_SURFACE_WAYLAND', x11_host)

        fd_watch = (LINUX / 'ac_linux_fd_watch.cc').read_text()
        self.assertIn('g_source_new', fd_watch)
        self.assertIn('G_IO_HUP | G_IO_ERR | G_IO_NVAL', fd_watch)
        self.assertIn('ReadyBitsFromPollEvents', fd_watch)
        self.assertIn('PollReadyBits', fd_watch)

        linux_host = (LINUX / 'ac_linux_host.cc').read_text()
        self.assertIn('ardiacore::PrepareLinuxAppHost();', linux_host)
        self.assertIn('if (ardiacore::StartLinuxAppHost()) return;', linux_host)
        self.assertIn('ardiacore::StopLinuxAppHost();', linux_host)
        self.assertLess(
            linux_host.index('g_ardia_linux_unhandled_key ='),
            linux_host.index('if (ardiacore::StartLinuxAppHost()) return;'),
        )
        self.assertLess(
            linux_host.index('ardia::SetLinuxOpenUrlsSink('),
            linux_host.index('if (ardiacore::StartLinuxAppHost()) return;'),
        )

        patch = (REPO / 'engine/patches/chromium-ardia-linux-layer.patch').read_text()
        self.assertIn('ardia::AddLinuxParts(this);', patch)
        self.assertIn('ardia::PrepareLinuxHost();', patch)
        self.assertIn('ardia::StartLinuxHost();', patch)
        self.assertIn('ardia::StopLinuxHost();', patch)
        self.assertIn('g_ardia_linux_before_shutdown', patch)
        self.assertIn('g_ardia_linux_defer_quit', patch)

        hosted_patch = (REPO / 'engine/patches/chromium-linux-hosted-browser-windows.patch').read_text()
        self.assertIn('g_ardia_linux_hosts_normal_windows', hosted_patch)
        self.assertIn('g_ardia_linux_frame_view', hosted_patch)
        self.assertIn('chromium-linux-hosted-browser-windows.patch linux', (REPO / 'engine/patches/series').read_text())

        build = (LINUX / 'BUILD.gn').read_text()
        for entry in (
            '"ac_linux_app_core.cc"',
            '"ac_linux_app_host.cc"',
            '"ac_linux_fd_watch.cc"',
            '"ac_linux_hosted_frame_view.cc"',
            '"ac_linux_hosted_frame_view.h"',
            '"ac_linux_x11_host.cc"',
            '"public/ardia_engine_api.h"',
            '"//chrome/browser/ui/views/frame:browser_frame_view"',
            '"//components/keep_alive_registry"',
            '"//ui/base:ozone_buildflags"',
            '"//ui/gfx/x"',
            '"//build/config/linux:glib"',
        ):
            self.assertIn(entry, build)

    def test_closing_a_tab_runs_unload_handlers_without_prompt_and_wires_deadline_delete(self):
        host = (LINUX / 'ac_linux_app_host.cc').read_text()

        def body(signature):
            start = host.index(signature)
            return host[start:host.index('\n  }\n', start)]

        close = re.sub(r'\s+', ' ', body('  base::DictValue CloseTab(const base::DictValue& args) {'))
        self.assertIn('return core_.CloseTab( key, true,', close)
        delegate = re.sub(r'\s+', ' ', body('  DesktopTabObserverDelegate ObserverDelegate() {'))
        self.assertIn('delegate.delete_closed_tab = base::BindRepeating( &LinuxAppHost::DeleteClosedTab, base::Unretained(this))', delegate)
        delete = body('  void DeleteClosedTab(content::WebContents* contents) {')
        self.assertIn('core_.DeleteClosedTab(contents);', delete)
        host_core = (REPO / 'engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_host_core.cc').read_text()
        shared_close = host_core[host_core.index('base::DictValue DesktopHostCore::CloseTab('):host_core.index('void DesktopHostCore::DeleteClosedTab(')]
        self.assertIn('if (allow_before_unload) {', shared_close)
        self.assertIn('contents->NeedToFireBeforeUnloadOrUnloadEvents()', shared_close)
        self.assertIn('observer->CloseAfterUnloadHandlers(', shared_close)


if __name__ == '__main__':
    unittest.main()
