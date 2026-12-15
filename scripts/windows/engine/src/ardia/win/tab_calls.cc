#include "ardia/win/tab_calls.h"

#include <cmath>
#include <cstddef>
#include <cstdint>
#include <map>
#include <memory>
#include <optional>
#include <string_view>
#include <utility>

#include "ardia/core/ac_launch_switches.h"
#include "ardia/desktop/ac_desktop_media_policy.h"
#include "ardia/desktop/ac_desktop_tab_calls.h"
#include "ardia/linux/ac_linux_extensions.h"
#include "ardia/win/ac_calls.h"
#include "ardia/win/autoplay.h"
#include "ardia/win/external_apps.h"
#include "ardia/win/kept_pages.h"
#include "ardia/win/page_links.h"
#include "ardia/win/tab_events.h"
#include "ardia/win/webui/webui_host_internal.h"
#include "base/containers/span.h"
#include "base/barrier_callback.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/metrics/user_metrics.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "base/time/time.h"
#include "chrome/app/chrome_command_ids.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/content_settings/host_content_settings_map_factory.h"
#include "chrome/browser/devtools/devtools_toggle_action.h"
#include "chrome/browser/devtools/devtools_window.h"
#include "chrome/browser/ardia/ac_devtools_call_shared.h"
#include "chrome/browser/ardia/ac_page_commands.h"
#include "chrome/browser/ardia/ac_tab_info_shared.h"
#include "chrome/browser/performance_manager/policies/cannot_discard_reason.h"
#include "chrome/browser/performance_manager/policies/discard_eligibility_policy.h"
#include "chrome/browser/performance_manager/policies/page_discarding_helper.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/resource_coordinator/lifecycle_unit_state.mojom.h"
#include "chrome/browser/resource_coordinator/tab_lifecycle_unit_external.h"
#include "chrome/browser/ui/browser_commands.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/tab_contents/core_tab_helper.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/common/content_restriction.h"
#include "chrome/common/pref_names.h"
#include "components/blocked_content/popup_blocker_tab_helper.h"
#include "components/performance_manager/public/decorators/page_live_state_decorator.h"
#include "components/performance_manager/public/graph/graph.h"
#include "components/performance_manager/public/graph/page_node.h"
#include "components/performance_manager/public/performance_manager.h"
#include "components/content_settings/core/browser/host_content_settings_map.h"
#include "components/find_in_page/find_tab_helper.h"
#include "components/find_in_page/find_types.h"
#include "components/policy/core/common/policy_pref_names.h"
#include "components/prefs/pref_service.h"
#include "components/web_modal/web_contents_modal_dialog_manager.h"
#include "components/zoom/page_zoom.h"
#include "content/public/browser/devtools_agent_host.h"
#include "content/public/browser/devtools_agent_host_client.h"
#include "content/public/browser/media_session.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_user_data.h"
#include "content/public/common/page_zoom.h"
#include "content/public/common/url_utils.h"
#include "pdf/buildflags.h"
#include "printing/buildflags/buildflags.h"
#include "ui/base/window_open_disposition.h"
#include "url/gurl.h"
#include "url/origin.h"
#include "url/scheme_host_port.h"
#if BUILDFLAG(ENABLE_PDF)
#include "chrome/browser/pdf/pdf_extension_util.h"
#include "pdf/pdf_features.h"
#endif
#if BUILDFLAG(ENABLE_PRINTING)
#include "chrome/browser/printing/print_view_manager_common.h"
#endif
#if BUILDFLAG(ENABLE_PRINT_PREVIEW)
#include "chrome/browser/printing/print_preview_dialog_controller.h"
#endif

