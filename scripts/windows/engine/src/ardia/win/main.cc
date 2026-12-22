#include "ardia/win/main.h"

#include <windows.h>

#include <share.h>
#include <stdio.h>

#include <memory>
#include <string>
#include <string_view>
#include <utility>

#include "ardia/core/ac_hooks.h"
#include "ardia/core/ac_launch_switches.h"
#include "ardia/desktop/ac_desktop_host_core.h"
#include "ardia/desktop/ac_desktop_memory_policy.h"
#include "ardia/desktop/ac_desktop_quit_stall.h"
#include "chrome/browser/ardia/ac_cli_console_ring.h"
#include "chrome/browser/ardia/ac_cli_lean_mode.h"
#include "chrome/browser/ardia/ac_cli_tab_interceptors.h"
#include "chrome/browser/ardia/ac_cli_visible_tabs.h"
#include "ardia/win/api.h"
#include "ardia/win/frame_view.h"
#include "ardia/win/hooks.h"
#include "ardia/win/host.h"
#include "ardia/win/kept_pages.h"
#include "ardia/win/launch_features.h"
#include "ardia/win/launch_guard.h"
#include "ardia/win/page_links.h"
#include "ardia/win/profiles.h"
#include "ardia/win/renderer_efficiency.h"
#include "ardia/win/test_gate.h"
#include "ardia/win/webui/webui_mode.h"
#include "ardia/win/webui/webui_shell.h"
#include "ardia/win/webui/webui_window_policy.h"
#include "base/base_paths.h"
#include "base/base_paths_win.h"
#include "base/base_switches.h"
#include "base/callback_list.h"
#include "base/command_line.h"
#include "base/files/file_path.h"
#include "base/files/file_util.h"
#include "base/functional/bind.h"
#include "base/location.h"
#include "base/logging.h"
#include "base/no_destructor.h"
#include "base/path_service.h"
#include "base/strings/utf_string_conversions.h"
#include "base/process/launch.h"
#include "base/process/process.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_cli_network_ring.h"
#include "chrome/browser/ardia/ac_profile_deletion.h"
#include "chrome/browser/devtools/chrome_devtools_manager_delegate.h"
#include "chrome/chrome_elf/chrome_elf_main.h"
#include "chrome/install_static/user_data_dir.h"
#include "chrome/browser/chrome_browser_main.h"
#include "chrome/browser/chrome_browser_main_extra_parts.h"
#include "chrome/browser/lifetime/application_lifetime.h"
#include "chrome/browser/lifetime/application_lifetime_desktop.h"
#include "chrome/browser/lifetime/browser_shutdown.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/common/chrome_switches.h"
#include "components/keep_alive_registry/keep_alive_types.h"
#include "components/keep_alive_registry/scoped_keep_alive.h"
#include "components/url_formatter/url_fixer.h"
#include "content/public/common/content_switches.h"
#include "media/base/media_switches.h"
#include "url/gurl.h"

extern void (*g_ardia_linux_page_host_binder)(
    content::RenderFrameHost&, blink::AssociatedInterfaceRegistry&);

namespace base {
extern bool (*g_ardia_pre_translate_message)(const MSG& msg);
}

