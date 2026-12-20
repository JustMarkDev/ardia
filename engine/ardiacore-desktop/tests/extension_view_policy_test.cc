#include "ardia/desktop/ac_desktop_extension_view_policy.h"

#include <cassert>
#include <cmath>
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

void TestTheFirstSizeIsAlwaysReported() {
  ardia::desktop::PopupSizeReport report;
  assert(!report.sized());
  assert(!report.Rescale(1.25f));
  assert(report.Take(320, 480, 1.0f));
  assert(report.sized() && report.width() == 320 && report.height() == 480);
  assert(report.scale() == 1.0f);
}

void TestAnUnchangedSizeAndScaleStaysQuiet() {
  ardia::desktop::PopupSizeReport report;
  assert(report.Take(320, 480, 1.1f));
  assert(!report.Take(320, 480, 1.1f));
  assert(!report.Take(320, 480, 1.1004f));
  assert(!report.Rescale(1.1f));
}

void TestTheSameSizeAtANewScaleIsReportedAgain() {
  ardia::desktop::PopupSizeReport report;
  assert(report.Take(320, 480, 1.0f));
  assert(report.Take(320, 480, 2.0f));
  assert(report.scale() == 2.0f);
  assert(report.Rescale(1.1f));
  assert(report.width() == 320 && report.height() == 480);
  assert(report.scale() == 1.1f);
  assert(!report.Rescale(1.1f));
}

void TestANewSizeIsReportedWhateverTheScale() {
  ardia::desktop::PopupSizeReport report;
  assert(report.Take(320, 480, 1.0f));
  assert(report.Take(360, 480, 1.0f));
  assert(report.Take(360, 500, 0.0f));
  assert(report.scale() == 1.0f);
}

void TestAnUnusableScaleNeverCountsAsAChange() {
  ardia::desktop::PopupSizeReport report;
  assert(report.Take(320, 480, 1.25f));
  for (float unusable : {0.0f, -1.0f, std::nanf(""), INFINITY}) {
    assert(!report.Take(320, 480, unusable));
    assert(!report.Rescale(unusable));
    assert(report.scale() == 1.25f);
  }
}

}

int main() {
  TestTheFirstSizeIsAlwaysReported();
  TestAnUnchangedSizeAndScaleStaysQuiet();
  TestTheSameSizeAtANewScaleIsReportedAgain();
  TestANewSizeIsReportedWhateverTheScale();
  TestAnUnusableScaleNeverCountsAsAChange();
  TestPopupOwner<uint64_t>(1, 2);
  int first;
  int second;
  TestPopupOwner(&first, &second);
}
