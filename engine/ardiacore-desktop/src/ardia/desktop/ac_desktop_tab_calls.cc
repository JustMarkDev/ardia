#include "ardia/desktop/ac_desktop_tab_calls.h"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "ardia/core/ac_content_hooks.h"
#include "ardia/desktop/ac_desktop_engine_api.h"
#include "ardia/desktop/ac_desktop_host_core.h"
#include "ardia/desktop/ac_desktop_media_policy.h"
#include "ardia/desktop/ac_desktop_pip.h"
#include "ardia/desktop/ac_desktop_sleep_core.h"
#include "ardia/desktop/ac_desktop_tab_observer.h"
#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/json/json_writer.h"
#include "base/location.h"
#include "base/memory/weak_ptr.h"
#include "base/strings/strcat.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "base/time/time.h"
#include "chrome/app/chrome_command_ids.h"
#include "chrome/browser/ardia/ac_devtools_call_shared.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/ardia/ac_page_commands.h"
#include "chrome/browser/ardia/ac_tab_info_shared.h"
#include "chrome/browser/devtools/devtools_window.h"
#include "chrome/browser/picture_in_picture/picture_in_picture_window_manager.h"
#include "chrome/browser/resource_coordinator/lifecycle_unit_state.mojom.h"
#include "chrome/browser/resource_coordinator/tab_lifecycle_unit_external.h"
#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/exclusive_access/exclusive_access_manager.h"
#include "chrome/browser/ui/tabs/tab_muted_utils.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/views/overlay/video_overlay_window_views.h"
#include "chrome/common/chrome_isolated_world_ids.h"
#include "components/autofill/content/browser/content_autofill_client.h"
#include "components/autofill/content/browser/content_autofill_driver.h"
#include "components/autofill/core/browser/foundations/autofill_driver.h"
#include "components/autofill/core/browser/foundations/autofill_manager.h"
#include "components/autofill/core/browser/foundations/scoped_autofill_managers_observation.h"
#include "components/autofill/core/common/aliases.h"
#include "components/autofill/core/common/unique_ids.h"
#include "components/zoom/zoom_controller.h"
#include "content/public/browser/global_routing_id.h"
#include "content/public/browser/media_session.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/page.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/video_picture_in_picture_window_controller.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_user_data.h"
#include "services/media_session/public/mojom/media_session.mojom.h"
#include "third_party/blink/public/common/page/page_zoom.h"
#include "ui/base/page_transition_types.h"
#include "ui/views/widget/widget.h"
#include "url/gurl.h"

