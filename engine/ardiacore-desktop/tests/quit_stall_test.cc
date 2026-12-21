#include <algorithm>
#include <array>
#include <cstdint>
#include <iostream>
#include <string_view>
#include <vector>

#include "ardia/desktop/ac_desktop_quit_stall.h"

namespace desktop = ardia::desktop;
using desktop::CommittedQuitStall;
using desktop::CommittedQuitState;
using desktop::kCommittedQuitStallCheckMs;
using desktop::kCommittedQuitStallLimitMs;
using desktop::kCommittedQuitStallLongestStepMs;

namespace {

int failures = 0;
int checks = 0;
int tests = 0;

void Expect(bool ok, std::string_view what, int line) {
  ++checks;
  if (ok) return;
  ++failures;
  std::cerr << "quit_stall_test.cc:" << line << ": expected " << what << "\n";
}

#define EXPECT(condition) Expect((condition), #condition, __LINE__)

CommittedQuitState Waiting(uint64_t open) { return {.dialog_waiting = true, .open = open}; }
CommittedQuitState Quiet(uint64_t open) { return {.dialog_waiting = false, .open = open}; }

int TicksUntilExit(CommittedQuitStall& stall, const CommittedQuitState& state, int limit) {
  for (int tick = 1; tick <= limit; ++tick) {
    if (stall.Advance(kCommittedQuitStallCheckMs, state)) return tick;
  }
  return 0;
}

void TestAStalledQuitExitsAtTheBoundOnce() {
  ++tests;
  CommittedQuitStall stall;
  stall.Commit(Quiet(3));
  const int ticks = static_cast<int>(kCommittedQuitStallLimitMs / kCommittedQuitStallCheckMs);
  EXPECT(TicksUntilExit(stall, Quiet(3), ticks * 4) == ticks);
  EXPECT(!stall.counting());
  EXPECT(TicksUntilExit(stall, Quiet(3), ticks * 4) == 0);
}

void TestAWaitingDialogIsNeverCutShort() {
  ++tests;
  CommittedQuitStall stall;
  stall.Commit(Quiet(2));
  const int ticks = static_cast<int>(kCommittedQuitStallLimitMs / kCommittedQuitStallCheckMs);
  EXPECT(TicksUntilExit(stall, Quiet(2), ticks - 1) == 0);
  EXPECT(stall.stalled_ms() == kCommittedQuitStallLimitMs - kCommittedQuitStallCheckMs);
  const int an_hour = static_cast<int>(3600 * 1000 / kCommittedQuitStallCheckMs);
  EXPECT(TicksUntilExit(stall, Waiting(2), an_hour) == 0);
  EXPECT(stall.counting());
  EXPECT(stall.stalled_ms() == 0);
  EXPECT(TicksUntilExit(stall, Quiet(2), ticks - 1) == 0);
  EXPECT(stall.Advance(kCommittedQuitStallCheckMs, Quiet(2)));
}

void TestClosingProgressRestartsTheCount() {
  ++tests;
  CommittedQuitStall stall;
  stall.Commit(Quiet(40));
  for (uint64_t open = 40; open > 1; --open) {
    for (int tick = 0; tick < 30; ++tick) {
      EXPECT(!stall.Advance(kCommittedQuitStallCheckMs, Quiet(open)));
    }
  }
  EXPECT(stall.counting());
  const int ticks = static_cast<int>(kCommittedQuitStallLimitMs / kCommittedQuitStallCheckMs);
  EXPECT(TicksUntilExit(stall, Quiet(1), ticks * 2) == ticks + 1);
}

void TestBeforeUnloadAnswersRestartTheCount() {
  ++tests;
  CommittedQuitStall stall;
  stall.Commit({.dialog_waiting = false, .open = 31, .answered = 0});
  uint64_t answered = 0;
  for (int tick = 1; tick <= 60; ++tick) {
    if (tick % 2 == 0 && answered < 30) ++answered;
    EXPECT(!stall.Advance(kCommittedQuitStallCheckMs, {.dialog_waiting = false, .open = 31, .answered = answered}));
  }
  EXPECT(stall.counting());
  const int ticks = static_cast<int>(kCommittedQuitStallLimitMs / kCommittedQuitStallCheckMs);
  int exited_at = 0;
  for (int tick = 1; tick <= ticks * 2 && !exited_at; ++tick) {
    if (stall.Advance(kCommittedQuitStallCheckMs, {.dialog_waiting = false, .open = 31, .answered = answered})) {
      exited_at = tick;
    }
  }
  EXPECT(answered == 30);
  EXPECT(exited_at == ticks);
}

void TestANativeDownloadsPromptWaitsOnlyWhereTheHostDoesNotAsk() {
  ++tests;
  EXPECT(desktop::NativeDownloadsPromptMayWait(false, 1));
  EXPECT(desktop::NativeDownloadsPromptMayWait(false, 12));
  EXPECT(!desktop::NativeDownloadsPromptMayWait(false, 0));
  EXPECT(!desktop::NativeDownloadsPromptMayWait(true, 3));
  EXPECT(!desktop::NativeDownloadsPromptMayWait(true, 0));
}

void TestASleepOrClockJumpCountsAsOneStep() {
  ++tests;
  CommittedQuitStall stall;
  stall.Commit(Quiet(1));
  EXPECT(!stall.Advance(int64_t{60} * 60 * 1000, Quiet(1)));
  EXPECT(stall.stalled_ms() == kCommittedQuitStallLongestStepMs);
  EXPECT(!stall.Advance(-5000, Quiet(1)));
  EXPECT(stall.stalled_ms() == kCommittedQuitStallLongestStepMs);
}

void TestAStoppedOrUncommittedQuitNeverExits() {
  ++tests;
  CommittedQuitStall idle;
  EXPECT(TicksUntilExit(idle, Quiet(1), 1000) == 0);
  CommittedQuitStall stall;
  stall.Commit(Quiet(1));
  EXPECT(TicksUntilExit(stall, Quiet(1), 10) == 0);
  stall.Stop();
  EXPECT(!stall.counting());
  EXPECT(TicksUntilExit(stall, Quiet(1), 1000) == 0);
  stall.Commit(Quiet(1));
  EXPECT(stall.stalled_ms() == 0);
  EXPECT(TicksUntilExit(stall, Quiet(1), 1000) ==
         static_cast<int>(kCommittedQuitStallLimitMs / kCommittedQuitStallCheckMs));
}

struct Event {
  int64_t elapsed_ms;
  bool dialog_waiting;
  bool progressed;
};

struct Model {
  bool counting = true;
  int64_t stalled_ms = 0;
  uint64_t open = 7;

