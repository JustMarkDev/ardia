#include <cstdlib>
#include <iostream>
#include <map>
#include <optional>
#include <set>
#include <string_view>
#include <utility>
#include <vector>

#include "ardia/desktop/ac_desktop_extension_windows_policy.h"

namespace windows = ardia::desktop_extension_windows;
using windows::Change;
using windows::Event;
using windows::HostedTab;
using windows::Membership;
using windows::OpenerHostsTheNewTab;
using windows::Snapshot;
using windows::WindowKey;
using windows::kNoTab;
using windows::kNoWindow;

namespace {

int failures = 0;
int checks = 0;

void Expect(bool ok, std::string_view what, int line) {
  ++checks;
  if (ok) return;
  ++failures;
  std::cerr << "extension_windows_test.cc:" << line << ": expected " << what << "\n";
}

#define EXPECT(condition) Expect((condition), #condition, __LINE__)

using Placed = std::map<WindowKey, std::vector<int>>;

void UnlistedTabsFollowTheirParentInCreationOrder() {
  Membership membership;
  const Placed placed = membership.Place({{.tab = 30, .parent = 7, .profile = 1},
                                          {.tab = 10, .parent = 7, .profile = 1},
                                          {.tab = 20, .parent = 8, .profile = 1},
                                          {.tab = 40, .parent = 0, .profile = 1}});
  EXPECT((placed == Placed{{{7, 1}, {10, 30}}, {{8, 1}, {20}}}));
}

void AListOrdersItsTabsAndNewTabsGoAfterIt() {
  Membership membership;
  membership.SetList(7, {30, 10, 99});
  const Placed placed = membership.Place({{.tab = 10, .parent = 7, .profile = 1},
                                          {.tab = 30, .parent = 7, .profile = 1},
                                          {.tab = 50, .parent = 7, .profile = 1},
                                          {.tab = 45, .parent = 7, .profile = 1}});
  EXPECT((placed == Placed{{{7, 1}, {30, 10, 45, 50}}}));
}

void ANewTabWaitingForTheAppLandsBeforeTheTabItWasPlacedBefore() {
  Membership membership;
  membership.SetList(7, {10, 20});
  const Placed placed =
      membership.Place({{.tab = 10, .parent = 7, .profile = 1},
                        {.tab = 20, .parent = 7, .profile = 1},
                        {.tab = 30, .parent = 7, .profile = 1, .before = 10},
                        {.tab = 40, .parent = 7, .profile = 1, .before = 99}});
  EXPECT((placed == Placed{{{7, 1}, {30, 10, 20, 40}}}));
}

void ACreatedTabTheAppHasNotSelectedYetIsActive() {
  EXPECT(windows::ChooseActive({30, 10, 20}, {10}, 30) == 30);
  EXPECT(windows::ChooseActive({10, 20}, {10}, 30) == 10);
}

void TheLastListNamingATabWinsOverItsParent() {
  Membership membership;
  membership.SetList(7, {10, 20});
  membership.SetList(8, {20});
  Placed placed = membership.Place({{.tab = 10, .parent = 7, .profile = 1},
                                    {.tab = 20, .parent = 7, .profile = 1}});
  EXPECT((placed == Placed{{{7, 1}, {10}}, {{8, 1}, {20}}}));
  membership.SetList(8, {});
  placed = membership.Place({{.tab = 10, .parent = 7, .profile = 1},
                             {.tab = 20, .parent = 7, .profile = 1}});
  EXPECT((placed == Placed{{{7, 1}, {10, 20}}}));
  membership.SetList(8, {20});
  membership.Forget(8);
  placed = membership.Place({{.tab = 10, .parent = 7, .profile = 1},
                             {.tab = 20, .parent = 8, .profile = 1}});
  EXPECT((placed == Placed{{{7, 1}, {10}}, {{8, 1}, {20}}}));
}

void ProfilesSplitAnAppWindowKeepingTheListOrder() {
  Membership membership;
  membership.SetList(7, {4, 1, 3, 2});
  const Placed placed = membership.Place({{.tab = 1, .parent = 7, .profile = 1},
                                          {.tab = 2, .parent = 7, .profile = 2},
                                          {.tab = 3, .parent = 7, .profile = 1},
                                          {.tab = 4, .parent = 7, .profile = 2}});
  EXPECT((placed == Placed{{{7, 1}, {1, 3}}, {{7, 2}, {4, 2}}}));
}

void DuplicatesInAListCountOnce() {
  Membership membership;
  membership.SetList(7, {1, 1, 2, kNoTab});
  const Placed placed = membership.Place({{.tab = 1, .parent = 7, .profile = 1},
                                          {.tab = 2, .parent = 7, .profile = 1}});
  EXPECT((placed == Placed{{{7, 1}, {1, 2}}}));
}

void AReservedWindowStaysListedUntilTheWindowGoes() {
  Membership membership;
  membership.Reserve(9, 1);
  EXPECT(membership.Place({}).empty());
  membership.SetList(7, {});
  membership.Reserve(7, 1);
  EXPECT((membership.Place({}) == Placed{{{7, 1}, {}}}));
  EXPECT((membership.Place({{.tab = 5, .parent = 8, .profile = 2}}) ==
          Placed{{{7, 1}, {}}, {{8, 2}, {5}}}));
  membership.SetList(7, {5});
  EXPECT((membership.Place({{.tab = 5, .parent = 8, .profile = 1}}) ==
          Placed{{{7, 1}, {5}}}));
  membership.SetList(7, {});
  EXPECT((membership.Place({}) == Placed{{{7, 1}, {}}}));
  membership.Reserve(7, 2);
  membership.Forget(7);
  EXPECT(membership.Place({}).empty());
}

void TheShownTabIsActiveElseTheFirst() {
  EXPECT(windows::ChooseActive({1, 2, 3}, {}) == 1);
  EXPECT(windows::ChooseActive({1, 2, 3}, {3}) == 3);
  EXPECT(windows::ChooseActive({1, 2, 3}, {2, 9}) == 2);
  EXPECT(windows::ChooseActive({1, 2, 3}, {3, 2}) == 2);
  EXPECT(windows::ChooseActive({}, {3}) == kNoTab);
}

void TheAppsSelectedTabIsActiveWhenListed() {
  EXPECT(windows::ChooseActive({1, 2, 3}, {3}, 2) == 2);
  EXPECT(windows::ChooseActive({1, 2, 3}, {}, 3) == 3);
  EXPECT(windows::ChooseActive({1, 2, 3}, {1, 3}, 2) == 2);
  EXPECT(windows::ChooseActive({1, 3}, {3}, 2) == 3);
  EXPECT(windows::ChooseActive({1, 3}, {}, 2) == 1);
  EXPECT(windows::ChooseActive({1, 2, 3}, {3}, kNoTab) == 3);
  EXPECT(windows::ChooseActive({}, {3}, 3) == kNoTab);
  EXPECT((windows::PreferredTabs({1, 3}, 2) == std::vector<int>{2, 3, 1}));
  EXPECT((windows::PreferredTabs({1, 3}) == std::vector<int>{3, 1}));
  EXPECT(windows::PreferredTabs({}).empty());
}

void SelectingAnAppDrawnTabActivatesItWhileTheShownOneStays() {
  const std::vector<int> tabs = {1, 2};
  const std::vector<int> shown = {1};
  Snapshot before;
  before.windows.push_back(
      {.id = 5, .tabs = tabs, .active = windows::ChooseActive(tabs, shown, 1)});
  Snapshot after;
  after.windows.push_back(
      {.id = 5, .tabs = tabs, .active = windows::ChooseActive(tabs, shown, 2)});
  EXPECT((windows::Diff(before, after) ==
          std::vector<Event>{
              {.change = Change::kActivated, .window = 5, .tab = 2, .previous_tab = 1},
              {.change = Change::kHighlighted, .window = 5, .tab = 2}}));
  Snapshot back;
  back.windows.push_back(
      {.id = 5, .tabs = tabs, .active = windows::ChooseActive(tabs, shown, 1)});
  EXPECT((windows::Diff(after, back) ==
          std::vector<Event>{
              {.change = Change::kActivated, .window = 5, .tab = 1, .previous_tab = 2},
              {.change = Change::kHighlighted, .window = 5, .tab = 1}}));
}

Snapshot One(int window, std::vector<int> tabs, int active, int focused = kNoWindow) {
  Snapshot snapshot;
  snapshot.windows.push_back({.id = window, .tabs = std::move(tabs), .active = active});
  snapshot.focused = focused;
  return snapshot;
}

void NothingChangedSaysNothing() {
  EXPECT(windows::Diff(One(5, {1, 2}, 1, 5), One(5, {1, 2}, 1, 5)).empty());
}

void ANewWindowComesFirstAndItsActiveTabIsAnnounced() {
  const std::vector<Event> events = windows::Diff(Snapshot{}, One(5, {1}, 1, 5));
  EXPECT((events == std::vector<Event>{
              {.change = Change::kWindowCreated, .window = 5},
              {.change = Change::kActivated, .window = 5, .tab = 1},
              {.change = Change::kHighlighted, .window = 5, .tab = 1},
              {.change = Change::kFocusChanged, .window = 5}}));
}

void CreatedAndClosedTabsMoveNothing() {
  EXPECT(windows::Diff(One(5, {1, 2, 3}, 1), One(5, {9, 1, 3, 8}, 1)).empty());
}

void ActivationCarriesThePreviousTabWhileItIsOpen() {
  std::vector<Event> events = windows::Diff(One(5, {1, 2}, 1), One(5, {1, 2}, 2));
  EXPECT((events == std::vector<Event>{
              {.change = Change::kActivated, .window = 5, .tab = 2, .previous_tab = 1},
              {.change = Change::kHighlighted, .window = 5, .tab = 2}}));
  events = windows::Diff(One(5, {1, 2}, 1), One(5, {2}, 2));
  EXPECT((events == std::vector<Event>{
              {.change = Change::kActivated, .window = 5, .tab = 2},
              {.change = Change::kHighlighted, .window = 5, .tab = 2}}));
}

void AReorderMovesOnlyTheDraggedTab() {
  std::vector<Event> events = windows::Diff(One(5, {1, 2, 3, 4}, 1), One(5, {1, 3, 4, 2}, 1));
  EXPECT((events == std::vector<Event>{
              {.change = Change::kMoved, .window = 5, .tab = 2, .index = 1, .to_index = 3}}));
  events = windows::Diff(One(5, {1, 2, 3, 4}, 1), One(5, {4, 1, 2, 3}, 1));
  EXPECT((events == std::vector<Event>{
              {.change = Change::kMoved, .window = 5, .tab = 4, .index = 3, .to_index = 0}}));
}

std::vector<int> ReplayMoves(std::vector<int> tabs, const std::vector<Event>& events) {
  for (const Event& event : events) {
    if (event.change != Change::kMoved) {
      continue;
    }
    EXPECT(event.index >= 0 && static_cast<size_t>(event.index) < tabs.size());
    EXPECT(tabs[static_cast<size_t>(event.index)] == event.tab);
    tabs.erase(tabs.begin() + event.index);
    tabs.insert(tabs.begin() + event.to_index, event.tab);
  }
  return tabs;
}

void MovesOfSeveralTabsReplayToTheFinalOrder() {
  const std::vector<std::vector<int>> orders = {
      {2, 4, 3, 1}, {4, 3, 2, 1}, {3, 1, 4, 2}, {1, 4, 2, 3}, {2, 1, 4, 3}};
  for (const std::vector<int>& order : orders) {
    const std::vector<Event> events =
        windows::Diff(One(5, {1, 2, 3, 4}, 1), One(5, order, 1));
    EXPECT(ReplayMoves({1, 2, 3, 4}, events) == order);
  }
}

std::vector<int> ReplayWindow(int window, std::vector<int> tabs, const std::vector<Event>& events) {
  for (const Event& event : events) {
    if (event.window != window) {
      continue;
    }
    if (event.change == Change::kDetached || event.change == Change::kMoved) {
      EXPECT(event.index >= 0 && static_cast<size_t>(event.index) < tabs.size());
      EXPECT(tabs[static_cast<size_t>(event.index)] == event.tab);
      tabs.erase(tabs.begin() + event.index);
    }
    if (event.change == Change::kAttached) {
      tabs.insert(tabs.begin() + event.index, event.tab);
    }
    if (event.change == Change::kMoved) {
      tabs.insert(tabs.begin() + event.to_index, event.tab);
    }
  }
  return tabs;
}

void DetachesAndAttachesReplayAgainstTheOrderBetweenThem() {
  Snapshot before;
  before.windows = {{.id = 5, .tabs = {7, 1, 8}, .active = 7}, {.id = 6, .tabs = {2, 3}, .active = 2}};
  Snapshot after;
  after.windows = {{.id = 5, .tabs = {7}, .active = 7}, {.id = 6, .tabs = {3, 1, 8, 2}, .active = 2}};
  const std::vector<Event> events = windows::Diff(before, after);
  EXPECT(ReplayWindow(5, {7, 1, 8}, events) == std::vector<int>({7}));
  EXPECT(ReplayWindow(6, {2, 3}, events) == std::vector<int>({3, 1, 8, 2}));
  before.windows = {{.id = 5, .tabs = {10, 11}, .active = 10}, {.id = 6, .tabs = {12}, .active = 12}};
  after.windows = {{.id = 5, .tabs = {11, 12, 10}, .active = 10}, {.id = 6, .tabs = {}, .active = kNoTab}};
  const std::vector<Event> joined = windows::Diff(before, after);
  EXPECT(ReplayWindow(5, {10, 11}, joined) == std::vector<int>({11, 12, 10}));
  before.windows = {{.id = 5, .tabs = {1, 2}, .active = 1}, {.id = 6, .tabs = {3}, .active = 3}};
  after.windows = {{.id = 5, .tabs = {2, 3, 1}, .active = 1}, {.id = 6, .tabs = {}, .active = kNoTab}};
  EXPECT(ReplayWindow(5, {1, 2}, windows::Diff(before, after)) == std::vector<int>({2, 3, 1}));
}

std::map<int, std::vector<int>> ReplayAll(const Snapshot& before, const Snapshot& after,
                                          const std::vector<Event>& events) {
  std::map<int, std::vector<int>> windows_now;
  for (const auto& window : before.windows) {
    for (int tab : window.tabs) {
      if (after.Locate(tab).first != kNoWindow) {
        windows_now[window.id].push_back(tab);
      }
    }
  }
  for (const Event& event : events) {
    std::vector<int>& tabs = windows_now[event.window];
    if (event.change == Change::kDetached || event.change == Change::kMoved) {
      EXPECT(event.index >= 0 && static_cast<size_t>(event.index) < tabs.size());
      EXPECT(tabs[static_cast<size_t>(event.index)] == event.tab);
      tabs.erase(tabs.begin() + event.index);
    }
    if (event.change == Change::kAttached) {
      EXPECT(event.index >= 0 && static_cast<size_t>(event.index) <= tabs.size());
      tabs.insert(tabs.begin() + event.index, event.tab);
    }
    if (event.change == Change::kMoved) {
      tabs.insert(tabs.begin() + event.to_index, event.tab);
    }
  }
  return windows_now;
}

void TabsTradedBetweenWindowsReplayEverywhere() {
  const std::vector<std::pair<std::vector<windows::WindowState>, std::vector<windows::WindowState>>> cases = {
      {{{.id = 5, .tabs = {1, 2}}, {.id = 6, .tabs = {3}}}, {{.id = 5, .tabs = {2, 3}}, {.id = 6, .tabs = {1}}}},
      {{{.id = 5, .tabs = {1, 2}}, {.id = 6, .tabs = {3, 4}}}, {{.id = 5, .tabs = {3, 2}}, {.id = 6, .tabs = {1, 4}}}},
      {{{.id = 5, .tabs = {1, 2, 3}}, {.id = 6, .tabs = {4, 5}}}, {{.id = 5, .tabs = {5, 1, 4}}, {.id = 6, .tabs = {3, 2}}}},
      {{{.id = 5, .tabs = {1, 2}}, {.id = 6, .tabs = {3}}}, {{.id = 5, .tabs = {2, 3, 1}}, {.id = 6, .tabs = {}}}},
  };
  for (const auto& [from, to] : cases) {
    Snapshot before;
    before.windows = from;
    Snapshot after;
    after.windows = to;
    const std::map<int, std::vector<int>> replayed = ReplayAll(before, after, windows::Diff(before, after));
    for (const windows::WindowState& window : to) {
      auto found = replayed.find(window.id);
      EXPECT(found != replayed.end() && found->second == window.tabs);
    }
  }
}

void AMoveAcrossWindowsDetachesThenAttachesOnce() {
  Snapshot before;
  before.windows = {{.id = 5, .tabs = {1, 2}, .active = 2}, {.id = 6, .tabs = {3}, .active = 3}};
  before.focused = 5;
  Snapshot after;
  after.windows = {{.id = 5, .tabs = {1}, .active = 1}, {.id = 6, .tabs = {3, 2}, .active = 2}};
  after.focused = 6;
  const std::vector<Event> events = windows::Diff(before, after);
  EXPECT((events == std::vector<Event>{
              {.change = Change::kDetached, .window = 5, .tab = 2, .index = 1},
              {.change = Change::kAttached, .window = 6, .tab = 2, .index = 1},
              {.change = Change::kActivated, .window = 5, .tab = 1, .previous_tab = 2},
              {.change = Change::kHighlighted, .window = 5, .tab = 1},
              {.change = Change::kActivated, .window = 6, .tab = 2, .previous_tab = 3},
              {.change = Change::kHighlighted, .window = 6, .tab = 2},
              {.change = Change::kFocusChanged, .window = 6}}));
}

void MovingTheLastTabOutRemovesTheWindowAfterTheTabEvents() {
  Snapshot before;
  before.windows = {{.id = 5, .tabs = {1}, .active = 1}, {.id = 6, .tabs = {3}, .active = 3}};
  before.focused = 5;
  const std::vector<Event> events = windows::Diff(before, One(6, {3, 1}, 3, 6));
  EXPECT((events == std::vector<Event>{
              {.change = Change::kDetached, .window = 5, .tab = 1, .index = 0},
              {.change = Change::kAttached, .window = 6, .tab = 1, .index = 1},
              {.change = Change::kWindowRemoved, .window = 5},
              {.change = Change::kFocusChanged, .window = 6}}));
}

void LosingFocusEverywhereSaysNone() {
  const std::vector<Event> events = windows::Diff(One(5, {1}, 1, 5), One(5, {1}, 1));
  EXPECT((events == std::vector<Event>{{.change = Change::kFocusChanged, .window = kNoWindow}}));
}

void ATabArrivingFromOutsideIsAttached() {
  const std::vector<Event> events = windows::Diff(One(5, {1}, 1), One(5, {1, 7}, 1), {7});
  EXPECT((events == std::vector<Event>{
              {.change = Change::kAttached, .window = 5, .tab = 7, .index = 1}}));
}

void AMoveIndexNamesTheTabItLandsBefore() {
  EXPECT(windows::BeforeTab({1, 2, 3, 4}, {4}, 0) == 1);
  EXPECT(windows::BeforeTab({1, 2, 3, 4}, {1}, 2) == 4);
  EXPECT(windows::BeforeTab({1, 2, 3, 4}, {1}, 3) == kNoTab);
  EXPECT(windows::BeforeTab({1, 2, 3, 4}, {2, 3}, 1) == 4);
  EXPECT(windows::BeforeTab({1, 2}, {9, 8}, 1) == 2);
  EXPECT(windows::BeforeTab({1, 2}, {9}, -1) == kNoTab);
  EXPECT(windows::BeforeTab({}, {9}, 0) == kNoTab);
}

void TheIncreasingRunIsTheLongest() {
  const std::vector<size_t> run = windows::LongestIncreasingRun({3, 0, 1, 4, 2});
  EXPECT((run == std::vector<size_t>{1, 2, 4}));
  EXPECT(windows::LongestIncreasingRun({}).empty());
  EXPECT((windows::LongestIncreasingRun({2, 1, 0}).size() == 1));
}

bool IsAppWindow(int window) {
  return window == 5 || window == 6;
}

void AMoveToTheCurrentWindowResolvesItBeforeGrouping() {
  const std::vector<windows::TabIn> tabs = {{.tab = 1, .window = 5}, {.tab = 2, .window = 5}};
  windows::MovePlan plan = windows::PlanMoves(tabs, windows::kCurrentWindow, 6, IsAppWindow);
  EXPECT(plan.ours && !plan.refused);
  EXPECT((plan.groups == std::vector<std::pair<int, std::vector<int>>>{{6, {1, 2}}}));
  plan = windows::PlanMoves(tabs, windows::kCurrentWindow, kNoWindow, IsAppWindow);
  EXPECT(plan.ours && plan.refused && plan.groups.empty());
  plan = windows::PlanMoves({{.tab = 1, .window = 5}, {.tab = 3, .window = 6}}, std::nullopt, kNoWindow,
                            IsAppWindow);
  EXPECT((plan.groups == std::vector<std::pair<int, std::vector<int>>>{{5, {1}}, {6, {3}}}));
  plan = windows::PlanMoves({{.tab = 1, .window = 5}, {.tab = 9, .window = kNoWindow}}, 6, kNoWindow,
                            IsAppWindow);
  EXPECT(plan.ours && plan.refused);
  plan = windows::PlanMoves({{.tab = 9, .window = kNoWindow}}, windows::kCurrentWindow, kNoWindow, IsAppWindow);
  EXPECT(!plan.ours && !plan.refused);
  plan = windows::PlanMoves({{.tab = 1, .window = 5}}, 7, kNoWindow, IsAppWindow);
  EXPECT(plan.ours && plan.refused);
}

void ANewUnpinnedTabAtAPinnedIndexLandsAfterThePinnedTabs() {
  EXPECT(windows::UnpinnedBefore({1, 2, 3}, 1, 0) == 2);
  EXPECT(windows::UnpinnedBefore({1, 2, 3}, 2, 1) == 3);
  EXPECT(windows::UnpinnedBefore({1, 2, 3}, 1, 2) == 3);
  EXPECT(windows::UnpinnedBefore({1, 2, 3}, 1, 3) == kNoTab);
  EXPECT(windows::UnpinnedBefore({1, 2, 3}, 0, 0) == 1);
  EXPECT(windows::UnpinnedBefore({1, 2}, 2, 0) == kNoTab);
  EXPECT(windows::UnpinnedBefore({1, 2}, 5, 0) == kNoTab);
  EXPECT(windows::UnpinnedBefore({1, 2}, 1, -1) == kNoTab);
  Membership membership;
  membership.SetList(7, {1, 2});
  const int before = windows::UnpinnedBefore({1, 2}, 1, 0);
  const Placed projected = membership.Place({{.tab = 1, .parent = 7, .profile = 1},
                                             {.tab = 2, .parent = 7, .profile = 1},
                                             {.tab = 3, .parent = 7, .profile = 1, .before = before}});
  EXPECT((projected == Placed{{{7, 1}, {1, 3, 2}}}));
  EXPECT(windows::Diff(One(5, projected.at({7, 1}), 3), One(5, {1, 3, 2}, 3)).empty());
}

void FocusOnANativeWindowSaysNothingUntilAnArdiaWindowTakesItBack() {
  EXPECT(windows::Diff(One(5, {1}, 1, 5), One(5, {1}, 1, windows::kFocusElsewhere)).empty());
  EXPECT(windows::Diff(One(5, {1}, 1, windows::kFocusElsewhere), One(5, {1}, 1)).empty());
  EXPECT((windows::Diff(One(5, {1}, 1, windows::kFocusElsewhere), One(5, {1}, 1, 5)) ==
          std::vector<Event>{{.change = Change::kFocusChanged, .window = 5}}));
  EXPECT((windows::Diff(One(5, {1}, 1), One(5, {1}, 1, windows::kFocusElsewhere))).empty());
}

}

