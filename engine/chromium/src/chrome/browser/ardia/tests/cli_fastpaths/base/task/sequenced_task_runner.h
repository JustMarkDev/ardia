#pragma once
#include <memory>
#include <vector>
#include "base/functional/callback.h"
#include "base/time/time.h"
#include "base/timer/timer.h"

namespace base {

class SequencedTaskRunner {
 public:
  static SequencedTaskRunner* GetCurrentDefault() {
    (void)OneShotTimer::Queue();
    static SequencedTaskRunner runner;
    return &runner;
  }
  void PostTask(Location, OnceClosure cb) { tasks_.push_back(std::move(cb)); }
  void PostDelayedTask(Location, OnceClosure cb, TimeDelta delay) {
    auto t = std::make_unique<OneShotTimer>();
    t->Start(FROM_HERE, delay, std::move(cb));
    delayed_.push_back(std::move(t));
  }
  template <typename T>
  void DeleteSoon(Location, T* ptr) {
    tasks_.push_back([ptr]() { delete ptr; });
  }
  bool RunsTasksInCurrentSequence() const { return true; }
  size_t pending_count() const { return tasks_.size(); }
  void Drain() {
    while (!tasks_.empty()) {
      auto cur = std::move(tasks_);
      tasks_.clear();
      for (auto& cb : cur) std::move(cb).Run();
    }
  }
 private:
  std::vector<OnceClosure> tasks_;
  std::vector<std::unique_ptr<OneShotTimer>> delayed_;
};

}