namespace ardia_win {

namespace {

constexpr size_t kMaxEvaluationResultBytes = 4 * 1024 * 1024;
constexpr base::TimeDelta kClickAnswerDeadline = base::Seconds(10);

constexpr char kEvaluationStart[] =
    "new Promise((resolve) => {(function(post){'use strict';\n";

constexpr char kEvaluationEnd[] =
    "\n})((kind, json) => {if (kind === 'result') "
    "resolve(typeof json === 'string' ? json : 'null');});})";

using ardia::CallDevTools;
using ardia::ExecuteChromeCommand;

base::DictValue Ok() {
  base::DictValue result;
  result.Set("ok", true);
  return result;
}

std::string Text(const base::DictValue& args, std::string_view key) {
  const std::string* value = args.FindString(key);
  return value ? *value : std::string();
}

int Integer(const base::DictValue& args, std::string_view key) {
  return static_cast<int>(args.FindDouble(key).value_or(0));
}

void Ignore(std::optional<base::DictValue> result,
            std::optional<std::string> error) {}

void RunInPage(content::WebContents* contents, std::string code) {
  base::DictValue params;
  params.Set("expression", std::move(code));
  CallDevTools(contents, "Runtime.evaluate", std::move(params), std::nullopt,
               base::BindOnce(&Ignore));
}

void ThawHiddenPage(content::WebContents* contents) {
  TabEvents* events = TabEvents::FromWebContents(contents);
  if (events && !events->frozen() &&
      contents->GetVisibility() != content::Visibility::VISIBLE) {
    contents->SetPageFrozen(false);
  }
}

int PageCommandNamed(const std::string& name) {
  if (name == "savePage") {
    return IDC_SAVE_PAGE;
  }
#if BUILDFLAG(ENABLE_PRINTING)
  if (name == "systemPrint") {
    return IDC_BASIC_PRINT;
  }
#endif
  if (name == "caretBrowsing") {
    return IDC_CARET_BROWSING_TOGGLE;
  }
  return 0;
}

std::string SiteOrigin(const GURL& url) {
  if (!url.is_valid()) {
    return std::string();
  }
  const url::Origin origin = url::Origin::Create(url);
  const url::SchemeHostPort& tuple =
      origin.GetTupleOrPrecursorTupleIfOpaque();
  return tuple.IsValid() ? tuple.Serialize() : std::string();
}

Reply DictReplyFor(ardia::desktop::DesktopTabCallReply callback) {
  return base::BindOnce(
      [](ardia::desktop::DesktopTabCallReply done, base::DictValue result) {
        std::move(done).Run(base::Value(std::move(result)));
      },
      std::move(callback));
}

void ExecuteJavaScript(content::WebContents* contents,
                       const base::DictValue& args,
                       Reply reply) {
  RunInPage(contents, Text(args, "code"));
  std::move(reply).Run(Ok());
}

void EvaluatedJson(
    base::OnceCallback<void(std::optional<std::string>)> done,
    std::optional<base::DictValue> result,
    std::optional<std::string>) {
  const base::DictValue* value =
      result && !result->FindDict("exceptionDetails")
          ? result->FindDict("result")
          : nullptr;
  const std::string* json = value ? value->FindString("value") : nullptr;
  std::optional<std::string> answer;
  if (json && json->size() <= kMaxEvaluationResultBytes) {
    answer = *json;
  }
  std::move(done).Run(std::move(answer));
}

void EvaluateScript(
    content::WebContents* contents,
    std::string code,
    bool user_gesture,
    base::OnceCallback<void(std::optional<std::string>)> done) {
  ThawHiddenPage(contents);
  base::DictValue params;
  params.Set("expression", kEvaluationStart + code + kEvaluationEnd);
  params.Set("awaitPromise", true);
  params.Set("returnByValue", true);
  if (user_gesture && ardiacore::TestInstance()) {
    params.Set("userGesture", true);
  }
  CallDevTools(contents, "Runtime.evaluate", std::move(params), std::nullopt,
               base::BindOnce(&EvaluatedJson, std::move(done)));
}

void Print(content::WebContents* contents,
           const base::DictValue& args,
           Reply reply) {
  ExecuteChromeCommand(contents, IDC_PRINT);
  std::move(reply).Run(Ok());
}

void RunNamedPageCommand(content::WebContents* contents,
                         const base::DictValue& args,
                         Reply reply) {
  if (const int command = PageCommandNamed(Text(args, "name"))) {
    ExecuteChromeCommand(contents, command);
  }
  std::move(reply).Run(Ok());
}

void MediaCommand(content::WebContents* contents,
                  const base::DictValue& args,
                  Reply reply) {
  ThawHiddenPage(contents);
  const std::string action = Text(args, "action");
  const std::optional<double> seconds = args.FindDouble("seconds");
  if (ardia::desktop::TryHandleDesktopMediaCommand(contents, action, seconds)) {
    std::move(reply).Run(Ok());
    return;
  }
  if (action == "rate") {
    ardia::desktop::RunDesktopMediaCommand(contents, action, seconds);
    std::move(reply).Run(Ok());
    return;
  }
  base::DictValue command;
  command.Set("action", action);
  command.Set("seconds", seconds && std::isfinite(*seconds) ? *seconds : 0.0);
  if (std::optional<std::string> json = base::WriteJson(command)) {
    RunMediaCommand(contents, ardia::desktop_media::MediaCommandScript(*json));
  }
  std::move(reply).Run(Ok());
}

void SiteDataCleared(void* context, const char* json) {
  std::unique_ptr<Reply> reply(static_cast<Reply*>(context));
  std::optional<base::DictValue> result = base::JSONReader::ReadDict(
      json && *json ? json : "{}", base::JSON_PARSE_RFC);
  std::move(*reply).Run(result ? std::move(*result) : Error("bad reply"));
}

void ClearSiteData(content::WebContents* contents,
                   const base::DictValue& args,
                   Reply reply) {
  const std::string origin = SiteOrigin(contents->GetVisibleURL());
  if (origin.empty()) {
    base::DictValue result;
    result.Set("cookies", false);
    result.Set("storage", false);
    std::move(reply).Run(std::move(result));
    return;
  }
  ac_engine_call_t call = FindEngineCall("ac_site_data_clear");
  if (!call) {
    std::move(reply).Run(Error("unknown call"));
    return;
  }
  Profile* profile =
      Profile::FromBrowserContext(contents->GetBrowserContext());
  base::DictValue call_args;
  call_args.Set("origin", origin);
  if (profile->IsOffTheRecord()) {
    call_args.Set("offTheRecord", true);
  }
  const std::string directory =
      base::WideToUTF8(profile->GetOriginalProfile()->GetPath().value());
  const std::string json = base::WriteJson(call_args).value_or("{}");
  call(directory.c_str(), json.c_str(), &SiteDataCleared,
       new Reply(std::move(reply)));
}

void CookiesRead(Reply reply,
                 std::optional<base::DictValue> result,
                 std::optional<std::string> error) {
  base::ListValue cookies;
  if (result) {
    if (base::ListValue* found = result->FindList("cookies")) {
      cookies = std::move(*found);
    }
  }
  base::DictValue answer;
  answer.Set("cookies", std::move(cookies));
  std::move(reply).Run(std::move(answer));
}

void PageCookies(content::WebContents* contents,
                 const base::DictValue& args,
                 Reply reply) {
  const base::ListValue* urls = args.FindList("urls");
  if (!urls || urls->empty()) {
    CookiesRead(std::move(reply), std::nullopt, std::nullopt);
    return;
  }
  base::DictValue params;
  params.Set("urls", urls->Clone());
  CallDevTools(contents, "Network.getCookies", std::move(params),
               base::Seconds(1),
               base::BindOnce(&CookiesRead, std::move(reply)));
}

void Discard(content::WebContents* contents,
             const base::DictValue& args,
             Reply reply) {
  const char* outcome = "refused";
  if (args.FindBool("unload").value_or(false)) {
    outcome = "unsupported";
  } else if (contents->WasDiscarded()) {
    outcome = "already";
  } else {
    auto* unit =
        resource_coordinator::TabLifecycleUnitExternal::FromWebContents(
            contents);
    if (unit &&
        unit->DiscardTab(::mojom::LifecycleUnitDiscardReason::EXTERNAL) &&
        contents->WasDiscarded()) {
      outcome = "discarded";
    }
  }
  base::DictValue result;
  result.Set("outcome", outcome);
  std::move(reply).Run(std::move(result));
}

class TestDevToolsClient
    : public content::DevToolsAgentHostClient,
      public content::WebContentsUserData<TestDevToolsClient> {
 public:
  ~TestDevToolsClient() override { Detach(); }

  bool Attach() {
    if (host_) {
      return true;
    }
    host_ = content::DevToolsAgentHost::GetOrCreateFor(&GetWebContents());
    if (!host_ || !host_->AttachClient(this)) {
      host_ = nullptr;
      return false;
    }
    return true;
  }

  void Detach() {
    if (scoped_refptr<content::DevToolsAgentHost> host = std::move(host_)) {
      host->DetachClient(this);
    }
  }

  void DispatchProtocolMessage(content::DevToolsAgentHost* agent_host,
                               base::span<const uint8_t> message) override {}
  void AgentHostClosed(content::DevToolsAgentHost* agent_host) override {
    host_ = nullptr;
  }

 private:
  friend class content::WebContentsUserData<TestDevToolsClient>;

  explicit TestDevToolsClient(content::WebContents* contents)
      : content::WebContentsUserData<TestDevToolsClient>(*contents) {}

  scoped_refptr<content::DevToolsAgentHost> host_;
  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

WEB_CONTENTS_USER_DATA_KEY_IMPL(TestDevToolsClient);

void TestClientForTest(content::WebContents* contents,
                       const base::DictValue& args,
                       Reply reply) {
  if (!ardiacore::TestInstance()) {
    std::move(reply).Run(Error("testClient is for test instances"));
    return;
  }
  TestDevToolsClient::CreateForWebContents(contents);
  TestDevToolsClient* client = TestDevToolsClient::FromWebContents(contents);
  if (args.FindBool("attach").value_or(false)) {
    std::move(reply).Run(client->Attach() ? Ok()
                                          : Error("can't attach to the tab"));
    return;
  }
  client->Detach();
  std::move(reply).Run(Ok());
}

const char* EligibilityName(
    performance_manager::policies::CanDiscardResult result) {
  switch (result) {
    case performance_manager::policies::CanDiscardResult::kEligible:
      return "eligible";
    case performance_manager::policies::CanDiscardResult::kProtected:
      return "protected";
    case performance_manager::policies::CanDiscardResult::kDisallowed:
      return "disallowed";
  }
  return "unknown";
}

void DiscardEligibilityForTest(content::WebContents* contents,
                               const base::DictValue& args,
                               Reply reply) {
  namespace policies = performance_manager::policies;
  using performance_manager::PerformanceManager;
  if (!ardiacore::TestInstance()) {
    std::move(reply).Run(
        Error("discardEligibilityForTest is for test instances"));
    return;
  }
  base::WeakPtr<performance_manager::PageNode> page =
      PerformanceManager::IsAvailable()
          ? PerformanceManager::GetPrimaryPageNodeForWebContents(contents)
          : nullptr;
  auto* eligibility =
      page ? policies::DiscardEligibilityPolicy::GetFromGraph(page->GetGraph())
           : nullptr;
  if (!eligibility) {
    std::move(reply).Run(Error("no discard eligibility for the page"));
    return;
  }
  using DiscardReason = policies::DiscardEligibilityPolicy::DiscardReason;
  const std::string reason_name = Text(args, "reason");
  const DiscardReason reason =
      reason_name == "urgent"   ? DiscardReason::URGENT
      : reason_name == "frozen" ? DiscardReason::FROZEN_WITH_GROWING_MEMORY
                                : DiscardReason::PROACTIVE;
  auto* const host = policies::g_ardia_keeps_page;
  if (args.FindBool("withoutHost").value_or(false)) {
    policies::g_ardia_keeps_page = nullptr;
  }
  std::vector<policies::CannotDiscardReason> reasons;
  const policies::CanDiscardResult result =
      eligibility->CanDiscardWithCustomRecentVisibilityWindow(
          page.get(), reason, base::TimeDelta(), &reasons);
  policies::g_ardia_keeps_page = host;
  base::ListValue chromium;
  for (policies::CannotDiscardReason each : reasons) {
    chromium.Append(static_cast<int>(each));
  }
  base::ListValue kept;
  for (int code : KeptBy(page.get())) {
    kept.Append(code);
  }
  base::DictValue answer;
  answer.Set("result", EligibilityName(result));
  answer.Set("reasons", std::move(chromium));
  answer.Set("keptBy", std::move(kept));
  std::move(reply).Run(std::move(answer));
}

void ClickForTest(content::WebContents* contents,
                  const base::DictValue& args,
                  Reply reply) {
  if (!ardiacore::TestInstance()) {
    std::move(reply).Run(Error("clickForTest is for test instances"));
    return;
  }
  const double x = args.FindDouble("x").value_or(0);
  const double y = args.FindDouble("y").value_or(0);
  const int modifiers = Integer(args, "modifiers");
  double* dispatched_at = new double(0);
  const auto answered = base::BarrierCallback<std::optional<std::string>>(
      3, base::BindOnce(
             [](Reply reply, const double* dispatched_at,
                std::vector<std::optional<std::string>> errors) {
               for (const std::optional<std::string>& error : errors) {
                 if (error) {
                   std::move(reply).Run(Error(*error));
                   return;
                 }
               }
               base::DictValue answer = Ok();
               answer.Set("dispatchedAt", *dispatched_at);
               std::move(reply).Run(std::move(answer));
             },
             std::move(reply), base::Owned(dispatched_at)));
  for (const char* type : {"mouseMoved", "mousePressed", "mouseReleased"}) {
    if (std::string_view(type) == "mousePressed") {
      *dispatched_at = base::Time::Now().InMillisecondsFSinceUnixEpoch();
    }
    base::DictValue params;
    params.Set("type", type);
    params.Set("x", x);
    params.Set("y", y);
    params.Set("modifiers", modifiers);
    if (std::string_view(type) != "mouseMoved") {
      params.Set("button", "left");
      params.Set("clickCount", 1);
    }
    CallDevTools(contents, "Input.dispatchMouseEvent", std::move(params),
                 kClickAnswerDeadline,
                 base::BindOnce(
                     [](std::string_view type,
                        base::RepeatingCallback<void(std::optional<std::string>)>
                            done,
                        std::optional<base::DictValue> result,
                        std::optional<std::string> error) {
                       done.Run(
                           error ? std::optional<std::string>(
                                       std::string(type) + ": " + *error)
                                 : std::nullopt);
                     },
                     std::string_view(type), answered));
  }
}

void ReattachLinksForTest(content::WebContents* contents,
                          const base::DictValue& args,
                          Reply reply) {
  if (!ardiacore::TestInstance()) {
    std::move(reply).Run(Error("reattachLinksForTest is for test instances"));
    return;
  }
  PageLinks* links = PageLinks::FromWebContents(contents);
  if (!links) {
    std::move(reply).Run(Error("the tab has no link script"));
    return;
  }
  links->ReattachForTest();
  std::move(reply).Run(Ok());
}

void TouchForTest(content::WebContents* contents,
                  const base::DictValue& args,
                  Reply reply) {
  if (!ardiacore::TestInstance()) {
    std::move(reply).Run(Error("touchForTest is for test instances"));
    return;
  }
  base::DictValue point;
  point.Set("x", args.FindDouble("x").value_or(0));
  point.Set("y", args.FindDouble("y").value_or(0));
  base::ListValue down;
  down.Append(std::move(point));
  base::DictValue start;
  start.Set("type", "touchStart");
  start.Set("touchPoints", std::move(down));
  CallDevTools(contents, "Input.dispatchTouchEvent", std::move(start),
               std::nullopt, base::BindOnce(&Ignore));
  base::DictValue end;
  end.Set("type", "touchEnd");
  end.Set("touchPoints", base::ListValue());
  CallDevTools(contents, "Input.dispatchTouchEvent", std::move(end),
               std::nullopt, base::BindOnce(&Ignore));
  base::DictValue last;
  last.Set("expression", "0");
  CallDevTools(contents, "Runtime.evaluate", std::move(last), std::nullopt,
               base::BindOnce(
                   [](Reply reply, std::optional<base::DictValue> result,
                      std::optional<std::string> error) {
                     std::move(reply).Run(error ? Error(*error) : Ok());
                   },
                   std::move(reply)));
}

void MediaSessionActionForTest(content::WebContents* contents,
                               const base::DictValue& args,
                               Reply reply) {
  if (!ardiacore::TestInstance()) {
    std::move(reply).Run(Error("mediaSessionActionForTest is for test instances"));
    return;
  }
  const std::string action = Text(args, "action");
  if (action != "play" && action != "pause") {
    std::move(reply).Run(Error("the action is play or pause"));
    return;
  }
  content::MediaSession::Get(contents)->DidReceiveAction(
      action == "play" ? media_session::mojom::MediaSessionAction::kPlay
                       : media_session::mojom::MediaSessionAction::kPause);
  std::move(reply).Run(Ok());
}

void InsertTextForTest(content::WebContents* contents,
                       const base::DictValue& args,
                       Reply reply) {
  if (!ardiacore::TestInstance()) {
    std::move(reply).Run(Error("insertText is for test instances"));
    return;
  }
  base::DictValue params;
  params.Set("text", Text(args, "text"));
  CallDevTools(contents, "Input.insertText", std::move(params), std::nullopt,
               base::BindOnce(
                   [](Reply reply, std::optional<base::DictValue> result,
                      std::optional<std::string> error) {
                     std::move(reply).Run(error ? Error(*error) : Ok());
                   },
                   std::move(reply)));
}

void SetFrozen(content::WebContents* contents,
               const base::DictValue& args,
               Reply reply) {
  const bool frozen = args.FindBool("frozen").value_or(false);
  TabEvents* events = TabEvents::FromWebContents(contents);
  if (events &&
      !(frozen && contents->GetVisibility() == content::Visibility::VISIBLE)) {
    events->set_frozen(frozen);
    contents->SetPageFrozen(frozen);
  }
  std::move(reply).Run(Ok());
}

void ResolveUnresponsive(content::WebContents* contents,
                         const base::DictValue& args,
                         Reply reply) {
  if (TabEvents* events = TabEvents::FromWebContents(contents)) {
    events->ResolveUnresponsive(args.FindBool("terminate").value_or(false));
  }
  std::move(reply).Run(Ok());
}

void ExternalAppAliveCall(content::WebContents* contents,
                          const base::DictValue& args,
                          Reply reply) {
  base::DictValue answer;
  answer.Set("alive", ExternalAppAlive(contents, Text(args, "id")));
  std::move(reply).Run(std::move(answer));
}

void ExternalAppForgetCall(content::WebContents* contents,
                           const base::DictValue& args,
                           Reply reply) {
  ForgetExternalApp(contents, Text(args, "id"));
  std::move(reply).Run(Ok());
}

void ExecuteExtensionActionCall(content::WebContents* contents,
                                const base::DictValue& args,
                                bool wrap_result,
                                const ExtensionBrowserHook& on_extension_browser,
                                ardia::desktop::DesktopTabCallReply reply) {
  base::ListValue values;
  values.Append(Text(args, "extensionId"));
  const std::string shown = webui::ExecuteExtensionAction(contents, &values);
  if (shown.empty()) {
    std::move(reply).Run(base::Value(Error(
        wrap_result ? "an extension id is required"
                    : "executeExtensionAction requires an extension id")));
    return;
  }
  if (on_extension_browser) {
    on_extension_browser.Run(contents);
  }
  if (wrap_result) {
    base::DictValue answer;
    answer.Set("result", shown);
    std::move(reply).Run(base::Value(std::move(answer)));
    return;
  }
  std::move(reply).Run(base::Value(shown));
}

void ActionStatesCall(content::WebContents* contents,
                      const base::DictValue& args,
                      bool wrap_result,
                      ardia::desktop::DesktopTabCallReply reply) {
  const base::ListValue* ids = args.FindList("ids");
  std::optional<base::DictValue> states =
      ids ? webui::ExtensionActionStatesOf(contents, *ids) : std::nullopt;
  if (!states) {
    std::move(reply).Run(base::Value(Error(
        wrap_result ? "at most 64 valid extension ids are required"
                    : "actionStates requires at most 64 extension ids")));
    return;
  }
  if (wrap_result) {
    base::DictValue answer;
    answer.Set("result", std::move(*states));
    std::move(reply).Run(base::Value(std::move(answer)));
    return;
  }
  std::move(reply).Run(base::Value(std::move(*states)));
}

void SidePanelUrlCall(content::WebContents* contents,
                      const base::DictValue& args,
                      bool wrap_result,
                      const ExtensionBrowserHook& on_extension_browser,
                      ardia::desktop::DesktopTabCallReply reply) {
  const std::string extension_id = Text(args, "extensionId");
  if (!wrap_result && !ardia::linux_extensions::ValidExtensionId(extension_id)) {
    std::move(reply).Run(
        base::Value(Error("sidePanelUrl requires an extension id")));
    return;
  }
  const std::string url = webui::ExtensionSidePanelUrl(contents, extension_id);
  if (!url.empty() && on_extension_browser) {
    on_extension_browser.Run(contents);
  }
  if (wrap_result) {
    base::DictValue answer;
    answer.Set("result", url.empty() ? base::Value() : base::Value(url));
    std::move(reply).Run(base::Value(std::move(answer)));
    return;
  }
  std::move(reply).Run(url.empty() ? base::Value() : base::Value(url));
}

ardia::desktop::DesktopTabCallHooks BuildTabCallHooks(
    bool wrap_extension_results,
    ExtensionBrowserHook on_extension_browser) {
  ardia::desktop::DesktopTabCallHooks hooks;
  hooks.evaluate = base::BindRepeating(&EvaluateScript);
  hooks.execute_javascript = base::BindRepeating(
      [](content::WebContents* tab, const base::DictValue& call_args,
         ardia::desktop::DesktopTabCallReply callback) {
        ExecuteJavaScript(tab, call_args, DictReplyFor(std::move(callback)));
      });
  hooks.set_frozen = base::BindRepeating(
      [](content::WebContents* tab, const base::DictValue& call_args,
         ardia::desktop::DesktopTabCallReply callback) {
        SetFrozen(tab, call_args, DictReplyFor(std::move(callback)));
      });
  hooks.discard = base::BindRepeating(
      [](content::WebContents* tab, const base::DictValue& call_args,
         ardia::desktop::DesktopTabCallReply callback) {
        Discard(tab, call_args, DictReplyFor(std::move(callback)));
      });
  hooks.media_command = base::BindRepeating(
      [](content::WebContents* tab, const base::DictValue& call_args,
         ardia::desktop::DesktopTabCallReply callback) {
        MediaCommand(tab, call_args, DictReplyFor(std::move(callback)));
      });
  hooks.execute_extension_action = base::BindRepeating(
      [](bool wrap_result, ExtensionBrowserHook browser_hook,
         content::WebContents* tab, const base::DictValue& call_args,
         ardia::desktop::DesktopTabCallReply callback) {
        ExecuteExtensionActionCall(tab, call_args, wrap_result, browser_hook,
                                   std::move(callback));
      },
      wrap_extension_results, on_extension_browser);
  hooks.action_states = base::BindRepeating(
      [](bool wrap_result, content::WebContents* tab,
         const base::DictValue& call_args,
         ardia::desktop::DesktopTabCallReply callback) {
        ActionStatesCall(tab, call_args, wrap_result, std::move(callback));
      },
      wrap_extension_results);
  hooks.side_panel_url = base::BindRepeating(
      [](bool wrap_result, ExtensionBrowserHook browser_hook,
         content::WebContents* tab, const base::DictValue& call_args,
         ardia::desktop::DesktopTabCallReply callback) {
        SidePanelUrlCall(tab, call_args, wrap_result, browser_hook,
                         std::move(callback));
      },
      wrap_extension_results, std::move(on_extension_browser));
  hooks.kept_awake = base::BindRepeating([](content::WebContents* tab) {
    if (!performance_manager::PerformanceManager::IsAvailable()) {
      return std::vector<int>();
    }
    auto page = performance_manager::PerformanceManager::
        GetPrimaryPageNodeForWebContents(tab);
    return KeptBy(page.get());
  });
  hooks.stop_finding_clear_selection = false;
  hooks.navigation_entries_display_urls = false;
  hooks.short_circuit_kept_awake = true;
  hooks.evaluate_requires_live_frame = false;
  return hooks;
}

using Method = void (*)(content::WebContents* contents,
                        const base::DictValue& args,
                        Reply reply);

struct NamedMethod {
  const char* name;
  Method method;
};

constexpr NamedMethod kMethods[] = {
    {"print", &Print},
    {"runPageCommand", &RunNamedPageCommand},
    {"clearSiteData", &ClearSiteData},
    {"pageCookies", &PageCookies},
    {"insertText", &InsertTextForTest},
    {"clickForTest", &ClickForTest},
    {"touchForTest", &TouchForTest},
    {"reattachLinksForTest", &ReattachLinksForTest},
    {"mediaSessionActionForTest", &MediaSessionActionForTest},
    {"testClient", &TestClientForTest},
    {"discardEligibilityForTest", &DiscardEligibilityForTest},
    {"resolveUnresponsive", &ResolveUnresponsive},
    {"externalAppAlive", &ExternalAppAliveCall},
    {"externalAppForget", &ExternalAppForgetCall},
};

}

void UnmarkEngineDevTools(content::WebContents* contents) {
  performance_manager::PageLiveStateDecorator::SetIsDevToolsOpen(contents,
                                                                 false);
}

const content::DevToolsAgentHostClient* EngineDevToolsClient(
    content::WebContents* contents) {
  return ardia::DevToolsAgentClientFor(contents);
}

bool CallTabMethod(content::WebContents* contents,
                   const std::string& method,
                   const base::DictValue& args,
                   Reply& reply,
                   ExtensionBrowserHook on_extension_browser) {
  auto pending = std::make_shared<std::optional<Reply>>(std::move(reply));
  ardia::desktop::DesktopTabCallReply done = base::BindOnce(
      [](std::shared_ptr<std::optional<Reply>> pending, base::Value value) {
        if (!pending->has_value()) {
          return;
        }
        std::move(pending->value()).Run(std::move(value).TakeDict());
        pending->reset();
      },
      pending);
  ardia::desktop::DesktopTabCallHooks hooks =
      BuildTabCallHooks(true, std::move(on_extension_browser));
  const bool is_tab_op = method == "executeExtensionAction" ||
                         method == "actionStates" ||
                         method == "sidePanelUrl";
  if (is_tab_op && ardia::desktop::DispatchDesktopTabOp(
                       contents, method, args, done, hooks)) {
    return true;
  }
  if (method == "setFrozen" || method == "mediaCommand") {
    TabEvents::Attach(contents);
  }
  if (ardia::desktop::DispatchDesktopTabCall(contents, method, args, done,
                                              hooks)) {
    return true;
  }
  if (pending->has_value()) {
    reply = std::move(pending->value());
    pending->reset();
  }
  for (const NamedMethod& known : kMethods) {
    if (method != known.name) {
      continue;
    }
    if (!contents) {
      std::move(reply).Run(Error("no such tab"));
      return true;
    }
    TabEvents::Attach(contents);
    known.method(contents, args, std::move(reply));
    return true;
  }
  return false;
}

bool CallTabOp(content::WebContents* contents,
               const std::string& op,
               const base::DictValue& args,
               ValueReply& reply,
               ExtensionBrowserHook on_extension_browser) {
  ardia::desktop::DesktopTabCallHooks hooks =
      BuildTabCallHooks(false, std::move(on_extension_browser));
  return ardia::desktop::DispatchDesktopTabOp(contents, op, args, reply, hooks);
}

}