void ABackgroundOpenerHostsANewTabOnlyInItsOwnWindow() {
  EXPECT(OpenerHostsTheNewTab(4, 4));
  EXPECT(!OpenerHostsTheNewTab(4, 5));
  EXPECT(!OpenerHostsTheNewTab(kNoWindow, kNoWindow));
}

int main() {
  UnlistedTabsFollowTheirParentInCreationOrder();
  AListOrdersItsTabsAndNewTabsGoAfterIt();
  ANewTabWaitingForTheAppLandsBeforeTheTabItWasPlacedBefore();
  ACreatedTabTheAppHasNotSelectedYetIsActive();
  TheLastListNamingATabWinsOverItsParent();
  ProfilesSplitAnAppWindowKeepingTheListOrder();
  DuplicatesInAListCountOnce();
  AReservedWindowStaysListedUntilTheWindowGoes();
  TheShownTabIsActiveElseTheFirst();
  TheAppsSelectedTabIsActiveWhenListed();
  SelectingAnAppDrawnTabActivatesItWhileTheShownOneStays();
  NothingChangedSaysNothing();
  ANewWindowComesFirstAndItsActiveTabIsAnnounced();
  CreatedAndClosedTabsMoveNothing();
  ActivationCarriesThePreviousTabWhileItIsOpen();
  AReorderMovesOnlyTheDraggedTab();
  MovesOfSeveralTabsReplayToTheFinalOrder();
  DetachesAndAttachesReplayAgainstTheOrderBetweenThem();
  TabsTradedBetweenWindowsReplayEverywhere();
  AMoveAcrossWindowsDetachesThenAttachesOnce();
  MovingTheLastTabOutRemovesTheWindowAfterTheTabEvents();
  LosingFocusEverywhereSaysNone();
  ATabArrivingFromOutsideIsAttached();
  TheIncreasingRunIsTheLongest();
  AMoveIndexNamesTheTabItLandsBefore();
  ABackgroundOpenerHostsANewTabOnlyInItsOwnWindow();
  AMoveToTheCurrentWindowResolvesItBeforeGrouping();
  ANewUnpinnedTabAtAPinnedIndexLandsAfterThePinnedTabs();
  FocusOnANativeWindowSaysNothingUntilAnArdiaWindowTakesItBack();
  if (failures) {
    std::cerr << failures << " of " << checks << " checks failed\n";
    return EXIT_FAILURE;
  }
  std::cout << "ok\n";
  return EXIT_SUCCESS;
}