namespace ardia_win {

namespace {

struct App {
  HMODULE module = nullptr;
  ArdiaAppPreTranslateFunction pre_translate = nullptr;
  ArdiaAppStopFunction stop = nullptr;
  bool started = false;
};

App& TheApp() {
  static App app;
  return app;
}

int& RequestedExitCode() {
  static int exit_code = 0;
  return exit_code;
}

struct Gate {
  std::string refusal = "no scratch ARDIA_DATA_DIR";
  bool asked = false;
  std::string port;
};

Gate& TheGate() {
  static base::NoDestructor<Gate> gate;
  return *gate;
}

std::unique_ptr<ScopedKeepAlive>& KeepAlive() {
  static base::NoDestructor<std::unique_ptr<ScopedKeepAlive>> keep_alive;
  return *keep_alive;
}

std::wstring Environment(const wchar_t* name) {
  std::wstring value(32768, L'\0');
  DWORD length = ::GetEnvironmentVariableW(name, value.data(),
                                          static_cast<DWORD>(value.size()));
  if (length == 0 || length >= value.size()) {
    return std::wstring();
  }
  value.resize(length);
  return value;
}

bool Set(const std::wstring& value) {
  return !value.empty() && value != L"0";
}

void AddFeatures(base::CommandLine* command_line,
                 const char* switch_name,
                 std::string_view features) {
  const std::string existing = ardia_win::launch_features::AllSwitchValues(
      command_line->argv(), switch_name,
      command_line->GetSwitchValueASCII(switch_name));
  const std::string merged =
      ardia_win::launch_features::Merged(switch_name, existing, features);
  command_line->RemoveSwitch(switch_name);
  if (!merged.empty()) {
    command_line->AppendSwitchASCII(switch_name, merged);
  }
}

void AddDefaultDisabledFeatures(base::CommandLine* command_line,
                                std::string_view features) {
  size_t enable_count = 0;
  const std::string existing_enable =
      ardia_win::launch_features::AllSwitchValues(
          command_line->argv(), switches::kEnableFeatures,
          command_line->GetSwitchValueASCII(switches::kEnableFeatures),
          &enable_count);
  if (enable_count > 1) {
    command_line->RemoveSwitch(switches::kEnableFeatures);
    if (!existing_enable.empty()) {
      command_line->AppendSwitchASCII(switches::kEnableFeatures,
                                      existing_enable);
    }
  }
  const std::string existing_disable =
      ardia_win::launch_features::AllSwitchValues(
          command_line->argv(), switches::kDisableFeatures,
          command_line->GetSwitchValueASCII(switches::kDisableFeatures));
  const std::string merged = ardia_win::launch_features::Merged(
      switches::kDisableFeatures, existing_disable, features,
      switches::kEnableFeatures, existing_enable);
  command_line->RemoveSwitch(switches::kDisableFeatures);
  if (!merged.empty()) {
    command_line->AppendSwitchASCII(switches::kDisableFeatures, merged);
  }
}

void AddDefaultEnabledFeatures(base::CommandLine* command_line,
                               std::string_view features) {
  size_t disable_count = 0;
  const std::string existing_disable =
      ardia_win::launch_features::AllSwitchValues(
          command_line->argv(), switches::kDisableFeatures,
          command_line->GetSwitchValueASCII(switches::kDisableFeatures),
          &disable_count);
  if (disable_count > 1) {
    command_line->RemoveSwitch(switches::kDisableFeatures);
    if (!existing_disable.empty()) {
      command_line->AppendSwitchASCII(switches::kDisableFeatures,
                                      existing_disable);
    }
  }
  const std::string existing_enable =
      ardia_win::launch_features::AllSwitchValues(
          command_line->argv(), switches::kEnableFeatures,
          command_line->GetSwitchValueASCII(switches::kEnableFeatures));
  const std::string merged = ardia_win::launch_features::Merged(
      switches::kEnableFeatures, existing_enable, features,
      switches::kDisableFeatures, existing_disable);
  command_line->RemoveSwitch(switches::kEnableFeatures);
  if (!merged.empty()) {
    command_line->AppendSwitchASCII(switches::kEnableFeatures, merged);
  }
}

constexpr char kProfileDiskCacheBytes[] = "536870912";

void AddDiskCacheSizeSwitch(base::CommandLine* command_line) {
  if (!command_line->HasSwitch(switches::kDiskCacheSize)) {
    command_line->AppendSwitchASCII(switches::kDiskCacheSize,
                                    kProfileDiskCacheBytes);
  }
}

constexpr const char* kSwitchesThatOpenTheProfile[] = {
    "allow-insecure-localhost",
    "auto-open-devtools-for-tabs",
    "custom-devtools-frontend",
    "devtools-flags",
    "disable-extensions-except",
    "disable-web-security",
    "enable-automation",
    "enable-ui-devtools",
    "extensions-on-chrome-urls",
    "extensions-on-extension-urls",
    "host-resolver-rules",
    "host-rules",
    "ignore-certificate-errors",
    "ignore-certificate-errors-spki-list",
    "load-apps",
    "load-extension",
    "log-net-log",
    "net-log-capture-mode",
    "proxy-pac-url",
    "proxy-server",
    "remote-allow-origins",
    "remote-debugging-address",
    "remote-debugging-io-pipes",
    "remote-debugging-pipe",
    "remote-debugging-port",
    "remote-debugging-socket-name",
    "remote-debugging-targets",
    "silent-debugger-extension-api",
    "ssl-key-log-file",
    "unsafely-treat-insecure-origin-as-secure",
    "webtransport-developer-mode",
};

bool BrowserProcess(const base::CommandLine& command_line) {
  return command_line.GetSwitchValueNative(switches::kProcessType).empty();
}

constexpr size_t kLongestUserDataDirectory = 32768;

std::wstring ChromiumUserDataDir() {
  std::wstring user_data_dir(kLongestUserDataDirectory, L'\0');
  std::wstring invalid(kLongestUserDataDirectory, L'\0');
  if (!GetUserDataDirectoryThunk(user_data_dir.data(), user_data_dir.size(),
                                 invalid.data(), invalid.size(), nullptr) ||
      invalid[0] != L'\0') {
    return std::wstring();
  }
  const size_t end = user_data_dir.find(L'\0');
  if (end == std::wstring::npos) {
    return std::wstring();
  }
  user_data_dir.resize(end);
  return user_data_dir;
}

constexpr const char* kWindowsSwitchesThatOpenTheProfile[] = {
    "browser-subprocess-path",
    "gpu-launcher",
    "no-sandbox",
    "renderer-cmd-prefix",
    "utility-cmd-prefix",
};

void KeepRealProfileClosed(base::CommandLine* command_line) {
  if (TheGate().refusal.empty()) {
    return;
  }
  for (const char* name : kSwitchesThatOpenTheProfile) {
    command_line->RemoveSwitch(name);
  }
  for (const char* name : kWindowsSwitchesThatOpenTheProfile) {
    command_line->RemoveSwitch(name);
  }
  ::SetEnvironmentVariableW(L"SSLKEYLOGFILE", nullptr);
  if (::GetEnvironmentVariableW(L"SSLKEYLOGFILE", nullptr, 0) != 0) {
    LOG(ERROR) << "Ardia engine: SSLKEYLOGFILE could not be cleared outside "
                  "a test instance; not starting";
    base::Process::TerminateCurrentProcessImmediately(1);
  }
}

void DecideTestGate(base::CommandLine* command_line) {
  for (const char* forbidden :
       {switches::kRemoteDebuggingPort, switches::kRemoteDebuggingPipe,
        "remote-allow-origins", kTestInstanceSwitch, ardiacore::kTestSwitch,
        ardiacore::kTraceSwitch, ardiacore::kDataDirSwitch}) {
    command_line->RemoveSwitch(forbidden);
  }
  std::wstring data_dir = Environment(L"ARDIA_DATA_DIR");
  while (!data_dir.empty() &&
         (data_dir.back() == L'\\' || data_dir.back() == L'/')) {
    data_dir.pop_back();
  }
  const std::wstring port = Environment(L"ARDIA_REMOTE_DEBUGGING_PORT");
  const std::wstring test = Environment(L"ARDIA_TEST");
  const std::wstring trace = Environment(L"ARDIA_TRACE");
  Gate& gate = TheGate();
  std::wstring refusal = TestGateRefusal(data_dir, ChromiumUserDataDir());
  if (refusal.empty()) {
    refusal = HoldScratchFolders(data_dir, ChromiumUserDataDir());
  }
  gate.refusal = base::WideToUTF8(refusal);
  gate.asked = !port.empty() || !test.empty() || !trace.empty();
  KeepRealProfileClosed(command_line);
  if (!gate.refusal.empty()) {
    return;
  }
  command_line->AppendSwitch(kTestInstanceSwitch);
  if (!port.empty()) {
    command_line->AppendSwitchNative(switches::kRemoteDebuggingPort, port);
    command_line->AppendSwitchASCII("remote-allow-origins", "*");
    gate.port = base::WideToUTF8(port);
  }
  if (!test.empty()) {
    command_line->AppendSwitchNative(ardiacore::kTestSwitch, test);
  }
  if (!trace.empty()) {
    command_line->AppendSwitchNative(ardiacore::kTraceSwitch, trace);
  }
}

void AddLaunchSwitches(base::CommandLine* command_line) {
  command_line->AppendSwitch(switches::kNoStartupWindow);
  command_line->AppendSwitch(switches::kNoFirstRun);
  command_line->AppendSwitch(switches::kNoDefaultBrowserCheck);
  command_line->AppendSwitch(switches::kHideCrashRestoreBubble);
  command_line->AppendSwitch("keep-old-history");
  AddFeatures(command_line, switches::kDisableFeatures,
              "CalculateNativeWinOcclusion,SettingsGlowupJourneys");
  AddDefaultDisabledFeatures(command_line,
                             ardia_win::launch_features::kFrozenTabMemoryPoll);
  AddFeatures(command_line, switches::kEnableFeatures, "WebContentsDiscard");
  AddDiskCacheSizeSwitch(command_line);
  if (!command_line->HasSwitch("energy-saver-fps-limit")) {
    command_line->AppendSwitchASCII("energy-saver-fps-limit", "9001");
  }
  AddFeatures(command_line, switches::kEnableFeatures,
              ardia_win::launch_features::kV8HighPriorityThreads);
  AddDefaultEnabledFeatures(command_line,
                            ardia_win::launch_features::kCanvas2dDeferredFlush);
  ardia::desktop_memory::Apply(command_line, AddDefaultDisabledFeatures);
  std::wstring data_dir = Environment(L"ARDIA_DATA_DIR");
  while (!data_dir.empty() &&
         (data_dir.back() == L'\\' || data_dir.back() == L'/')) {
    data_dir.pop_back();
  }
  if (!data_dir.empty()) {
    command_line->AppendSwitchNative(ardiacore::kDataDirSwitch, data_dir);
    command_line->AppendSwitchNative(switches::kUserDataDir,
                                     data_dir + L"\\Chromium");
  }
  if (IsBackgroundLaunch()) {
    command_line->AppendSwitch(ardiacore::kBackgroundSwitch);
    command_line->AppendSwitch(switches::kMuteAudio);
    command_line->AppendSwitch(switches::kUseFakeDeviceForMediaStream);
  }
  std::wstring app_switches = Environment(L"ARDIA_SWITCHES");
  if (!app_switches.empty()) {
    command_line->AppendSwitchNative(ardiacore::kSwitchesSwitch, app_switches);
  }
}

void WriteLaunchLog(const std::string& line) {
  std::wstring path =
      base::CommandLine::ForCurrentProcess()->GetSwitchValueNative("log-file");
  if (path.empty()) {
    path = LaunchLogPath();
  }
  if (path.empty()) {
    return;
  }
  FILE* file = _wfsopen(path.c_str(), L"ab", _SH_DENYNO);
  if (!file) {
    return;
  }
  const std::string text = "engine 0 " + line + "\n";
  fwrite(text.data(), 1, text.size(), file);
  fclose(file);
}

void SaveLaunchGuardFacts(const LaunchGuardFacts& facts) {
  const std::wstring data_dir = AppDataDirectory();
  if (data_dir.empty()) {
    return;
  }
  const std::string json =
      "{\"waitedForPreviousMs\":" +
      std::to_string(facts.predecessor_wait_ms < 0 ? 0
                                                    : facts.predecessor_wait_ms) +
      ",\"unfinishedStartsBefore\":" +
      std::to_string(facts.unfinished_starts_before) +
      ",\"restoreStateSetAside\":" +
      (facts.recovered_to.empty() ? "false" : "true") +
      ",\"profileHeldByAnother\":" +
      (facts.profile_held_by_another ? "true" : "false") + "}\n";
  FILE* file = nullptr;
  if (_wfopen_s(&file, (data_dir + L"\\launch-guard.json").c_str(), L"wb") !=
          0 ||
      !file) {
    return;
  }
  fwrite(json.data(), 1, json.size(), file);
  fclose(file);
}

void NoteLaunchGuard() {
  const LaunchGuardFacts& facts = GuardFacts();
  SaveLaunchGuardFacts(facts);
  WriteLaunchLog("launch guard: waited " +
                 std::to_string(facts.predecessor_wait_ms < 0
                                    ? 0
                                    : facts.predecessor_wait_ms) +
                 " ms for a previous Ardia, " +
                 std::to_string(facts.unfinished_starts_before) +
                 " unfinished starts before this one, restore state " +
                 (facts.recovered_to.empty() ? "kept" : "set aside"));
}

void NoteTestGate() {
  const Gate& gate = TheGate();
  if (!gate.refusal.empty() && !gate.asked) {
    return;
  }
  const std::string facts =
      std::string("; ardiacore test instance: ") +
      (ardiacore::TestInstance() ? "yes" : "no") +
      "; reauth=granted honoured: " +
      (ardiacore::TestValue("reauth") == "granted" ? "yes" : "no");
  std::string line =
      gate.refusal.empty()
          ? "test gate: a test instance; remote debugging port: " +
                (gate.port.empty() ? std::string("none") : gate.port) + facts
          : "test gate: ARDIA_REMOTE_DEBUGGING_PORT, ARDIA_TEST and "
            "ARDIA_TRACE ignored: not a test instance (" +
                gate.refusal + ")" + facts;
  LOG(WARNING) << "Ardia engine " << line;
  WriteLaunchLog(line);
}

bool ForEngineWindow(const MSG& msg) {
  constexpr wchar_t kPrefix[] = L"Chrome_";
  constexpr int kPrefixLength = 7;
  if (!msg.hwnd) {
    return false;
  }
  wchar_t name[kPrefixLength + 2] = {};
  int length = ::GetClassNameW(msg.hwnd, name, kPrefixLength + 2);
  return length >= kPrefixLength &&
         std::wstring_view(name, kPrefixLength) == kPrefix;
}

FILE*& InputTrace() {
  static FILE* trace = nullptr;
  return trace;
}

bool Traced(const MSG& msg) {
  return (msg.message >= WM_MOUSEFIRST && msg.message <= WM_MOUSELAST) ||
         (msg.message >= WM_NCMOUSEMOVE && msg.message <= WM_NCXBUTTONDBLCLK) ||
         (msg.message >= WM_KEYFIRST && msg.message <= WM_KEYLAST) ||
         (msg.message >= WM_NCPOINTERUPDATE && msg.message <= WM_POINTERHWHEEL);
}

void Trace(const MSG& msg, bool engine_window, bool taken) {
  FILE* trace = InputTrace();
  if (!trace || !Traced(msg)) {
    return;
  }
  static int moves = 0;
  if (msg.message == WM_MOUSEMOVE || msg.message == WM_POINTERUPDATE ||
      msg.message == WM_NCMOUSEMOVE || msg.message == WM_NCPOINTERUPDATE) {
    if (++moves > 40) {
      return;
    }
  }
  wchar_t name[64] = {};
  ::GetClassNameW(msg.hwnd, name, 64);
  fprintf(trace, "%lu msg=0x%04x hwnd=%p class=%ls engine=%d taken=%d\n",
          static_cast<unsigned long>(::GetTickCount()), msg.message,
          static_cast<void*>(msg.hwnd), name, engine_window ? 1 : 0,
          taken ? 1 : 0);
  fflush(trace);
}

bool PreTranslate(const MSG& msg) {
  if (TakeTopEdgePress(msg)) {
    return true;
  }
  App& app = TheApp();
  const bool engine_window = ForEngineWindow(msg);
  bool taken = false;
  if (app.started && app.pre_translate && !engine_window) {
    taken = app.pre_translate(&msg) != 0;
  }
  Trace(msg, engine_window, taken);
  return taken;
}

void ShowStartFailureAndQuit(const std::wstring& reason) {
  if (!IsBackgroundLaunch()) {
    const std::wstring log = LaunchLogPath();
    std::wstring text = L"Ardia couldn't start.\n\n" + reason +
                        L"\n\nInstalling Ardia again from ardia.dev usually "
                        L"fixes this.";
    if (!log.empty()) {
      text += L" The details are in " + log + L".";
    }
    ::MessageBoxW(nullptr, text.c_str(), L"Ardia",
                  MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TASKMODAL |
                      MB_TOPMOST);
  }
  QuitApp();
}

void FailStart(const std::wstring& reason) {
  MarkStartSettled();
  LOG(ERROR) << "Ardia: the app did not start: " << base::WideToUTF8(reason);
  WriteLaunchLog("app start failed: " + base::WideToUTF8(reason));
  base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&ShowStartFailureAndQuit, reason));
}