namespace ardia::desktop {

namespace {

void ReplyDict(DesktopTabCallReply& reply, base::DictValue result) {
  std::move(reply).Run(base::Value(std::move(result)));
}

void ReplyOk(DesktopTabCallReply& reply) {
  ReplyDict(reply, OkDict());
}

void CallTabDevTools(content::WebContents* contents,
                     const base::DictValue& args,
                     DesktopTabCallReply& reply) {
  const std::string method = StringArg(args, "method");
  const std::optional<double> timeout = args.FindDouble("timeoutSeconds");
  if (method.empty() || !timeout || !std::isfinite(*timeout) ||
      *timeout <= 0.0) {
    ReplyDict(reply, ErrorDict("devToolsCall needs a method and a positive "
                               "timeoutSeconds"));
    return;
  }
  const base::DictValue* params = args.FindDict("params");
  ardia::CallDevTools(
      contents, method, params ? params->Clone() : base::DictValue(),
      base::Seconds(*timeout),
      base::BindOnce(
          [](DesktopTabCallReply done, std::optional<base::DictValue> result,
             std::optional<std::string> error) {
            if (!result) {
              std::move(done).Run(base::Value(
                  ErrorDict(error.value_or("the DevTools call failed"))));
              return;
            }
            base::DictValue answer;
            answer.Set("result", std::move(*result));
            std::move(done).Run(base::Value(std::move(answer)));
          },
          std::move(reply)));
}

bool RequestPlayerPictureInPicture(content::WebContents* contents) {
  const auto candidates = content::ArdiaLinuxPictureInPictureCandidates(contents);
  if (candidates.empty()) {
    return false;
  }
  const auto main = contents->GetPrimaryMainFrame()->GetGlobalId();
  const auto chosen = std::ranges::max_element(
      candidates, {}, [main](const auto& player) {
        return desktop_media::PictureInPictureRank(
            player.muted, player.id.frame_routing_id == main, player.playing, 0);
      });
  return content::ArdiaLinuxRequestPictureInPicture(contents, chosen->id);
}

void RaisePictureInPicture(content::WebContents* contents,
                           PictureInPictureWindowManager* manager) {
  if (!manager || manager->GetWebContents() != contents) {
    return;
  }
  views::Widget* window = nullptr;
  if (auto* child = manager->GetChildWebContents()) {
    if (auto native = child->GetTopLevelNativeWindow()) {
      window = views::Widget::GetWidgetForNativeWindow(native);
    }
  } else if (contents->HasPictureInPictureVideo()) {
    auto* controller = content::PictureInPictureWindowController::
        GetOrCreateVideoPictureInPictureController(contents);
    window = static_cast<VideoOverlayWindowViews*>(
        controller->GetWindowForTesting());
  }
  if (window && !window->IsClosed()) {
    window->Activate();
  }
}

bool SessionHasVideo(const media_session::mojom::MediaSessionInfo& info) {
  if (!info.audio_video_states) {
    return false;
  }
  return std::ranges::any_of(
      *info.audio_video_states,
      [](media_session::mojom::MediaAudioVideoState state) {
        return state ==
                   media_session::mojom::MediaAudioVideoState::kAudioVideo ||
               state ==
                   media_session::mojom::MediaAudioVideoState::kVideoOnly;
      });
}

bool SessionIsActive(const media_session::mojom::MediaSessionInfoPtr& info) {
  return info &&
         info->state !=
             media_session::mojom::MediaSessionInfo::SessionState::kInactive;
}

class DesktopFocusedField
    : public content::WebContentsUserData<DesktopFocusedField>,
      public autofill::AutofillManager::Observer {
 public:
  DesktopFocusedField(const DesktopFocusedField&) = delete;
  DesktopFocusedField& operator=(const DesktopFocusedField&) = delete;
  ~DesktopFocusedField() override = default;

  bool Trigger(autofill::AutofillSuggestionTriggerSource source) {
    autofill::AutofillManager* manager = manager_.get();
    content::RenderFrameHost* frame = GetWebContents().GetFocusedFrame();
    auto* driver =
        frame ? autofill::ContentAutofillDriver::GetForRenderFrameHost(frame)
              : nullptr;
    if (!manager || !driver || !driver->IsActive() ||
        driver->GetFrameToken() != field_.frame_token) {
      return false;
    }
    static_cast<autofill::AutofillDriver*>(driver)
        ->RendererShouldTriggerSuggestions(field_, source);
    return true;
  }

 private:
  friend class content::WebContentsUserData<DesktopFocusedField>;

  DesktopFocusedField(content::WebContents* web_contents,
                      autofill::ContentAutofillClient* client)
      : content::WebContentsUserData<DesktopFocusedField>(*web_contents) {
    observation_.Observe(
        client, autofill::ScopedAutofillManagersObservation::
                    InitializationPolicy::kObservePreexistingManagers);
  }

  void OnAutofillManagerStateChanged(
      autofill::AutofillManager& manager,
      autofill::AutofillManager::LifecycleState,
      autofill::AutofillManager::LifecycleState new_state) override {
    if (manager_ &&
        (new_state ==
             autofill::AutofillManager::LifecycleState::kPendingReset ||
         new_state ==
             autofill::AutofillManager::LifecycleState::kPendingDeletion) &&
        (manager_.get() == &manager ||
         manager.driver().GetFrameToken() == field_.frame_token)) {
      manager_.reset();
    }
  }
  void OnBeforeFocusOnFormField(autofill::AutofillManager& manager,
                                autofill::FormGlobalId,
                                autofill::FieldGlobalId field) override {
    Focused(manager, field);
  }
  void OnBeforeAskForValuesToFill(autofill::AutofillManager& manager,
                                  autofill::FormGlobalId,
                                  autofill::FieldGlobalId field,
                                  const autofill::FormData&) override {
    Focused(manager, field);
  }
  void OnBeforeFocusOnNonFormField(
      autofill::AutofillManager& manager) override {
    if (manager_.get() == &manager) {
      manager_.reset();
    }
  }

  void Focused(autofill::AutofillManager& manager,
               autofill::FieldGlobalId field) {
    manager_ = manager.GetWeakPtr();
    field_ = field;
  }

  base::WeakPtr<autofill::AutofillManager> manager_;
  autofill::FieldGlobalId field_;
  autofill::ScopedAutofillManagersObservation observation_{this};

  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

WEB_CONTENTS_USER_DATA_KEY_IMPL(DesktopFocusedField);

std::string FrameIdOf(content::RenderFrameHost* frame) {
  const content::GlobalRenderFrameHostId id = frame->GetGlobalId();
  return base::StrCat({base::NumberToString(id.child_id.GetUnsafeValue()), ":",
                       base::NumberToString(id.frame_routing_id)});
}

std::string RequestedFrameId(const base::DictValue& args) {
  if (const std::string* frame = args.FindString("frame")) {
    return *frame;
  }
  if (const std::string* frame_id = args.FindString("frameId")) {
    return *frame_id;
  }
  return std::string();
}

}

bool HasLiveDesktopFrame(content::WebContents* contents,
                         const base::DictValue& args) {
  content::RenderFrameHost* main =
      contents ? contents->GetPrimaryMainFrame() : nullptr;
  if (!main) {
    return false;
  }
  const std::string frame_id = RequestedFrameId(args);
  if (frame_id.empty()) {
    return main->IsRenderFrameLive();
  }
  content::RenderFrameHost* target = nullptr;
  main->ForEachRenderFrameHost([&](content::RenderFrameHost* frame) {
    if (!target && frame->GetPage().IsPrimary() &&
        FrameIdOf(frame) == frame_id) {
      target = frame;
    }
  });
  return target && target->IsRenderFrameLive();
}

bool WakeDesktopTabIfSleeping(content::WebContents* contents) {
  if (!contents || !contents->WasDiscarded()) {
    return false;
  }
  contents->GetController().LoadIfNecessary();
  return true;
}

bool WantsDesktopPageView(const base::DictValue& args) {
  const std::optional<int> which =
      args.contains("which") ? OptionalIntArg(args, "which")
                             : std::optional<int>(0);
  return which && *which == 0;
}

base::Value DesktopNativeViewReply(uint64_t handle) {
  if (handle == 0) {
    return base::Value();
  }
  base::DictValue result;
  result.Set("handle", base::NumberToString(handle));
  return base::Value(std::move(result));
}

const char* DiscardDesktopTab(content::WebContents* contents) {
  if (contents->WasDiscarded()) {
    return "already";
  }
  auto* unit = resource_coordinator::TabLifecycleUnitExternal::FromWebContents(
      contents);
  if (unit && unit->DiscardTab(::mojom::LifecycleUnitDiscardReason::EXTERNAL) &&
      contents->WasDiscarded()) {
    return "discarded";
  }
  return "refused";
}

void TrackDesktopAutofillFocus(content::WebContents* contents) {
  auto* client =
      contents ? autofill::ContentAutofillClient::FromWebContents(contents)
               : nullptr;
  if (client && !DesktopFocusedField::FromWebContents(contents)) {
    DesktopFocusedField::CreateForWebContents(contents, client);
  }
}

bool ShowDesktopAutofillSuggestions(content::WebContents* contents,
                                    bool passwords) {
  if (!contents) {
    return false;
  }
  TrackDesktopAutofillFocus(contents);
  auto* focused = DesktopFocusedField::FromWebContents(contents);
  return focused &&
         focused->Trigger(
             passwords
                 ? autofill::AutofillSuggestionTriggerSource::
                       kManualFallbackPasswords
                 : autofill::AutofillSuggestionTriggerSource::
                       kFormControlElementClicked);
}

void EvaluateDesktopTabScript(
    content::WebContents* contents,
    std::string code,
    bool v2_shape,
    bool user_gesture,
    DesktopTabCallReply& reply,
    const DesktopScriptEvaluator& evaluator,
    bool require_live_frame) {
  content::RenderFrameHost* frame =
      contents ? contents->GetPrimaryMainFrame() : nullptr;
  const std::string key = v2_shape ? "json" : "result";
  if (require_live_frame && (!frame || !frame->IsRenderFrameLive())) {
    base::DictValue result;
    result.Set(key, base::Value());
    ReplyDict(reply, std::move(result));
    return;
  }
  evaluator.Run(
      contents, std::move(code), user_gesture,
      base::BindOnce([](std::string result_key,
                        DesktopTabCallReply done,
                        std::optional<std::string> json) {
        base::DictValue result;
        result.Set(result_key, json ? base::Value(std::move(*json))
                                    : base::Value());
        std::move(done).Run(base::Value(std::move(result)));
      },
                     key, std::move(reply)));
}

bool DispatchDesktopTabCall(content::WebContents* contents,
                            std::string_view method,
                            const base::DictValue& args,
                            DesktopTabCallReply& reply,
                            const DesktopTabCallHooks& hooks) {
  if (!contents) {
    return false;
  }
  content::NavigationController& controller = contents->GetController();
  if (method == "loadUrl") {
    const bool user_initiated = args.FindBool("userInitiated").value_or(false);
    content::NavigationController::LoadURLParams params(GURL(StringArg(args, "url")));
    params.transition_type = user_initiated
        ? ui::PageTransitionFromInt(ui::PAGE_TRANSITION_TYPED |
                                    ui::PAGE_TRANSITION_FROM_ADDRESS_BAR)
        : ui::PAGE_TRANSITION_AUTO_TOPLEVEL;
    params.has_user_gesture = user_initiated;
    DesktopTabObserver* observer = DesktopTabObserver::FromWebContents(contents);
    if (observer && observer->OnlyShowedOpeningBlank()) {
      params.should_replace_current_entry = true;
    }
    controller.LoadURLWithParams(params);
    ReplyOk(reply);
    return true;
  }
  if (method == "goBack") {
    if (controller.CanGoBack()) {
      controller.GoBack();
    }
    ReplyOk(reply);
    return true;
  }
  if (method == "goForward") {
    if (controller.CanGoForward()) {
      controller.GoForward();
    }
    ReplyOk(reply);
    return true;
  }
  if (method == "goToOffset") {
    if (auto offset = OptionalIntArg(args, "offset");
        offset && controller.CanGoToOffset(*offset)) {
      controller.GoToOffset(*offset);
    }
    ReplyOk(reply);
    return true;
  }
  if (method == "reload" || method == "forceReload") {
    controller.Reload(method == "forceReload" ? content::ReloadType::BYPASSING_CACHE
                                               : content::ReloadType::NORMAL,
                      true);
    ReplyOk(reply);
    return true;
  }
  if (method == "stopLoading") {
    contents->Stop();
    ReplyOk(reply);
    return true;
  }
  if (method == "setMuted") {
    SetTabAudioMuted(contents, args.FindBool("muted").value_or(false),
                     TabMutedReason::kAudioIndicator, std::string());
    ReplyOk(reply);
    return true;
  }
  if (method == "focus") {
    if (!hooks.focus) {
      return false;
    }
    hooks.focus.Run(contents);
    contents->Focus();
    ReplyOk(reply);
    return true;
  }
  if (method == "find") {
    ardia::FindInPage(contents, StringArg(args, "text"),
                      args.FindBool("forward").value_or(true));
    ReplyOk(reply);
    return true;
  }
  if (method == "stopFinding") {
    ardia::StopFindingInPage(contents, hooks.stop_finding_clear_selection);
    ReplyOk(reply);
    return true;
  }
  if (method == "zoomStep") {
    std::optional<int> parsed = OptionalIntArg(args, "direction");
    int direction = parsed.value_or(0);
    if (!parsed) {
      const std::string name = StringArg(args, "direction");
      direction = name == "in" ? 1 : name == "out" ? -1 : 0;
    }
    const double before = zoom::ZoomController::GetZoomLevelForWebContents(contents);
    ardia::ZoomStepInPage(contents, direction);
    const double after = zoom::ZoomController::GetZoomLevelForWebContents(contents);
    DesktopTabObserver* observer = DesktopTabObserver::FromWebContents(contents);
    if (observer && (hooks.notify_zoom_without_change || before != after)) {
      observer->SendZoom(true);
    }
    ReplyOk(reply);
    return true;
  }
  if (method == "navigationEntries") {
    base::DictValue result;
    result.Set("entries", ardia::NavigationEntriesFor(
                               contents,
                               hooks.navigation_entries_display_urls));
    ReplyDict(reply, std::move(result));
    return true;
  }
  if (method == "getSecurityInfo") {
    ReplyDict(reply, ardia::SecurityInfoFor(contents));
    return true;
  }
  if (method == "showDevTools") {
    ardia::ShowDevTools(contents, StringArg(args, "panel"));
    ReplyOk(reply);
    return true;
  }
  if (method == "openBlockedPopup") {
    int popup_id = 0;
    if (base::StringToInt(StringArg(args, "id"), &popup_id)) {
      ardia::OpenBlockedPopup(contents, popup_id,
                              args.FindBool("always").value_or(false));
    }
    ReplyOk(reply);
    return true;
  }
  if (method == "discard") {
    base::DictValue result;
    result.Set("outcome", args.FindBool("unload").value_or(false)
                              ? "unsupported"
                              : DiscardDesktopTab(contents));
    ReplyDict(reply, std::move(result));
    return true;
  }
  if (method == "sleepIfHidden") {
    base::DictValue result;
    result.Set("keptBy", SleepDesktopTabIfHidden(
                             contents, args.FindDouble("seconds").value_or(0.0),
                             hooks.kept_awake
                                 ? hooks.kept_awake.Run(contents)
                                 : std::vector<int>(),
                             hooks.short_circuit_kept_awake));
    ReplyDict(reply, std::move(result));
    return true;
  }
  if (method == "setFrozen") {
    if (hooks.set_frozen) {
      hooks.set_frozen.Run(contents, args, std::move(reply));
      return true;
    }
    contents->SetPageFrozen(args.FindBool("frozen").value_or(false));
    ReplyOk(reply);
    return true;
  }
  if (method == "executeJavaScript") {
    if (hooks.execute_javascript) {
      hooks.execute_javascript.Run(contents, args, std::move(reply));
      return true;
    }
    if (content::RenderFrameHost* frame = contents->GetPrimaryMainFrame()) {
      frame->ExecuteJavaScriptInIsolatedWorld(
          base::UTF8ToUTF16(StringArg(args, "code")), base::NullCallback(), 1);
    }
    ReplyOk(reply);
    return true;
  }
  if (method == "evaluate" && hooks.evaluate) {
    EvaluateDesktopTabScript(contents, StringArg(args, "code"), false,
                             args.FindBool("userGesture").value_or(false),
                             reply, hooks.evaluate,
                             hooks.evaluate_requires_live_frame);
    return true;
  }
  if (method == "mediaCommand") {
    if (hooks.media_command) {
      hooks.media_command.Run(contents, args, std::move(reply));
      return true;
    }
    RunDesktopMediaCommand(contents, StringArg(args, "action"),
                           args.FindDouble("seconds"));
    ReplyOk(reply);
    return true;
  }
  return false;
}

bool DispatchDesktopTabOp(content::WebContents* contents,
                          std::string_view op,
                          const base::DictValue& args,
                          DesktopTabCallReply& reply,
                          const DesktopTabCallHooks& hooks) {
  if (!contents) {
    return false;
  }
  if (op == "executeExtensionAction" && hooks.execute_extension_action) {
    hooks.execute_extension_action.Run(contents, args, std::move(reply));
    return true;
  }
  if (op == "actionStates" && hooks.action_states) {
    hooks.action_states.Run(contents, args, std::move(reply));
    return true;
  }
  if (op == "sidePanelUrl" && hooks.side_panel_url) {
    hooks.side_panel_url.Run(contents, args, std::move(reply));
    return true;
  }
  if (op == "nativeView" && hooks.native_view) {
    hooks.native_view.Run(contents, args, std::move(reply));
    return true;
  }
  if (op == "setZoom") {
    std::optional<double> factor = args.FindDouble("factor");
    if (!factor) {
      factor = args.FindDouble("zoom");
    }
    if (!factor || !std::isfinite(*factor) || *factor <= 0.0) {
      ReplyDict(reply, ErrorDict("bad arguments"));
      return true;
    }
    ardia::SetZoomInPage(contents, blink::ZoomFactorToZoomLevel(*factor));
    ReplyOk(reply);
    return true;
  }
  if (op == "loadIfNeeded") {
    contents->GetController().LoadIfNecessary();
    ReplyOk(reply);
    return true;
  }
  if (op == "closeDevTools") {
    if (auto* tools =
            DevToolsWindow::GetInstanceForInspectedWebContents(contents)) {
      tools->CloseWindow();
    }
    ReplyOk(reply);
    return true;
  }
  if (op == "exitFullscreen") {
    if (contents->IsFullscreen()) {
      contents->ExitFullscreen(false);
    }
    ReplyOk(reply);
    return true;
  }
  if (op == "hasLiveFrame") {
    std::move(reply).Run(base::Value(HasLiveDesktopFrame(contents, args)));
    return true;
  }
  if (op == "discard") {
    std::move(reply).Run(
        base::Value(std::string_view(DiscardDesktopTab(contents)) ==
                    "discarded"));
    return true;
  }
  if (op == "evaluate" && hooks.evaluate) {
    EvaluateDesktopTabScript(contents, StringArg(args, "code"), true,
                             args.FindBool("userGesture").value_or(false),
                             reply, hooks.evaluate,
                             hooks.evaluate_requires_live_frame);
    return true;
  }
  if (op == "sleepIfUnused") {
    base::DictValue result;
    result.Set("keptBy", SleepDesktopTabIfUnused(
                             contents, args.FindDouble("seconds").value_or(0.0),
                             hooks.kept_awake
                                 ? hooks.kept_awake.Run(contents)
                                 : std::vector<int>()));
    ReplyDict(reply, std::move(result));
    return true;
  }
  if (op == "wakeIfSleeping") {
    std::move(reply).Run(base::Value(WakeDesktopTabIfSleeping(contents)));
    return true;
  }
  if (op == "devToolsCall") {
    CallTabDevTools(contents, args, reply);
    return true;
  }
  if (op == "enterPip") {
    PictureInPictureWindowManager* manager =
        PictureInPictureWindowManager::GetInstance();
    const bool already_open =
        contents->HasPictureInPictureVideo() ||
        contents->HasPictureInPictureDocument() ||
        (manager && manager->GetWebContents() == contents);
    base::DictValue result;
    if (already_open) {
      RaisePictureInPicture(contents, manager);
      result.Set("route", "session");
      result.Set("opened", true);
    } else {
      content::MediaSession* session =
          content::MediaSession::GetIfExists(contents);
      result.Set("opened", false);
      if (session &&
          content::ArdiaMainFrameHandlesEnterPictureInPicture(contents)) {
        session->EnterPictureInPicture();
        result.Set("route", "session");
      } else if (RequestPlayerPictureInPicture(contents)) {
        result.Set("route", "element");
      } else {
        const auto info = session ? session->GetMediaSessionInfoSync() : nullptr;
        if (SessionIsActive(info) && SessionHasVideo(*info)) {
          session->EnterPictureInPicture();
          result.Set("route", "session");
        } else {
          result.Set("route", "none");
        }
      }
    }
    ReplyDict(reply, std::move(result));
    return true;
  }
  if (op == "exitPictureInPicture") {
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE,
        base::BindOnce(
            [](base::WeakPtr<content::WebContents> tab) {
              PictureInPictureWindowManager* manager =
                  PictureInPictureWindowManager::GetInstance();
              if (tab && manager && manager->GetWebContents() == tab.get()) {
                manager->ExitPictureInPicture();
              }
            },
            contents->GetWeakPtr()));
    ReplyOk(reply);
    return true;
  }
  if (op == "exitExclusiveAccess") {
    Browser* browser = DesktopHostCore::BrowserOf(contents);
    ExclusiveAccessManager* manager =
        browser ? ExclusiveAccessManager::From(browser) : nullptr;
    if (manager) {
      manager->OnTabDeactivated(contents);
    }
    ReplyOk(reply);
    return true;
  }
  if (op == "executeChromeCommand") {
    const std::optional<int> command = OptionalIntArg(args, "command");
    bool ran = false;
    if (command) {
      if (*command == IDC_INSTALL_PWA) {
        if (Browser* browser = DesktopHostCore::BrowserOf(contents)) {
          TabStripModel* model = browser->GetTabStripModel();
          const int index = model->GetIndexOfWebContents(contents);
          if (index != TabStripModel::kNoTab &&
              index != model->active_index()) {
            model->ActivateTabAt(index);
          }
        }
      }
      ran = ardia::ExecuteChromeCommand(contents, *command);
    }
    std::move(reply).Run(base::Value(ran));
    return true;
  }
  if (op == "showAutofillSuggestions") {
    const bool shown = ShowDesktopAutofillSuggestions(
        contents, args.FindBool("passwords").value_or(false));
    std::move(reply).Run(base::Value(shown));
    return true;
  }
  return false;
}

bool TryHandleDesktopMediaCommand(content::WebContents* contents,
                                  std::string_view action,
                                  std::optional<double> seconds) {
  if (!contents || action.empty()) {
    return true;
  }
  content::MediaSession* session =
      content::MediaSession::GetIfExists(contents);
  const media_session::mojom::MediaSessionInfoPtr info =
      session ? session->GetMediaSessionInfoSync() : nullptr;
  const bool session_active = SessionIsActive(info);
  const bool session_playing =
      session_active &&
      info->playback_state ==
          media_session::mojom::MediaPlaybackState::kPlaying;
  const std::optional<desktop_media::DesktopMediaCommandPlan> plan =
      desktop_media::ResolveDesktopMediaCommand(action, seconds,
                                                session_playing);
  if (!plan) {
    return true;
  }
  if (plan->operation == desktop_media::DesktopMediaCommandOp::kRate ||
      plan->operation == desktop_media::DesktopMediaCommandOp::kVolume) {
    return false;
  }
  if (session && session_active) {
    using SuspendType = media_session::mojom::MediaSession::SuspendType;
    switch (plan->operation) {
      case desktop_media::DesktopMediaCommandOp::kResume:
        session->Resume(SuspendType::kUI);
        return true;
      case desktop_media::DesktopMediaCommandOp::kSuspend:
        session->Suspend(SuspendType::kUI);
        return true;
      case desktop_media::DesktopMediaCommandOp::kStop:
        session->Stop(SuspendType::kUI);
        return true;
      case desktop_media::DesktopMediaCommandOp::kNextTrack:
        session->NextTrack();
        return true;
      case desktop_media::DesktopMediaCommandOp::kPreviousTrack:
        session->PreviousTrack();
        return true;
      case desktop_media::DesktopMediaCommandOp::kSeek: {
        const base::TimeDelta delta = base::Seconds(plan->seconds);
        if (!delta.is_zero()) {
          session->Seek(delta);
        }
        return true;
      }
      case desktop_media::DesktopMediaCommandOp::kSeekTo:
        session->SeekTo(base::Seconds(plan->seconds));
        return true;
      case desktop_media::DesktopMediaCommandOp::kRate:
      case desktop_media::DesktopMediaCommandOp::kVolume:
        break;
    }
  }
  return plan->operation == desktop_media::DesktopMediaCommandOp::kNextTrack ||
         plan->operation ==
             desktop_media::DesktopMediaCommandOp::kPreviousTrack;
}

void RunDesktopMediaCommand(content::WebContents* contents,
                            std::string_view action,
                            std::optional<double> seconds,
                            content::RenderFrameHost* video_frame) {
  if (TryHandleDesktopMediaCommand(contents, action, seconds)) {
    return;
  }
  base::DictValue command;
  command.Set("action", action);
  command.Set("seconds",
              seconds && std::isfinite(*seconds) ? *seconds : 0.0);
  const std::optional<std::string> json = base::WriteJson(command);
  if (!json) {
    return;
  }
  auto* session = content::MediaSession::GetIfExists(contents);
  content::RenderFrameHost* frame =
      session ? session->GetRoutedFrame() : nullptr;
  if (!frame) {
    frame = video_frame;
  }
  if (!frame) {
    frame = contents->GetPrimaryMainFrame();
  }
  if (!frame || !frame->GetPage().IsPrimary() || !frame->IsRenderFrameLive() ||
      !frame->IsActive()) {
    return;
  }
  content::RenderFrameHost* document_owner = frame;
  while (document_owner &&
         (document_owner->GetLastCommittedURL().IsAboutBlank() ||
          document_owner->GetLastCommittedURL().IsAboutSrcdoc())) {
    document_owner = document_owner->GetParent();
  }
  if (!document_owner) {
    return;
  }
  const GURL& url = document_owner->GetLastCommittedURL();
  if (!url.SchemeIsHTTPOrHTTPS() && !url.SchemeIsFile()) {
    return;
  }
  frame->ExecuteJavaScriptInIsolatedWorld(
      base::UTF8ToUTF16(desktop_media::MediaCommandScript(*json)),
      base::NullCallback(), ISOLATED_WORLD_ID_CHROME_INTERNAL);
}

}
