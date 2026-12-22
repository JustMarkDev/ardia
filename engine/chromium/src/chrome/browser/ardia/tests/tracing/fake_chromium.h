#pragma once

#include <cassert>
#include <cstdio>
#include <deque>
#include <functional>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <tuple>
#include <utility>

#define FROM_HERE 0

namespace fake {
inline bool on_ui_thread = true;
inline std::set<std::string> folders;
inline std::set<std::string> files;
inline std::optional<std::string> downloads;
inline std::string temp;
}

namespace base {

template <typename Signature>
class OnceCallback;

template <typename R, typename... Args>
class OnceCallback<R(Args...)> {
 public:
  OnceCallback() = default;
  template <typename F>
  OnceCallback(F f) : held_(std::make_unique<Holder<F>>(std::move(f))) {}
  R Run(Args... args) && {
    auto held = std::move(held_);
    return held->Run(std::move(args)...);
  }

 private:
  struct Base {
    virtual ~Base() = default;
    virtual R Run(Args... args) = 0;
  };
  template <typename F>
  struct Holder : Base {
    explicit Holder(F f) : f(std::move(f)) {}
    R Run(Args... args) override { return static_cast<R>(f(std::move(args)...)); }
    F f;
  };
  std::unique_ptr<Base> held_;
};

using OnceClosure = OnceCallback<void()>;

template <typename R, size_t Bound, typename... Args>
struct Unbound;
template <typename R, typename... Args>
struct Unbound<R, 0, Args...> {
  using Callback = OnceCallback<R(Args...)>;
};
template <typename R, size_t Bound, typename First, typename... Rest>
  requires(Bound > 0)
struct Unbound<R, Bound, First, Rest...> : Unbound<R, Bound - 1, Rest...> {};

template <typename R, typename... Args, typename... Bound>
auto BindOnce(R (*function)(Args...), Bound... bound) {
  return typename Unbound<R, sizeof...(Bound), Args...>::Callback(
      [function, ... bound = std::move(bound)](auto... rest) mutable {
        return function(std::move(bound)..., std::move(rest)...);
      });
}

template <typename Arg>
OnceClosure BindOnce(OnceCallback<void(Arg)> callback, Arg arg) {
  return OnceClosure([callback = std::move(callback), arg = std::move(arg)]() mutable {
    std::move(callback).Run(std::move(arg));
  });
}

template <typename F>
struct Ignoring {
  F function;
};
template <typename F>
Ignoring<F> IgnoreResult(F function) {
  return {function};
}
template <typename F, typename... Bound>
OnceClosure BindOnce(Ignoring<F> ignoring, Bound... bound) {
  return OnceClosure([ignoring, ... bound = std::move(bound)]() mutable { ignoring.function(std::move(bound)...); });
}

template <typename Arg>
std::pair<OnceCallback<void(Arg)>, OnceCallback<void(Arg)>> SplitOnceCallback(OnceCallback<void(Arg)> callback) {
  auto shared = std::make_shared<std::optional<OnceCallback<void(Arg)>>>(std::move(callback));
  auto run = [shared](Arg arg) {
    assert(shared->has_value());
    auto once = std::move(**shared);
    shared->reset();
    std::move(once).Run(std::move(arg));
  };
  return {run, run};
}

template <typename T>
class NoDestructor {
 public:
  T& operator*() { return value_; }

 private:
  T value_;
};

class TimeDelta {
 public:
  constexpr explicit TimeDelta(int ms) : ms_(ms) {}
  constexpr int InMilliseconds() const { return ms_; }

 private:
  int ms_;
};
constexpr TimeDelta Milliseconds(int ms) { return TimeDelta(ms); }

class Time {
 public:
  struct Exploded {
    int year, month, day_of_week, day_of_month, hour, minute, second, millisecond;
  };
  static Time Now() { return now; }
  void LocalExplode(Exploded* exploded) const { *exploded = local; }
  static Time now;
  Exploded local{};
};
inline Time Time::now;

template <typename... Args>
std::string StringPrintf(const char* format, Args... args) {
  char text[128];
  const int size = std::snprintf(text, sizeof(text), format, args...);
  assert(size > 0 && size < static_cast<int>(sizeof(text)));
  return text;
}

class FilePath {
 public:
  FilePath() = default;
  explicit FilePath(std::string value) : value_(std::move(value)) {}
  bool empty() const { return value_.empty(); }
  const std::string& value() const { return value_; }
  FilePath AppendASCII(std::string_view name) const { return FilePath(value_ + "/" + std::string(name)); }

