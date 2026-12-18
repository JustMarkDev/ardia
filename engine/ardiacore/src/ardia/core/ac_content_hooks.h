#ifndef ARDIA_CORE_AC_CONTENT_HOOKS_H_
#define ARDIA_CORE_AC_CONTENT_HOOKS_H_

#include <stddef.h>

#include <memory>
#include <string>
#include <string_view>

#include "base/functional/callback_forward.h"
#include "extensions/common/extension_id.h"

class GURL;

namespace base {
class UnguessableToken;
}

namespace content {
class BrowserContext;
class DevToolsAgentHost;
class DevToolsAgentHostClient;
class DevToolsSocketFactory;
class RenderFrameHost;
class RenderWidgetHost;
class WebContents;

extern bool g_ardia_opacity_from_default_color;
extern int (*g_ardia_own_visible_capture_count)(WebContents* contents);

bool ArdiaHasAccessedInitialMainDocument(WebContents* contents);

bool ArdiaIsVisiblyCapturedByOthers(WebContents* contents);

bool ArdiaMainFrameHandlesEnterPictureInPicture(WebContents* contents);

DevToolsAgentHost* ArdiaDevToolsAgentHostForId(const std::string& id);

void ArdiaUpdateSubresourceLoaderFactories(WebContents* contents);

bool ArdiaIsCurrentDocument(RenderFrameHost* frame,
                            const base::UnguessableToken& document);
}

namespace gfx {
class Point;
class Rect;
class Size;
}

namespace crypto::apple {
class KeychainV2;
}

class SessionID;

namespace sessions {
class LiveTab;
}

namespace extensions {
struct WebRequestInfo;
namespace declarative_net_request {
struct RequestAction;
}
}

extern int g_ardia_disk_space_check_seconds;

enum ArdiaDragEnd {
  kArdiaDragEndOwnerGone,
  kArdiaDragEndDebuggerUnowned,
  kArdiaDragEndNativeRefused,
  kArdiaDragEndSourceGone,
  kArdiaDragEndKinds,
};

extern int g_ardia_drags_ended[kArdiaDragEndKinds];

extern bool g_ardia_auto_picture_in_picture_off;

extern bool g_ardia_pip_close_pauses_video;

extern bool g_ardia_pip_glass;

extern bool g_ardia_widevine_without_cdm;

extern bool (*g_ardia_safe_storage_key_may_be_created)();

extern void (*g_ardia_safe_storage_unreadable)(int status,
                                              base::OnceClosure retry);

extern crypto::apple::KeychainV2* (*g_ardia_test_keychain)();

extern bool g_ardia_lazy_storage_usage;

extern bool g_ardia_script_loader_ready_at_once;

extern bool g_ardia_scripts_wait_at_response;

extern bool g_ardia_bluetooth_poll_on_demand;

extern bool g_ardia_hybrid_scan_on_demand;

void ArdiaSetHybridUiShown(const void* model, bool shown);

extern bool (*g_ardia_restricted_component_extension)(
    const extensions::ExtensionId& extension_id);

extern content::WebContents* g_ardia_window_close_dialog;

extern void (*g_ardia_initial_main_document_accessed)(
    content::WebContents* contents);

extern bool (*g_ardia_live_tab_skips_restore)(sessions::LiveTab* live_tab,
                                              SessionID* source);

extern int (*g_ardia_permission_tab_shown)(content::WebContents*);

extern bool (*g_ardia_windowless_page_screen_rects)(
    content::RenderWidgetHost* host,
    const gfx::Size& view_size,
    gfx::Rect* window_frame_in_screen,
    gfx::Point* view_origin_in_window);

extern bool (*g_ardia_hidden_widget_takes_screen_rects)(
    content::RenderWidgetHost* widget);

extern void (*g_ardia_dnr_rule_matched)(
    content::BrowserContext* browser_context,
    int tab_id,
    const extensions::declarative_net_request::RequestAction& action,
    const extensions::WebRequestInfo& request);

extern void (*g_ardia_dnr_rulesets_in_force)(
    content::BrowserContext* browser_context,
    const extensions::ExtensionId& extension_id,
    bool all_loaded);

extern bool (*g_ardia_devtools_token_factory)(
    const content::DevToolsSocketFactory* factory);

extern bool (*g_ardia_devtools_token_accepts)(
    const content::DevToolsSocketFactory* factory,
    std::string_view token);

extern void (*g_ardia_devtools_token_server)(
    const content::DevToolsSocketFactory* factory,
    std::string_view browser_path,
    int port,
    size_t connections);

extern bool (*g_ardia_devtools_active_target)(
    const content::DevToolsSocketFactory* factory,
    std::string_view token,
    std::string* target_id);

class ArdiaDevToolsTokenClient {
 public:
  virtual ~ArdiaDevToolsTokenClient() = default;
  virtual bool FilterCommand(std::string& message, std::string* reply) = 0;
  virtual bool FilterEvent(std::string& message) = 0;
  virtual bool ShouldClose() const = 0;
  virtual bool MayAttachToURL(const GURL& url, bool is_webui) = 0;
  virtual bool MayAttachToRenderFrameHost(
      content::RenderFrameHost* render_frame_host) = 0;
};

extern std::unique_ptr<ArdiaDevToolsTokenClient> (*g_ardia_devtools_token_client)(
    const content::DevToolsSocketFactory* factory,
    std::string_view token,
    content::DevToolsAgentHostClient* client,
    content::DevToolsAgentHost* host,
    base::RepeatingClosure close);

extern bool (*g_ardia_devtools_may_attach)(
    content::DevToolsAgentHostClient* root_client,
    content::DevToolsAgentHost* host);

extern void (*g_ardia_devtools_session_attached)(
    content::DevToolsAgentHostClient* root_client,
    content::DevToolsAgentHost* host,
    const void* session);

extern void (*g_ardia_devtools_session_detached)(const void* session);

extern bool (*g_ardia_agent_allows_background_file_chooser)(
    content::WebContents* contents);

#endif