std::wstring AppRefusal(HMODULE module, int result) {
  std::wstring reason;
  if (auto failure = reinterpret_cast<ArdiaAppStartFailureFunction>(
          ::GetProcAddress(module, ARDIA_APP_START_FAILURE_SYMBOL))) {
    const wchar_t* text = failure();
    if (text && *text) {
      reason = text;
    }
  } else if (auto narrow = reinterpret_cast<ArdiaAppStartFailureTextFunction>(
                 ::GetProcAddress(module,
                                  ARDIA_APP_START_FAILURE_TEXT_SYMBOL))) {
    const char* utf8 = narrow();
    if (utf8 && *utf8) {
      reason = base::UTF8ToWide(utf8);
    }
  }
  if (reason.empty()) {
    reason = L"The app stopped while starting";
  }
  return reason + L" (code " + std::to_wstring(result) + L").";
}

void ShowRecoveryNotice(const std::wstring& folder) {
  if (IsBackgroundLaunch()) {
    return;
  }
  const std::wstring text =
      L"Ardia didn't finish starting the last few times, so it opened "
      L"without your last session.\n\nYour bookmarks, history and "
      L"passwords are untouched. The session it set aside is in " +
      folder + L".";
  ::MessageBoxW(nullptr, text.c_str(), L"Ardia",
                MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST);
}

