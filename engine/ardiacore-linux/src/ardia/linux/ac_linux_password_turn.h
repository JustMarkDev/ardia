#ifndef ARDIA_LINUX_AC_LINUX_PASSWORD_TURN_H_
#define ARDIA_LINUX_AC_LINUX_PASSWORD_TURN_H_

#include <cstdint>
#include <map>
#include <memory>
#include <utility>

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
    entry = Entry{request, std::move(prompt)};
    return entry.prompt.get();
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
    std::unique_ptr<Prompt> prompt;
  };

  std::map<Owner*, Entry> entries_;
  uint64_t last_request_ = 0;
};

}

#endif