 private:
  std::string value_;
};

inline bool GetTempDir(FilePath* path) {
  assert(!fake::on_ui_thread);
  *path = FilePath(fake::temp);
  return true;
}
inline bool CreateDirectory(const FilePath& path) {
  assert(!fake::on_ui_thread);
  fake::folders.insert(path.value());
  return true;
}
inline bool DeleteFile(const FilePath& path) {
  assert(!fake::on_ui_thread);
  return fake::files.erase(path.value()) == 1;
}

struct PathService {
  static bool Get(int key, FilePath* path) {
    assert(!fake::on_ui_thread && key == 1);
    if (!fake::downloads) return false;
    *path = FilePath(*fake::downloads);
    return true;
  }
};

class SequencedTaskRunner {
 public:
  static SequencedTaskRunner* GetCurrentDefault() {
    static SequencedTaskRunner runner;
    return &runner;
  }
  void PostDelayedTask(int, OnceClosure task, TimeDelta delay) {
    tasks_.emplace(clock_ + delay.InMilliseconds(), std::move(task));
  }
  void Advance(int ms) {
    const int until = clock_ + ms;
    while (!tasks_.empty() && tasks_.begin()->first <= until) {
      clock_ = tasks_.begin()->first;
      OnceClosure task = std::move(tasks_.begin()->second);
      tasks_.erase(tasks_.begin());
      std::move(task).Run();
    }
    clock_ = until;
  }

 private:
  int clock_ = 0;
  std::multimap<int, OnceClosure> tasks_;
};

struct MayBlock {};
enum class TaskPriority { USER_VISIBLE };
struct TaskTraits {
  MayBlock may_block;
  TaskPriority priority;
};

class ThreadPool {
 public:
  static void PostTaskAndReply(int, TaskTraits, OnceClosure task, OnceClosure reply) {
    queue.emplace_back(std::move(task), std::move(reply));
  }
  template <typename T>
  static void PostTaskAndReplyWithResult(int, TaskTraits, OnceCallback<T()> task, OnceCallback<void(T)> reply) {
    auto result = std::make_shared<std::optional<T>>();
    PostTaskAndReply(
        0, {}, [result, task = std::move(task)]() mutable { *result = std::move(task).Run(); },
        [result, reply = std::move(reply)]() mutable { std::move(reply).Run(std::move(**result)); });
  }
  static void RunAll() {
    while (!queue.empty()) {
      auto [task, reply] = std::move(queue.front());
      queue.pop_front();
      fake::on_ui_thread = false;
      std::move(task).Run();
      fake::on_ui_thread = true;
      std::move(reply).Run();
    }
  }

 private:
  static inline std::deque<std::pair<OnceClosure, OnceClosure>> queue;
};

class Value {
 public:
  Value() = default;
  explicit Value(std::string text) : text(std::move(text)) {}
  std::string text = "null";
};

class DictValue {
 public:
  DictValue&& Set(std::string_view key, bool value) && {
    text = std::string(key) + (value ? "=true" : "=false");
    return std::move(*this);
  }
  DictValue&& Set(std::string_view key, Value value) && {
    text = std::string(key) + "=" + value.text;
    return std::move(*this);
  }
  std::string text;
};

namespace trace_event {
class TraceConfig {};
}

}

namespace chrome {
constexpr int DIR_DEFAULT_DOWNLOADS = 1;
}

namespace content {

class TracingController {
 public:
  struct Endpoint {
    base::FilePath path;
    base::OnceClosure written;
  };
  static TracingController* GetInstance() {
    static TracingController controller;
    return &controller;
  }
  static std::shared_ptr<Endpoint> CreateFileEndpoint(base::FilePath path, base::OnceClosure written) {
    return std::make_shared<Endpoint>(std::move(path), std::move(written));
  }
  bool StartTracing(const base::trace_event::TraceConfig&, base::OnceClosure started) {
    if (tracing || refuses_start) return false;
    tracing = true;
    confirm = std::move(started);
    return true;
  }
  bool StopTracing(const std::shared_ptr<Endpoint>& endpoint) {
    ++(endpoint ? stops_into_file : stops);
    if (!tracing || stopping || refuses_stop) return false;
    stopping = true;
    writing = endpoint;
    return true;
  }
  bool IsTracing() const { return tracing; }

  void Confirm() { std::move(confirm).Run(); }
  void Finish() {
    tracing = stopping = false;
    if (auto endpoint = std::exchange(writing, nullptr)) {
      fake::files.insert(endpoint->path.value());
      std::move(endpoint->written).Run();
    }
  }

  bool tracing = false;
  bool stopping = false;
  bool refuses_start = false;
  bool refuses_stop = false;
  int stops = 0;
  int stops_into_file = 0;
  base::OnceClosure confirm;
  std::shared_ptr<Endpoint> writing;
};

}

namespace ardia {

inline std::string PathToUTF8(const base::FilePath& path) { return path.value(); }

using Answers = std::deque<std::string>;

class Reply {
 public:
  explicit Reply(Answers* answers) : answers_(answers) {}
  Reply(Reply&& other) : answers_(std::exchange(other.answers_, nullptr)) {}
  ~Reply() {
    if (answers_) answers_->push_back("no reply");
  }
  void Send(base::DictValue result) {
    assert(fake::on_ui_thread);
    if (answers_) std::exchange(answers_, nullptr)->push_back(result.text);
  }

 private:
  Answers* answers_;
};

class ArgsCall {
 public:
  ArgsCall(Answers* answers, bool keep) : reply_(answers), keep_(keep) {}
  bool Bool(std::string_view key) const { return key == "keep" && keep_; }
  Reply TakeReply() { return std::move(reply_); }

 private:
  Reply reply_;
  bool keep_;
};

}

#define AC_ARGS_CALL(name) void name(ardia::ArgsCall& call)