void ClaimGuardUntilOwned(int attempts_left) {
  ClaimGuard();
  if (OwnsGuard() || attempts_left <= 0) {
    return;
  }
  base::SequencedTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE, base::BindOnce(&ClaimGuardUntilOwned, attempts_left - 1),
      base::Milliseconds(kClaimRetryMs));
}

bool StartApp() {
  App& app = TheApp();
  const std::wstring path = install_static::ReactNativeAppLibraryPath();
  const DWORD load_flags =
      path.starts_with(L"\\\\?\\")
          ? LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS
          : LOAD_WITH_ALTERED_SEARCH_PATH;
  app.module = path.empty()
                   ? nullptr
                   : ::LoadLibraryExW(path.c_str(), nullptr, load_flags);
  if (!app.module) {
    const DWORD error = path.empty() ? ERROR_MOD_NOT_FOUND : ::GetLastError();
    FailStart(error == ERROR_MOD_NOT_FOUND
                  ? L"A file Ardia needs is missing from its folder "
                    L"(Windows error 126)."
                  : L"Ardia's app library could not be loaded (Windows "
                    L"error " +
                        std::to_wstring(error) + L").");
    return false;
  }
  auto start = reinterpret_cast<ArdiaAppStartFunction>(
      ::GetProcAddress(app.module, ARDIA_APP_START_SYMBOL));
  auto abi_version = reinterpret_cast<ArdiaAppAbiVersionFunction>(
      ::GetProcAddress(app.module, ARDIA_APP_ABI_VERSION_SYMBOL));
  app.pre_translate = reinterpret_cast<ArdiaAppPreTranslateFunction>(
      ::GetProcAddress(app.module, ARDIA_APP_PRE_TRANSLATE_MESSAGE_SYMBOL));
  app.stop = reinterpret_cast<ArdiaAppStopFunction>(
      ::GetProcAddress(app.module, ARDIA_APP_STOP_SYMBOL));
  if (!start) {
    FailStart(L"Ardia's app library doesn't match its engine.");
    return false;
  }
  const uint32_t app_abi = abi_version ? abi_version() : 1u;
  if (app_abi < ARDIA_ENGINE_API_MIN_VERSION) {
    FailStart(L"Ardia's app library doesn't match its engine.");
    return false;
  }
  std::wstring traced = Environment(L"ARDIA_INPUT_TRACE");
  if (!traced.empty()) {
    _wfopen_s(&InputTrace(), traced.c_str(), L"w");
  }
  BeginApiStart();
  const int32_t result = start(app_abi == 1u ? EngineApiV1() : EngineApi());
  if (result != ARDIA_APP_START_OK) {
    FinishApiStart(false);
    FailStart(AppRefusal(app.module, result));
    return false;
  }
  FinishApiStart(true);
  app.started = true;
  base::g_ardia_pre_translate_message = &PreTranslate;
  return true;
}

