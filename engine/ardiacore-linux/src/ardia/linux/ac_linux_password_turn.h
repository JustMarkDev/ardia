#ifndef ARDIA_LINUX_AC_LINUX_PASSWORD_TURN_H_
#define ARDIA_LINUX_AC_LINUX_PASSWORD_TURN_H_

#include <cstdint>
#include <map>
#include <memory>
#include <utility>
#include <vector>

#include "ardia/linux/ac_linux_password_check.h"

namespace ardia::linux_password {

enum class Next { kIgnore, kAskAgain, kCheck, kGranted, kCancelled, kUnavailable };

enum class Submission { kUnusable, kTooSoon, kNoHelper, kReady };

class PromptTurn {
 public:
  Next Submitted(Submission submission) {
    if (phase_ != Phase::kAsking) {
      return Next::kIgnore;
    }
    switch (submission) {
      case Submission::kUnusable:
      case Submission::kTooSoon:
        return Next::kAskAgain;
      case Submission::kNoHelper:
        return End(Next::kUnavailable);
      case Submission::kReady:
        phase_ = Phase::kChecking;
        ++check_;
        return Next::kCheck;
    }
    return End(Next::kUnavailable);
  }

  Next Closed() {
    return phase_ == Phase::kAsking ? End(Next::kCancelled) : Next::kIgnore;
  }

  Next CouldNotShow() {
    return phase_ == Phase::kAsking ? End(Next::kUnavailable) : Next::kIgnore;
  }

  Next Checked(uint64_t check, Verdict verdict) {
    if (phase_ != Phase::kChecking || check != check_) {
      return Next::kIgnore;
    }
    switch (verdict) {
      case Verdict::kMatch:
        return End(Next::kGranted);
      case Verdict::kMismatch:
        phase_ = Phase::kAsking;
        return Next::kAskAgain;
      case Verdict::kFailed:
        return End(Next::kUnavailable);
    }
    return End(Next::kUnavailable);
  }

  Next Withdrawn() {
    return phase_ == Phase::kEnded ? Next::kIgnore : End(Next::kCancelled);
  }

  uint64_t check() const { return check_; }
  bool ended() const { return phase_ == Phase::kEnded; }

 private:
  enum class Phase { kAsking, kChecking, kEnded };

  Next End(Next next) {
    phase_ = Phase::kEnded;
    return next;
  }

  Phase phase_ = Phase::kAsking;
  uint64_t check_ = 0;
};

template <typename Owner, typename Prompt>
class PendingPrompts {
 public:
  uint64_t NextRequest() { return ++last_request_; }

  Prompt* Open(Owner* owner, uint64_t request, std::unique_ptr<Prompt> prompt) {
    Entry& entry = entries_[owner];
    entry = Entry{request, 0, std::move(prompt)};
    return entry.prompt.get();
  }

  void AskFrom(Owner* owner, uint64_t request, uint64_t window) {
    const auto found = entries_.find(owner);
    if (window != 0 && found != entries_.end() && found->second.request == request) {
      found->second.window = window;
    }
  }

  uint64_t AskedFrom(Owner* owner) const {
    const auto found = entries_.find(owner);
    return found == entries_.end() ? 0 : found->second.window;
  }

  std::vector<std::pair<Owner*, uint64_t>> AskedFromWindow(uint64_t window) const {
    std::vector<std::pair<Owner*, uint64_t>> asked;
    for (const auto& [owner, entry] : entries_) {
      if (window != 0 && entry.window == window) {
        asked.emplace_back(owner, entry.request);
      }
    }
    return asked;
  }

  uint64_t Current(Owner* owner) const {
    const auto found = entries_.find(owner);
    return found == entries_.end() ? 0 : found->second.request;
  }

  std::unique_ptr<Prompt> Take(Owner* owner, uint64_t request) {
    const auto found = entries_.find(owner);
    if (found == entries_.end() || found->second.request != request) {
      return nullptr;
    }
    std::unique_ptr<Prompt> prompt = std::move(found->second.prompt);
    entries_.erase(found);
    return prompt;
  }

 private:
  struct Entry {
    uint64_t request = 0;
    uint64_t window = 0;
    std::unique_ptr<Prompt> prompt;
  };

  std::map<Owner*, Entry> entries_;
  uint64_t last_request_ = 0;
};

}

#endif
