#ifndef CHROME_BROWSER_ARDIA_AC_DEVTOOLS_CALL_SHARED_H_
#define CHROME_BROWSER_ARDIA_AC_DEVTOOLS_CALL_SHARED_H_

#include <optional>
#include <string>
#include <string_view>

#include "base/functional/callback.h"
#include "base/time/time.h"
#include "base/values.h"

namespace content {
class DevToolsAgentHostClient;
class WebContents;
}

namespace ardia {

using DevToolsReply = base::OnceCallback<void(std::optional<base::DictValue>,
                                              std::optional<std::string>)>;
using DevToolsPreCall = base::RepeatingCallback<std::optional<std::string>(
    content::WebContents*, std::string_view)>;

void CallDevTools(content::WebContents* contents,
                  const std::string& method,
                  base::DictValue params,
                  std::optional<base::TimeDelta> timeout,
                  DevToolsReply reply,
                  DevToolsPreCall before_call = {});

content::DevToolsAgentHostClient* DevToolsAgentClientFor(
    content::WebContents* contents);

}

#endif