void StopApp() {
  App& app = TheApp();
  base::g_ardia_pre_translate_message = nullptr;
  BeginApiStop();
  if (app.started && app.stop) {
    app.stop();
  }
  app.started = false;
  FinishApiStop();
  Host::Get()->Stop();
}

class MainParts : public ChromeBrowserMainExtraParts {
 public:
  MainParts() = default;
  MainParts(const MainParts&) = delete;
  MainParts& operator=(const MainParts&) = delete;
  ~MainParts() override = default;

  void PreEarlyInitialization() override {
    KeepRealProfileClosed(base::CommandLine::ForCurrentProcess());
  }

  void PreBrowserStart() override {
    KeepAlive() = std::make_unique<ScopedKeepAlive>(
        KeepAliveOrigin::APP_CONTROLLER, KeepAliveRestartOption::DISABLED);
  }

  void PostBrowserStart() override {
    NoteTestGate();
    NoteLaunchGuard();
    ClaimGuardUntilOwned(kClaimAttempts);
    Host::Get()->Start();
    ardia::InstallCliConsoleRing();
    ardia::InstallCliNetworkRing();
    WatchEngineEvents();
    if (!StartApp()) {
      return;
    }
    base::SequencedTaskRunner::GetCurrentDefault()->PostDelayedTask(
        FROM_HERE, base::BindOnce(&MarkStartSettled),
        base::Seconds(kStartSettlesAfterSeconds));
    const std::wstring recovered = GuardFacts().recovered_to;
    if (!recovered.empty()) {
      base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
          FROM_HERE, base::BindOnce(&ShowRecoveryNotice, recovered));
    }
  }

  void PostMainMessageLoopRun() override {
    MarkExiting();
    StopApp();
    KeepAlive().reset();
  }
};

class WindowsProfileDeletionHost : public ardia::ProfileDeletionHost {
 public:
  std::optional<std::string> FolderOnDisk(
      std::string_view app_folder) override {
    return DirectoryOfAppFolder(app_folder);
  }
  void ReleaseProfile(Profile* profile) override {
    Host::Get()->ForgetProfile(profile);
  }
};

void AddProfileDeletionParts(ChromeBrowserMainParts* main_parts) {
  main_parts->AddParts(std::make_unique<ardia::ProfileDeletionParts>(
      std::make_unique<WindowsProfileDeletionHost>()));
}

