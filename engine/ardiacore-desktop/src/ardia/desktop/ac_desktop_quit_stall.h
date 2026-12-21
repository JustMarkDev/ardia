#ifndef ARDIA_DESKTOP_AC_DESKTOP_QUIT_STALL_H_
#define ARDIA_DESKTOP_AC_DESKTOP_QUIT_STALL_H_

#include <algorithm>
#include <cstdint>

namespace ardia::desktop {

inline constexpr int64_t kCommittedQuitStallLimitMs = 10000;
inline constexpr int64_t kCommittedQuitStallCheckMs = 250;
inline constexpr int64_t kCommittedQuitStallLongestStepMs =
    2 * kCommittedQuitStallCheckMs;

struct CommittedQuitState {
  bool dialog_waiting = false;
  uint64_t open = 0;
  uint64_t answered = 0;
};

inline bool NativeDownloadsPromptMayWait(bool host_asks_itself,
                                         int blocking_downloads) {
  return !host_asks_itself && blocking_downloads > 0;
}

class CommittedQuitStall {
 public:
  void Commit(const CommittedQuitState& state) {
    counting_ = true;
    stalled_ms_ = 0;
    open_ = state.open;
    answered_ = state.answered;
  }

  void Stop() {
    counting_ = false;
    stalled_ms_ = 0;
  }

  bool counting() const { return counting_; }
  int64_t stalled_ms() const { return stalled_ms_; }

  bool Advance(int64_t elapsed_ms, const CommittedQuitState& state) {
    if (!counting_) {
      return false;
    }
    if (state.dialog_waiting || state.open != open_ ||
        state.answered != answered_) {
      open_ = state.open;
      answered_ = state.answered;
      stalled_ms_ = 0;
      return false;
    }
    stalled_ms_ +=
        std::clamp<int64_t>(elapsed_ms, 0, kCommittedQuitStallLongestStepMs);
    if (stalled_ms_ < kCommittedQuitStallLimitMs) {
      return false;
    }
    counting_ = false;
    return true;
  }

 private:
  bool counting_ = false;
  int64_t stalled_ms_ = 0;
  uint64_t open_ = 0;
  uint64_t answered_ = 0;
};

}

#endif
