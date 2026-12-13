// Copyright 2026 Ardia. Apache-2.0.

#include "ardia/core/ac_devtools_call.h"

#include <string_view>
#include <utility>

#include "base/functional/bind.h"
#include "chrome/browser/ardia/ac_devtools_call_shared.h"
#include "content/public/browser/web_contents.h"
#include "ardia/core/ac_contents_background.h"

namespace ardiacore {

void CallDevTools(content::WebContents* contents,
                  const std::string& method,
                  base::DictValue params,
                  std::optional<base::TimeDelta> timeout,
                  DevToolsReply reply) {
  auto before_call = base::BindRepeating(
      [](content::WebContents* target, std::string_view name)
          -> std::optional<std::string> {
        if (name == "Page.captureScreenshot" && InAheadBlank(target)) {
          return "the tab shows only Ardia's blank page";
        }
        EndAheadBlank(target);
        return std::nullopt;
      });
  ardia::CallDevTools(contents, method, std::move(params), timeout,
                      std::move(reply), std::move(before_call));
}

}
