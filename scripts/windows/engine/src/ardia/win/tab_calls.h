#ifndef ARDIA_WIN_TAB_CALLS_H_
#define ARDIA_WIN_TAB_CALLS_H_

#include <string>

#include "ardia/win/api.h"
#include "base/functional/callback.h"
#include "base/values.h"

namespace content {
class DevToolsAgentHostClient;
class WebContents;
}

namespace ardia_win {

using ExtensionBrowserHook =
    base::RepeatingCallback<void(content::WebContents*)>;

void UnmarkEngineDevTools(content::WebContents* contents);

const content::DevToolsAgentHostClient* EngineDevToolsClient(
    content::WebContents* contents);

bool CallTabMethod(content::WebContents* contents,
                   const std::string& method,
                   const base::DictValue& args,
                   Reply& reply,
                   ExtensionBrowserHook on_extension_browser = {});

bool CallTabOp(content::WebContents* contents,
               const std::string& op,
               const base::DictValue& args,
               ValueReply& reply,
               ExtensionBrowserHook on_extension_browser = {});

}

#endif
