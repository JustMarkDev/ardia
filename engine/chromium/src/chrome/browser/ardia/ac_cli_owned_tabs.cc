// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_owned_tabs.h"

#include <cstddef>
#include <memory>
#include <string>
#include <unordered_map>
#include <utility>

#include "ardia/core/ac_content_hooks.h"
#include "ardia/core/ac_host_visibility.h"
#include "base/functional/bind.h"
#include "base/location.h"
#include "base/no_destructor.h"
#include "base/task/sequenced_task_runner.h"
#include "chrome/browser/ardia/ac_cli_tab_interceptors.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "content/public/browser/devtools_agent_host.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"

namespace ardia {
namespace {

std::unordered_map<const content::WebContents*, size_t>& OwnedContents() {
  static base::NoDestructor<
      std::unordered_map<const content::WebContents*, size_t>>
      counts;
  return *counts;
}

class OwnedTab : public content::WebContentsObserver {
 public:
  OwnedTab(std::string target_id, content::WebContents* contents)
      : content::WebContentsObserver(contents),
        target_id_(std::move(target_id)),
        tracked_contents_(contents) {
    if (tracked_contents_) {
      ++OwnedContents()[tracked_contents_];
    }
  }

  ~OwnedTab() override { DetachContents(); }

  void WebContentsDestroyed() override {
    DetachContents();
    base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&ForgetCliOwnedTarget, target_id_));
  }

 private:
  void DetachContents() {
    if (!tracked_contents_) {
      return;
    }
    auto& counts = OwnedContents();
    auto it = counts.find(tracked_contents_);
    if (it != counts.end()) {
      if (it->second <= 1) {
        counts.erase(it);
      } else {
        --it->second;
      }
    }
    tracked_contents_ = nullptr;
  }

  const std::string target_id_;
  const content::WebContents* tracked_contents_ = nullptr;
};

std::unordered_map<std::string, std::unique_ptr<OwnedTab>>& OwnedTabs() {
  static base::NoDestructor<
      std::unordered_map<std::string, std::unique_ptr<OwnedTab>>>
      tabs;
  return *tabs;
}

}

void NoteCliOwnedTarget(const std::string& target_id) {
  content::DevToolsAgentHost* host =
      content::ArdiaDevToolsAgentHostForId(target_id);
  content::WebContents* contents = host ? host->GetWebContents() : nullptr;
  if (!contents || OwnedTabs().contains(target_id)) {
    return;
  }
  OwnedTabs()[target_id] = std::make_unique<OwnedTab>(target_id, contents);
  EnsureOwnedTabInterceptors(contents);
}

void ForgetCliOwnedTarget(const std::string& target_id) {
  OwnedTabs().erase(target_id);
}

bool IsCliOwnedTab(content::WebContents* contents) {
  return contents && OwnedContents().contains(contents);
}

}

AC_ARGS_CALL(ac_cli_owns_tab) {
  ardia::Reply out = call.TakeReply();
  std::optional<int> tab = call.args().FindInt("tab");
  content::WebContents* contents = tab ? ardia::TabWithId(*tab) : nullptr;
  out.Send(base::DictValue()
               .Set("owned", ardia::IsCliOwnedTab(contents))
               .Set("shown",
                    contents && ardiacore::TabWasInShownSlot(contents)));
}
