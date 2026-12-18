#include "ardia/desktop/ac_desktop_extension_view_policy.h"

#include <cassert>
#include <cstdint>
#include <map>
#include <string>

namespace {

struct Profile {};

struct Browser {
  Profile* profile;
  Profile* GetProfile() const { return profile; }
};

template <typename Window>
void TestPopupOwner(Window window, Window other) {
  struct Slot {
    Window parent;
    std::string shown;
  };
  Profile profile;
  Profile work;
  Browser action{&profile};
  Browser sibling{&profile};
  Browser foreign{&work};
  std::map<Browser*, Slot> hosted{
      {&action, {window, ""}},
      {&sibling, {window, ""}},
      {&foreign, {other, "elsewhere"}},
  };
  std::map<Window, Browser*> actions;
  auto popup = [&](Browser* owner) {
    return ardia::desktop::ExtensionViewBrowser(
        hosted, actions, window, &profile, "source", owner, true);
  };

  assert(!popup(&action));
  actions[window] = &action;
  assert(popup(&action) == &action);
  assert(!popup(nullptr));
  assert(!popup(&sibling));
  assert(!ardia::desktop::ExtensionViewBrowser(
      hosted, actions, window, &profile, "source", &action, false));
  assert(!ardia::desktop::ExtensionViewBrowser(
      hosted, actions, window, &profile, "", &action, true));

  hosted.at(&sibling).shown = "other";
  assert(!popup(&action));
  hosted.at(&action).shown = "source";
  assert(popup(&action) == &action);
  assert(ardia::desktop::ExtensionViewBrowser(
             hosted, actions, window, &profile, "", &action, true) == &action);
  hosted.at(&sibling).shown.clear();
  assert(popup(&action) == &action);
  hosted.at(&action).shown = "reused";
  assert(!popup(&action));

  hosted.at(&action).shown.clear();
  hosted.at(&foreign).parent = window;
  assert(!popup(&action));
  hosted.at(&foreign).parent = other;
  hosted.at(&action).parent = other;
  assert(!popup(&action));
  hosted.at(&action).parent = window;
  action.profile = &work;
  assert(!popup(&action));
  action.profile = &profile;
  hosted.erase(&action);
  assert(!popup(&action));
}

}

int main() {
  TestPopupOwner<uint64_t>(1, 2);
  int first;
  int second;
  TestPopupOwner(&first, &second);
}
