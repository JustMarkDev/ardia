#ifndef ARDIA_DESKTOP_AC_DESKTOP_TAB_CALLS_H_
#define ARDIA_DESKTOP_AC_DESKTOP_TAB_CALLS_H_

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include "ardia/desktop/ac_desktop_sleep_core.h"
#include "base/functional/callback.h"
#include "base/values.h"

namespace content {
class RenderFrameHost;
class WebContents;
}

namespace ardia::desktop {

using DesktopTabCallReply = base::OnceCallback<void(base::Value)>;
using DesktopScriptEvaluator = base::RepeatingCallback<void(
    content::WebContents*,
    std::string,
    bool,
    base::OnceCallback<void(std::optional<std::string>)>)>;
using DesktopTabPlatformOp = base::RepeatingCallback<void(
    content::WebContents*,
    const base::DictValue&,
    DesktopTabCallReply)>;

struct DesktopTabCallHooks {
  base::RepeatingCallback<void(content::WebContents*)> focus;
  DesktopScriptEvaluator evaluate;
  DesktopTabPlatformOp execute_javascript;
  DesktopTabPlatformOp set_frozen;
  DesktopTabPlatformOp media_command;
  DesktopTabPlatformOp native_view;
  DesktopTabPlatformOp execute_extension_action;
  DesktopTabPlatformOp action_states;
  DesktopTabPlatformOp side_panel_url;
  base::RepeatingCallback<std::vector<int>(content::WebContents*)> kept_awake;
  bool stop_finding_clear_selection = true;
  bool navigation_entries_display_urls = true;
  bool notify_zoom_without_change = false;
  bool short_circuit_kept_awake = false;
  bool evaluate_requires_live_frame = true;
};

bool DispatchDesktopTabCall(content::WebContents* contents,
                            std::string_view method,
                            const base::DictValue& args,
                            DesktopTabCallReply& reply,
                            const DesktopTabCallHooks& hooks);
bool DispatchDesktopTabOp(content::WebContents* contents,
                          std::string_view op,
                          const base::DictValue& args,
                          DesktopTabCallReply& reply,
                          const DesktopTabCallHooks& hooks);
void EvaluateDesktopTabScript(content::WebContents* contents,
                              std::string code,
                              bool v2_shape,
                              bool user_gesture,
                              DesktopTabCallReply& reply,
                              const DesktopScriptEvaluator& evaluator,
                              bool require_live_frame = true);
const char* DiscardDesktopTab(content::WebContents* contents);
bool WantsDesktopPageView(const base::DictValue& args);
base::Value DesktopNativeViewReply(uint64_t handle);
bool WakeDesktopTabIfSleeping(content::WebContents* contents);
bool TryHandleDesktopMediaCommand(content::WebContents* contents,
                                  std::string_view action,
                                  std::optional<double> seconds);
bool HasLiveDesktopFrame(content::WebContents* contents,
                         const base::DictValue& args);
void RunDesktopMediaCommand(content::WebContents* contents,
                            std::string_view action,
                            std::optional<double> seconds,
                            content::RenderFrameHost* video_frame = nullptr);
void TrackDesktopAutofillFocus(content::WebContents* contents);
bool ShowDesktopAutofillSuggestions(content::WebContents* contents,
                                    bool passwords);

}

#endif
