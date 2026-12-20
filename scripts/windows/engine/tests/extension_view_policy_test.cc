#include "ardia/win/extension_view_policy.h"

#include <cassert>
#include <iostream>
#include <limits>

namespace {

using namespace ardia_win::extension_view_policy;

constexpr unsigned kMouseMove = 0x0200;
constexpr unsigned kLeftButtonDown = 0x0201;
constexpr unsigned kKeyDown = 0x0100;

void TestAChildViewActivatesWhenItGainsKeyboardFocus() {
  assert(StepFor(kSetFocus, true) == Step::kActivate);
}

void TestAChildViewDeactivatesWhenItLosesKeyboardFocus() {
  assert(StepFor(kKillFocus, true) == Step::kDeactivate);
}

void TestOtherMessagesLeaveActivationAlone() {
  for (unsigned message : {kMouseMove, kLeftButtonDown, kKeyDown, 0u}) {
    assert(StepFor(message, true) == Step::kNone);
  }
}

void TestATopLevelViewKeepsChromiumsOwnActivation() {
  for (unsigned message : {kSetFocus, kKillFocus, kLeftButtonDown}) {
    assert(StepFor(message, false) == Step::kNone);
  }
}

void TestAMovedOrResizedViewRefreshesItsScale() {
  assert(RefreshesScaleOn(kWindowPosChanged));
  for (unsigned message : {kSetFocus, kKillFocus, kMouseMove, kLeftButtonDown,
                           kKeyDown, 0u}) {
    assert(!RefreshesScaleOn(message));
  }
}

void TestTheLimitIsRecomputedWhenChromiumsScaleChanges() {
  const int at_one = PopupMaxWidth(1200, 1.0, 1.0);
  const int at_two = PopupMaxWidth(1200, 1.0, 2.0);
  assert(at_one == kPopupMaxWidth);
  assert(at_two == 592);
  assert(at_two != at_one);
  assert(PopupMaxWidth(1200, 2.0, 2.0) == 584);
}

void TestAPressTakesFocusOnlyForAChildViewWithoutIt() {
  assert(TakesFocusOnPress(true, false));
  assert(!TakesFocusOnPress(true, true));
  assert(!TakesFocusOnPress(false, false));
  assert(!TakesFocusOnPress(false, true));
}

void TestThePopupFitsBetweenTheWindowEdges() {
  assert(PopupMaxWidth(600, 1.0, 1.0) == 584);
  assert(PopupMaxWidth(900, 1.5, 1.5) == 584);
  assert(PopupMaxWidth(750, 1.25, 1.25) == 584);
  assert(PopupMaxWidth(1000, 1.25, 1.25) == 784);
}

void TestThePopupNeverOutgrowsChromesLimits() {
  assert(PopupMaxWidth(4000, 1.0, 1.0) == kPopupMaxWidth);
  assert(PopupMaxWidth(30, 1.0, 1.0) == kPopupMinWidth);
  assert(PopupMaxWidth(41, 1.0, 1.0) == kPopupMinWidth);
  assert(PopupMaxWidth(42, 1.0, 1.0) == 26);
}

void TestAnUnknownWindowKeepsTheDefaultLimit() {
  assert(PopupMaxWidth(0, 1.0, 1.0) == kPopupMaxWidth);
  assert(PopupMaxWidth(-10, 1.0, 1.0) == kPopupMaxWidth);
  assert(PopupMaxWidth(600, 0.0, 0.0) == kPopupMaxWidth);
  assert(PopupMaxWidth(600, -1.0, -1.0) == kPopupMaxWidth);
  assert(PopupMaxWidth(600, std::numeric_limits<double>::infinity(), 1.0) == kPopupMaxWidth);
}

void TestTheLimitFollowsTheScaleChromiumDrawsThePopupAt() {
  assert(PopupMaxWidth(600, 1.0, 1.1) == 530);
  assert(PopupMaxWidth(600, 1.0, 1.25) == 467);
  assert(PopupMaxWidth(900, 1.5, 1.65) == 530);
  assert(PopupMaxWidth(1920, 1.0, 1.1) == kPopupMaxWidth);
}

void TestAnUnknownContentScaleFallsBackToTheWindowScale() {
  assert(PopupMaxWidth(600, 1.0, 0.0) == 584);
  assert(PopupMaxWidth(900, 1.5, -1.0) == 584);
  assert(PopupMaxWidth(900, 1.5, std::numeric_limits<double>::quiet_NaN()) ==
         584);
}

}

int main() {
  TestAChildViewActivatesWhenItGainsKeyboardFocus();
  TestAChildViewDeactivatesWhenItLosesKeyboardFocus();
  TestOtherMessagesLeaveActivationAlone();
  TestATopLevelViewKeepsChromiumsOwnActivation();
  TestAPressTakesFocusOnlyForAChildViewWithoutIt();
  TestThePopupFitsBetweenTheWindowEdges();
  TestThePopupNeverOutgrowsChromesLimits();
  TestAnUnknownWindowKeepsTheDefaultLimit();
  TestTheLimitFollowsTheScaleChromiumDrawsThePopupAt();
  TestAMovedOrResizedViewRefreshesItsScale();
  TestTheLimitIsRecomputedWhenChromiumsScaleChanges();
  TestAnUnknownContentScaleFallsBackToTheWindowScale();
  std::cout << "extension_view_policy_test: all assertions passed\n";
  return 0;
}