void AddMainParts(ChromeBrowserMainParts* main_parts) {
  AddProfileDeletionParts(main_parts);
  main_parts->AddParts(std::make_unique<MainParts>());
}

class WebUIMainParts : public ChromeBrowserMainExtraParts {
 public:
  WebUIMainParts() = default;
  WebUIMainParts(const WebUIMainParts&) = delete;
  WebUIMainParts& operator=(const WebUIMainParts&) = delete;
  ~WebUIMainParts() override = default;

  void PreEarlyInitialization() override {
    KeepRealProfileClosed(base::CommandLine::ForCurrentProcess());
  }

  void PreBrowserStart() override {
    KeepAlive() = std::make_unique<ScopedKeepAlive>(
        KeepAliveOrigin::APP_CONTROLLER, KeepAliveRestartOption::DISABLED);
    RegisterWebUIShell();
  }

  void PostBrowserStart() override {
    NoteTestGate();
    NoteLaunchGuard();
    WriteLaunchLog("webui shell: --ardia-shell=webui; the React Native app is "
                   "not loaded");
    ClaimGuardUntilOwned(kClaimAttempts);
    StartRendererEfficiency();
    ardia::InstallCliConsoleRing();
    ardia::InstallCliNetworkRing();
    base::g_ardia_pre_translate_message = &WebUIShellPreTranslate;
    OpenWebUIShell();
  }

  void PostMainMessageLoopRun() override {
    base::g_ardia_pre_translate_message = nullptr;
    CloseWebUIShell();
    MarkExiting();
    KeepAlive().reset();
  }
};

void AddWebUIMainParts(ChromeBrowserMainParts* main_parts) {
  AddProfileDeletionParts(main_parts);
  main_parts->AddParts(std::make_unique<WebUIMainParts>());
}

base::ListValue WebUIRelaunchUrls(const base::CommandLine& command_line,
                             const base::FilePath& cur_dir) {
  base::ListValue urls;
  for (const base::CommandLine::StringType& argument :
       command_line.GetArgs()) {
    GURL url(base::WideToUTF8(argument));
    if (!url.is_valid()) {
      url = url_formatter::FixupRelativeFile(cur_dir,
                                             base::FilePath(argument));
    }
    if (url.is_valid() &&
        webui_window::RelaunchUrlAccepted(url.scheme(), url.spec().size(),
                                          urls.size())) {
      urls.Append(url.spec());
    }
  }
  return urls;
}

bool WebUIRelaunched(const base::CommandLine& command_line,
                     const base::FilePath& cur_dir) {
  ClearExiting();
  OpenWebUIShellWithUrls(WebUIRelaunchUrls(command_line, cur_dir));
  return true;
}

std::wstring LocalAppDataDirectory() {
  const std::wstring from_environment = Environment(L"LOCALAPPDATA");
  if (!from_environment.empty()) {
    return from_environment;
  }
  base::FilePath local;
  if (!base::PathService::Get(base::DIR_LOCAL_APP_DATA, &local)) {
    return std::wstring();
  }
  return local.value();
}

constexpr char kWebUIRelaunchedSwitch[] = "ardia-webui-relaunched";

std::wstring WebUIAppData() {
  return WebUIAppDataDirectory(Environment(L"ARDIA_DATA_DIR"),
                               LocalAppDataDirectory());
}

void RefuseReactNativeFolders(const std::wstring& app_data,
                              const std::wstring& user_data) {
  const std::wstring clash = ReactNativeFolderClash({app_data, user_data});
  if (clash.empty()) {
    return;
  }
  LOG(ERROR) << "Ardia engine: " << base::WideToUTF8(clash)
             << "; the WebUI shell is not starting";
  base::Process::TerminateCurrentProcessImmediately(1);
}

void RefuseShellModeDisagreement(bool webui) {
  const bool early = IsWebUIShellSelectedForUserDataDirectory();
  const bool reparsed = WebUIShellRequested(
      base::CommandLine::FromString(::GetCommandLineW()));
  if (webui == early && reparsed == early) {
    return;
  }
  LOG(ERROR) << "Ardia engine: install_static read the shell mode as "
             << (early ? "webui" : "rnw") << " and Chromium as "
             << (webui ? "webui" : "rnw") << "; not starting";
  base::Process::TerminateCurrentProcessImmediately(1);
}

void RelaunchIntoWebUIProfile() {
  const std::wstring app_data = WebUIAppData();
  const std::wstring user_data = WebUIUserDataDirectory(app_data);
  if (user_data.empty()) {
    base::Process::TerminateCurrentProcessImmediately(1);
  }
  RefuseReactNativeFolders(app_data, user_data);
  if (SameFolder(user_data, ChromiumUserDataDir())) {
    return;
  }
  base::CommandLine relaunch = base::CommandLine::FromString(::GetCommandLineW());
  base::FilePath program;
  if (!base::PathService::Get(base::FILE_EXE, &program)) {
    base::Process::TerminateCurrentProcessImmediately(1);
  }
  relaunch.SetProgram(program);
  if (relaunch.HasSwitch(kWebUIRelaunchedSwitch)) {
    LOG(ERROR) << "Ardia engine: the WebUI shell's profile folder was not "
                  "taken after a relaunch; not starting";
    base::Process::TerminateCurrentProcessImmediately(1);
  }
  relaunch.RemoveSwitch(switches::kUserDataDir);
  relaunch.AppendSwitchNative(switches::kUserDataDir, user_data);
  relaunch.AppendSwitch(kWebUIRelaunchedSwitch);
  base::LaunchOptions options;
  options.grant_foreground_privilege = true;
  const base::Process child = base::LaunchProcess(relaunch, options);
  base::Process::TerminateCurrentProcessImmediately(child.IsValid() ? 0 : 1);
}

