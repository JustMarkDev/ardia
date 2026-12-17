// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_engine.h"

#include <optional>
#include <set>
#include <string>

#include "base/command_line.h"
#include "base/no_destructor.h"
#include "base/scoped_observation.h"
#include "base/strings/utf_string_conversions.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser_window/public/browser_collection_observer.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/tabs/tab_group_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model_observer.h"
#include "components/sessions/content/session_tab_helper.h"
#include "components/tab_groups/tab_group_color.h"
#include "components/tab_groups/tab_group_id.h"
#include "components/tab_groups/tab_group_visual_data.h"
#include "components/tabs/public/tab_group.h"

namespace ardia {
namespace {

constexpr const char* kColors[] = {"grey",   "blue",   "red",  "yellow", "green",
                                   "pink",   "purple", "cyan", "orange"};

std::string ColorName(tab_groups::TabGroupColorId color) {
  const int i = static_cast<int>(color);
  return i >= 0 && i < static_cast<int>(std::size(kColors)) ? kColors[i] : "grey";
}

bool HasGroups(TabStripModel* model) {
  return model->SupportsTabGroups() &&
         !model->group_model()->ListTabGroups().empty();
}

base::DictValue StripOf(BrowserWindowInterface* browser) {
  TabStripModel* model = browser->GetTabStripModel();
  base::ListValue tabs;
  for (int i = 0; i < model->count(); ++i) {
    const std::optional<tab_groups::TabGroupId> group =
        model->GetTabGroupForTab(i);
    tabs.Append(
        base::DictValue()
            .Set("tab",
                 sessions::SessionTabHelper::IdForTab(model->GetWebContentsAt(i))
                     .id())
            .Set("pinned", model->IsTabPinned(i))
            .Set("group", group ? base::Value(group->ToString()) : base::Value()));
  }
  base::ListValue groups;
  if (model->SupportsTabGroups()) {
    for (const auto& id : model->group_model()->ListTabGroups()) {
      const tab_groups::TabGroupVisualData* visuals =
          model->group_model()->GetTabGroup(id)->visual_data();
      groups.Append(base::DictValue()
                        .Set("id", id.ToString())
                        .Set("title", base::UTF16ToUTF8(visuals->title()))
                        .Set("color", ColorName(visuals->color()))
                        .Set("collapsed", visuals->is_collapsed()));
    }
  }
  return base::DictValue()
      .Set("window", browser->GetSessionID().id())
      .Set("tabs", std::move(tabs))
      .Set("groups", std::move(groups));
}

class StripWatcher : public BrowserCollectionObserver,
                     public TabStripModelObserver {
 public:
  static StripWatcher& Get() {
    static base::NoDestructor<StripWatcher> watcher;
    return *watcher;
  }

  void Start() {
    if (started_) {
      return;
    }
    started_ = true;
    GlobalBrowserCollection* browsers = GlobalBrowserCollection::GetInstance();
    observation_.Observe(browsers);
    browsers->ForEach([this](BrowserWindowInterface* browser) {
      Watch(browser);
      Report(browser->GetTabStripModel());
      return true;
    });
  }

  void OnBrowserCreated(BrowserWindowInterface* browser) override {
    Watch(browser);
  }
  void OnBrowserClosed(BrowserWindowInterface* browser) override {
    TabStripModel* model = browser->GetTabStripModel();
    if (!model) {
      return;
    }
    model->RemoveObserver(this);
    if (!grouped_.erase(model)) {
      return;
    }
    Emit("tabs.strip", browser->GetProfile(),
         base::DictValue()
             .Set("window", browser->GetSessionID().id())
             .Set("closed", true));
  }

  void OnTabStripModelChanged(TabStripModel* model,
                              const TabStripModelChange& change,
                              const TabStripSelectionChange& selection) override {
    Report(model);
  }
  void OnTabPinnedStateChanged(tabs::TabInterface* tab, int index) override {
    GlobalBrowserCollection::GetInstance()->ForEach(
        [this, tab](BrowserWindowInterface* browser) {
          TabStripModel* model = browser->GetTabStripModel();
          if (model && model->GetIndexOfTab(tab) != TabStripModel::kNoTab) {
            Report(model);
          }
          return true;
        });
  }
  void TabGroupedStateChanged(TabStripModel* model,
                              std::optional<tab_groups::TabGroupId> old_group,
                              std::optional<tab_groups::TabGroupId> new_group,
                              tabs::TabInterface* tab,
                              int index) override {
    Report(model);
  }
  void OnTabGroupChanged(const TabGroupChange& change) override {
    Report(change.model);
  }

 private:
  friend class base::NoDestructor<StripWatcher>;
  StripWatcher() = default;

  void Watch(BrowserWindowInterface* browser) {
    if (TabStripModel* model = browser->GetTabStripModel()) {
      model->AddObserver(this);
    }
  }

  void Report(TabStripModel* model) {
    if (!model) {
      return;
    }
    if (HasGroups(model)) {
      grouped_.insert(model);
    } else if (!grouped_.erase(model)) {
      return;
    }
    BrowserWindowInterface* found = nullptr;
    GlobalBrowserCollection::GetInstance()->ForEach(
        [&](BrowserWindowInterface* browser) {
          if (browser->GetTabStripModel() != model) {
            return true;
          }
          found = browser;
          return false;
        });
    if (found) {
      Emit("tabs.strip", found->GetProfile(), StripOf(found));
    }
  }

  bool started_ = false;
  std::set<TabStripModel*> grouped_;
  base::ScopedObservation<BrowserCollection, BrowserCollectionObserver>
      observation_{this};
};

}
}

AC_PROFILE_CALL(ac_tabs_watch) {
  ardia::StripWatcher::Get().Start();
  call.TakeReply().Ok();
}

AC_ARGS_CALL(ac_tabs_last_tab_policy) {
  call.TakeReply().Send(base::DictValue().Set(
      "closesWindow", base::CommandLine::ForCurrentProcess()->GetSwitchValueASCII(
                          "close-window-with-last-tab") != "never"));
}