  uint64_t answered = 0;

  bool Advance(const Event& event, uint64_t open_now, uint64_t answered_now) {
    if (!counting) return false;
    if (event.dialog_waiting || open_now != open || answered_now != answered) {
      open = open_now;
      answered = answered_now;
      stalled_ms = 0;
      return false;
    }
    stalled_ms += std::clamp<int64_t>(event.elapsed_ms, 0, kCommittedQuitStallLongestStepMs);
    if (stalled_ms < kCommittedQuitStallLimitMs) return false;
    counting = false;
    return true;
  }
};

void TestEveryShortSequenceMatchesTheModel() {
  ++tests;
  constexpr std::array<int64_t, 6> kElapsed = {-1, 0, kCommittedQuitStallCheckMs,
                                               kCommittedQuitStallLongestStepMs, 9 * 1000,
                                               int64_t{24} * 3600 * 1000};
  std::vector<Event> alphabet;
  for (int64_t elapsed : kElapsed) {
    for (bool dialog : {false, true}) {
      for (bool progressed : {false, true}) alphabet.push_back({elapsed, dialog, progressed});
    }
  }
  constexpr int kLength = 4;
  const size_t combinations = alphabet.size() * alphabet.size() * alphabet.size() * alphabet.size();
  int walked = 0;
  for (size_t code = 0; code < combinations; ++code) {
    CommittedQuitStall stall;
    stall.Commit(Quiet(7));
    for (int burn = 0; burn < 36; ++burn) stall.Advance(kCommittedQuitStallCheckMs, Quiet(7));
    Model model;
    model.stalled_ms = 36 * kCommittedQuitStallCheckMs;
    uint64_t open = 7;
    uint64_t answered = 0;
    int exits = 0;
    size_t rest = code;
    for (int step = 0; step < kLength; ++step) {
      const Event& event = alphabet[rest % alphabet.size()];
      rest /= alphabet.size();
      if (event.progressed && step % 2 == 0) --open;
      if (event.progressed && step % 2 == 1) ++answered;
      const bool exited = stall.Advance(event.elapsed_ms, {event.dialog_waiting, open, answered});
      const bool expected = model.Advance(event, open, answered);
      if (exited != expected || stall.counting() != model.counting) {
        Expect(false, "the stall to match the model on every step", __LINE__);
        std::cerr << "  sequence " << code << " step " << step << "\n";
      }
      if (exited && event.dialog_waiting) Expect(false, "no exit while a dialog waits", __LINE__);
      exits += exited ? 1 : 0;
    }
    if (exits > 1) Expect(false, "at most one exit per committed quit", __LINE__);
    ++walked;
  }
  EXPECT(walked == static_cast<int>(combinations));
}

}

int main() {
  TestAStalledQuitExitsAtTheBoundOnce();
  TestAWaitingDialogIsNeverCutShort();
  TestClosingProgressRestartsTheCount();
  TestBeforeUnloadAnswersRestartTheCount();
  TestANativeDownloadsPromptWaitsOnlyWhereTheHostDoesNotAsk();
  TestASleepOrClockJumpCountsAsOneStep();
  TestAStoppedOrUncommittedQuitNeverExits();
  TestEveryShortSequenceMatchesTheModel();
  std::cout << tests << " tests, " << checks << " checks, " << failures << " failures\n";
  return failures == 0 ? 0 : 1;
}