void InstallWinAgentHooks() {
  ardia::InstallCliTabInterceptors();
  ardia::InstallCliVisibleTabs();
  g_ardia_will_create_subresource_url_loader_factory =
      &ardia::MaybeProxyLeanURLLoaderFactory;
  static auto* previous_prompt = g_ardia_create_permission_prompt;
  g_ardia_create_permission_prompt = [](content::WebContents* contents,
                                        permissions::PermissionPrompt::Delegate* delegate,
                                        bool* default_handling)
      -> std::unique_ptr<permissions::PermissionPrompt> {
    if (auto agent = ardia::MaybeCreateAgentPermissionPrompt(contents, delegate)) {
      *default_handling = false;
      return agent;
    }
    if (previous_prompt) {
      return previous_prompt(contents, delegate, default_handling);
    }
    *default_handling = true;
    return nullptr;
  };
}

void BeforeWebUIChromeMain(base::CommandLine* command_line) {
  command_line->RemoveSwitch(kWebUIRelaunchedSwitch);
  const std::wstring app_data = WebUIAppData();
  const std::wstring user_data = WebUIUserDataDirectory(app_data);
  if (user_data.empty() || !SameFolder(user_data, ChromiumUserDataDir())) {
    LOG(ERROR) << "Ardia engine: the WebUI shell has no profile folder of its "
                  "own; not starting";
    base::Process::TerminateCurrentProcessImmediately(1);
  }
  RefuseReactNativeFolders(app_data, user_data);
  SetAppDataDirectory(app_data);
  base::CreateDirectory(base::FilePath(app_data));
  RefuseReactNativeFolders(app_data, user_data);
  GuardBrowserLaunch(user_data, command_line);
  command_line->RemoveSwitch(switches::kUserDataDir);
  command_line->AppendSwitchNative(switches::kUserDataDir, user_data);
  command_line->RemoveSwitch(ardiacore::kDataDirSwitch);
  command_line->AppendSwitchNative(ardiacore::kDataDirSwitch, app_data);
  command_line->AppendSwitch(switches::kNoStartupWindow);
  command_line->AppendSwitch(switches::kNoFirstRun);
  command_line->AppendSwitch(switches::kNoDefaultBrowserCheck);
  command_line->AppendSwitch(switches::kHideCrashRestoreBubble);
  AddFeatures(command_line, switches::kDisableFeatures,
              "CalculateNativeWinOcclusion");
  AddDefaultDisabledFeatures(command_line,
                             ardia_win::launch_features::kFrozenTabMemoryPoll);
  AddDiskCacheSizeSwitch(command_line);
  if (!command_line->HasSwitch("energy-saver-fps-limit")) {
    command_line->AppendSwitchASCII("energy-saver-fps-limit", "9001");
  }
  AddFeatures(command_line, switches::kEnableFeatures,
              ardia_win::launch_features::kV8HighPriorityThreads);
  AddDefaultEnabledFeatures(command_line,
                            ardia_win::launch_features::kCanvas2dDeferredFlush);
  ardia::desktop_memory::Apply(command_line, AddDefaultDisabledFeatures);
  if (IsBackgroundLaunch()) {
    command_line->AppendSwitch(ardiacore::kBackgroundSwitch);
    command_line->AppendSwitch(switches::kMuteAudio);
  }
  g_ardia_win_add_main_parts = &AddWebUIMainParts;
  g_ardia_win_relaunched = &WebUIRelaunched;
  InstallWebUIShellHooks();
  InstallWinAgentHooks();
}

bool KeepsWindowWithoutTabs(const BrowserWindowInterface* browser) {
  return Host::Get()->Keeps(browser);
}

bool Relaunched(const base::CommandLine& command_line,
                const base::FilePath& cur_dir) {
  ClearExiting();
  base::ListValue urls;
  for (const base::CommandLine::StringType& argument :
       command_line.GetArgs()) {
    GURL url(base::WideToUTF8(argument));
    if (!url.is_valid()) {
      url = url_formatter::FixupRelativeFile(cur_dir,
                                             base::FilePath(argument));
    }
    if (url.is_valid() && (url.SchemeIsHTTPOrHTTPS() || url.SchemeIsFile())) {
      urls.Append(url.spec());
    }
  }
  base::DictValue payload;
  payload.Set("urls", std::move(urls));
  payload.Set("private", command_line.HasSwitch("incognito"));
  payload.Set("newWindow", command_line.HasSwitch("new-window"));
  Emit("relaunch", std::move(payload));
  return true;
}

}

bool IsBackgroundLaunch() {
  const auto* command_line = base::CommandLine::ForCurrentProcess();
  return Set(Environment(L"ARDIA_BACKGROUND")) ||
         command_line->HasSwitch(ardiacore::kBackgroundSwitch) ||
         command_line->HasSwitch("background");
}

void NoteForTest(const std::string& line) {
  if (ardiacore::TestInstance()) {
    WriteLaunchLog(line);
  }
}

