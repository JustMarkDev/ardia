#include <cassert>
#include <cstdint>
#include <cstdio>
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <vector>

#include "ardia/linux/ac_linux_password_turn.h"

using namespace ardia::linux_password;

namespace {

struct Owner {};

struct Prompt {
  PromptTurn turn;
};

struct Reply {
  uint64_t request;
  uint64_t check;
  Verdict verdict;
};

enum class Kind { kOpen, kSubmit, kClose, kFailToShow, kReply, kAskFrom, kWindowGone };

struct Event {
  Kind kind;
  Submission submission = Submission::kReady;
  Verdict verdict = Verdict::kMismatch;
  size_t reply = 0;
  uint64_t window = 0;
};

struct Asked {
  std::vector<Next> answers;
  bool visible = false;
  std::optional<Reply> awaiting;
  uint64_t window = 0;
};

class Desk {
 public:
  void Apply(const Event& event) {
    switch (event.kind) {
      case Kind::kOpen: {
        if (const uint64_t older = pending_.Current(&owner_)) Finish(older, Next::kCancelled);
        const uint64_t request = pending_.NextRequest();
        live_ = pending_.Open(&owner_, request, std::make_unique<Prompt>());
        asked_[request].visible = true;
        return;
      }
      case Kind::kSubmit: {
        const uint64_t request = pending_.Current(&owner_);
        const Next next = live_->turn.Submitted(event.submission);
        asked_[request].visible = next == Next::kAskAgain;
        if (next == Next::kCheck) {
          asked_[request].awaiting = Reply{request, live_->turn.check(), Verdict::kFailed};
          sent_.push_back(*asked_[request].awaiting);
        } else if (event.submission == Submission::kNoHelper) {
          assert(next == Next::kUnavailable);
          Finish(request, next);
        } else {
          assert(next == Next::kAskAgain);
        }
        return;
      }
      case Kind::kClose:
        return End(live_->turn.Closed(), Next::kCancelled);
      case Kind::kFailToShow:
        return End(live_->turn.CouldNotShow(), Next::kUnavailable);
      case Kind::kReply:
        return Deliver(sent_[event.reply], event.verdict);
      case Kind::kAskFrom: {
        const uint64_t request = pending_.Current(&owner_);
        pending_.AskFrom(&owner_, request, event.window);
        pending_.AskFrom(&owner_, request, 0);
        pending_.AskFrom(&owner_, request + 1, event.window + 1);
        asked_[request].window = event.window;
        assert(pending_.AskedFrom(&owner_) == event.window);
        return;
      }
      case Kind::kWindowGone:
        return CloseWindow(event.window);
    }
  }

  std::vector<Event> Possible() const {
    std::vector<Event> events;
    if (opened() < 2) events.push_back({.kind = Kind::kOpen});
    const uint64_t request = pending_.Current(const_cast<Owner*>(&owner_));
    if (request && asked_.at(request).visible) {
      for (const Submission submission :
           {Submission::kUnusable, Submission::kTooSoon, Submission::kNoHelper, Submission::kReady}) {
        if (submission != Submission::kReady || sent_.size() < 3) {
          events.push_back({.kind = Kind::kSubmit, .submission = submission});
        }
      }
      if (!asked_.at(request).window) {
        for (const uint64_t window : {1, 2}) events.push_back({.kind = Kind::kAskFrom, .window = window});
      }
      events.push_back({.kind = Kind::kClose});
      events.push_back({.kind = Kind::kFailToShow});
    }
    if (request) {
      for (const uint64_t window : {0, 1, 2}) events.push_back({.kind = Kind::kWindowGone, .window = window});
    }
    for (size_t reply = 0; reply < sent_.size(); ++reply) {
      for (const Verdict verdict : {Verdict::kMatch, Verdict::kMismatch, Verdict::kFailed}) {
        events.push_back({.kind = Kind::kReply, .verdict = verdict, .reply = reply});
      }
    }
    return events;
  }

  void Check() const {
    const uint64_t current = pending_.Current(const_cast<Owner*>(&owner_));
    for (const auto& [request, asked] : asked_) {
      assert(asked.answers.size() == (request == current ? 0u : 1u));
      if (request == current) assert(asked.visible != asked.awaiting.has_value());
    }
  }

 private:
  size_t opened() const { return asked_.size(); }

  void CloseWindow(uint64_t window) {
    const uint64_t request = pending_.Current(&owner_);
    const bool asked_there = window != 0 && asked_[request].window == window;
    const auto asked = pending_.AskedFromWindow(window);
    assert(asked.size() == (asked_there ? 1u : 0u));
    if (!asked_there) return;
    assert(asked[0].first == &owner_ && asked[0].second == request);
    Finish(request, Next::kCancelled);
    assert(asked_[request].answers == std::vector<Next>{Next::kCancelled});
    assert(pending_.AskedFromWindow(window).empty());
  }

  void End(Next next, Next expected) {
    assert(next == expected);
    Finish(pending_.Current(&owner_), next);
  }

  void Deliver(const Reply& reply, Verdict verdict) {
    const uint64_t current = pending_.Current(&owner_);
    const bool awaited = reply.request == current && asked_[current].awaiting &&
                         asked_[current].awaiting->check == reply.check;
    if (reply.request != current) {
      assert(!pending_.Take(&owner_, reply.request));
      return;
    }
    const Next next = live_->turn.Checked(reply.check, verdict);
    if (!awaited) {
      assert(next == Next::kIgnore);
      return;
    }
    asked_[current].awaiting.reset();
    switch (verdict) {
      case Verdict::kMatch:
        assert(next == Next::kGranted);
        return Finish(current, next);
      case Verdict::kMismatch:
        assert(next == Next::kAskAgain);
        asked_[current].visible = true;
        return;
      case Verdict::kFailed:
        assert(next == Next::kUnavailable);
        return Finish(current, next);
    }
  }

  void Finish(uint64_t request, Next next) {
    std::unique_ptr<Prompt> prompt = pending_.Take(&owner_, request);
    assert(prompt);
    prompt->turn.Withdrawn();
    assert(prompt->turn.ended());
    assert(prompt->turn.Withdrawn() == Next::kIgnore && prompt->turn.Closed() == Next::kIgnore);
    for (const Verdict verdict : {Verdict::kMatch, Verdict::kMismatch, Verdict::kFailed}) {
      assert(prompt->turn.Checked(prompt->turn.check(), verdict) == Next::kIgnore);
    }
    assert(prompt->turn.Submitted(Submission::kReady) == Next::kIgnore);
    asked_[request].answers.push_back(next);
    asked_[request].visible = false;
    asked_[request].awaiting.reset();
    live_ = nullptr;
  }

  Owner owner_;
  PendingPrompts<Owner, Prompt> pending_;
  Prompt* live_ = nullptr;
  std::map<uint64_t, Asked> asked_;
  std::vector<Reply> sent_;
};

size_t Explore(std::vector<Event>& path, size_t depth) {
  Desk desk;
  for (const Event& event : path) desk.Apply(event);
  desk.Check();
  size_t visited = 1;
  if (path.size() == depth) return visited;
  for (const Event& event : desk.Possible()) {
    path.push_back(event);
    visited += Explore(path, depth);
    path.pop_back();
  }
  return visited;
}

}

int main() {
  std::vector<Event> path;
  const size_t visited = Explore(path, 6);
  assert(visited > 10000);
  std::printf("password turn: %zu orders\n", visited);
}