void BeforeChromeMain() {
  base::CommandLine* command_line = base::CommandLine::ForCurrentProcess();
  if (!BrowserProcess(*command_line)) {
    return;
  }
  command_line->RemoveSwitch(switches::kProcessType);
  const bool webui = WebUIShellRequested(*command_line);
  RefuseShellModeDisagreement(webui);
  if (webui) {
    RelaunchIntoWebUIProfile();
  }
  DecideTestGate(command_line);
  if (webui) {
    BeforeWebUIChromeMain(command_line);
    return;
  }
  if (command_line->HasSwitch(kHeadlessSwitch) ||
      !install_static::ReactNativeAppLibraryBesideExe()) {
    return;
  }
  std::wstring data_dir = Environment(L"ARDIA_DATA_DIR");
  while (!data_dir.empty() &&
         (data_dir.back() == L'\\' || data_dir.back() == L'/')) {
    data_dir.pop_back();
  }
  GuardBrowserLaunch(
      data_dir.empty() ? ChromiumUserDataDir() : data_dir + L"\\Chromium",
      command_line);
  AddLaunchSwitches(command_line);
  ardia_win::AskBeforeDiscards();
  g_ardia_win_hosts_normal_windows = true;
  g_ardia_win_frame_view = &CreateHostedFrameView;
  g_ardia_win_add_main_parts = &AddMainParts;
  g_ardia_win_relaunched = &Relaunched;
  g_ardia_linux_page_host_binder = &PageLinks::RegisterHostBinder;
  g_ardia_keeps_window_without_tabs = &KeepsWindowWithoutTabs;
  InstallWinAgentHooks();
}

void AfterChromeMain(int exit_code) {
  if (!g_ardia_win_add_main_parts) {
    return;
  }
  base::Process::TerminateCurrentProcessImmediately(
      exit_code != 0 ? exit_code : RequestedExitCode());
}

const char* TestGateDecision() {
  return TheGate().refusal.c_str();
}

bool KeepAliveActive() {
  return KeepAlive() != nullptr;
}

namespace {

constexpr base::TimeDelta kQuitCheckEvery =
    base::Milliseconds(ardia::desktop::kCommittedQuitStallCheckMs);

base::CallbackListSubscription& ClosingAllBrowsersWatch() {
  static base::NoDestructor<base::CallbackListSubscription> watch;
  return *watch;
}

base::RepeatingTimer& QuitStillGoingWatch() {
  static base::NoDestructor<base::RepeatingTimer> timer;
  return *timer;
}

bool& QuitPending() {
  static bool pending = false;
  return pending;
}

ardia::desktop::CommittedQuitStall& QuitStall() {
  static ardia::desktop::CommittedQuitStall stall;
  return stall;
}

std::unique_ptr<ardia::desktop::CommittedQuitWatch>& QuitWatch() {
  static base::NoDestructor<std::unique_ptr<ardia::desktop::CommittedQuitWatch>>
      watch;
  return *watch;
}

constexpr bool kWindowsAsksAboutDownloadsItself = false;

base::TimeTicks& QuitStallChecked() {
  static base::TimeTicks checked;
  return checked;
}

void QuitWasCancelled() {
  if (!QuitPending()) {
    return;
  }
  QuitPending() = false;
  QuitStillGoingWatch().Stop();
  QuitStall().Stop();
  QuitWatch().reset();
  if (!KeepAlive()) {
    KeepAlive() = std::make_unique<ScopedKeepAlive>(
        KeepAliveOrigin::APP_CONTROLLER, KeepAliveRestartOption::DISABLED);
  }
  base::DictValue cancelled;
  cancelled.Set("event", "quitCancelled");
  Emit("bridge", std::move(cancelled));
}

void OnClosingAllBrowsersChanged(bool closing) {
  if (!closing) {
    QuitWasCancelled();
  }
}

void CheckQuitStillGoing() {
  if (!browser_shutdown::IsTryingToQuit()) {
    QuitWasCancelled();
    return;
  }
  const base::TimeTicks now = base::TimeTicks::Now();
  const int64_t elapsed_ms =
      (now - std::exchange(QuitStallChecked(), now)).InMilliseconds();
  if (!QuitWatch() ||
      !QuitStall().Advance(elapsed_ms,
                           QuitWatch()->Read(kWindowsAsksAboutDownloadsItself))) {
    return;
  }
  QuitWatch().reset();
  LOG(ERROR) << "Ardia: the committed quit made no progress for "
             << ardia::desktop::kCommittedQuitStallLimitMs
             << " ms with no dialog waiting; closing without unload handlers";
  chrome::ExitIgnoreUnloadHandlers();
}

void WatchQuitCancelled() {
  static bool subscribed = false;
  if (!subscribed) {
    subscribed = true;
    ClosingAllBrowsersWatch() = chrome::AddClosingAllBrowsersCallback(
        base::BindRepeating(&OnClosingAllBrowsersChanged));
  }
  QuitPending() = true;
  QuitStallChecked() = base::TimeTicks::Now();
  QuitWatch() = std::make_unique<ardia::desktop::CommittedQuitWatch>();
  QuitStall().Commit(QuitWatch()->Read(kWindowsAsksAboutDownloadsItself));
  QuitStillGoingWatch().Start(FROM_HERE, kQuitCheckEvery,
                              base::BindRepeating(&CheckQuitStillGoing));
}

}

void QuitApp() {
  MarkExiting();
  MarkStartSettled();
  WatchQuitCancelled();
  KeepAlive().reset();
  ChromeDevToolsManagerDelegate::AllowBrowserToClose();
  chrome::CloseAllBrowsersAndQuit();
}

void QuitAppWithExitCode(int exit_code) {
  RequestedExitCode() = exit_code;
  QuitApp();
}

}
