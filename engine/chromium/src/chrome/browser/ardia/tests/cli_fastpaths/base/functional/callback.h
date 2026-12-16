#pragma once
#include <cstdint>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <tuple>
#include <type_traits>
#include <utility>
#include <variant>
#include <vector>

namespace base {

struct Location {};
#define FROM_HERE base::Location{}

template <typename T>
class raw_ptr {
 public:
  raw_ptr() = default;
  raw_ptr(T* p) : p_(p) {}
  raw_ptr& operator=(T* p) { p_ = p; return *this; }
  T* get() const { return p_; }
  T* operator->() const { return p_; }
  T& operator*() const { return *p_; }
  explicit operator bool() const { return p_ != nullptr; }
  operator T*() const { return p_; }
  bool operator==(const raw_ptr& o) const { return p_ == o.p_; }
  bool operator!=(const raw_ptr& o) const { return p_ != o.p_; }
  bool operator==(T* o) const { return p_ == o; }
  bool operator!=(T* o) const { return p_ != o; }
 private:
  T* p_ = nullptr;
};

template <typename T>
class scoped_refptr {
 public:
  scoped_refptr() = default;
  scoped_refptr(T* p) : p_(p) {
    if constexpr (kCounted) {
      if (p_) p_->AddRef();
    }
  }
  scoped_refptr(std::nullptr_t) : p_(nullptr) {}
  scoped_refptr(const scoped_refptr& other) : scoped_refptr(other.p_) {}
  scoped_refptr(scoped_refptr&& other) noexcept : p_(std::exchange(other.p_, nullptr)) {}
  scoped_refptr& operator=(scoped_refptr other) noexcept {
    std::swap(p_, other.p_);
    return *this;
  }
  scoped_refptr& operator=(std::nullptr_t) {
    scoped_refptr().swap(*this);
    return *this;
  }
  ~scoped_refptr() {
    if constexpr (kCounted) {
      if (p_) p_->Release();
    }
  }
  void swap(scoped_refptr& other) noexcept { std::swap(p_, other.p_); }
  T* get() const { return p_; }
  T* operator->() const { return p_; }
  T& operator*() const { return *p_; }
  explicit operator bool() const { return p_ != nullptr; }
 private:
  static constexpr bool kCounted = requires(T* t) {
    t->AddRef();
    t->Release();
  };
  T* p_ = nullptr;
};

template <typename T>
class NoDestructor {
 public:
  template <typename... Args>
  explicit NoDestructor(Args&&... args) : value_(std::forward<Args>(args)...) {}
  T& operator*() { return value_; }
  T* operator->() { return &value_; }
 private:
  T value_;
};

template <typename T>
class WeakPtr {
 public:
  WeakPtr() = default;
  WeakPtr(T* ptr, std::shared_ptr<bool> alive) : ptr_(ptr), alive_(std::move(alive)) {}
  T* get() const { return alive_ && *alive_ ? ptr_ : nullptr; }
  explicit operator bool() const { return get() != nullptr; }
  T* operator->() const { return get(); }
 private:
  T* ptr_ = nullptr;
  std::shared_ptr<bool> alive_;
};

template <typename T>
class WeakPtrFactory {
 public:
  explicit WeakPtrFactory(T* owner) : owner_(owner), alive_(std::make_shared<bool>(true)) {}
  ~WeakPtrFactory() { InvalidateWeakPtrs(); }
  WeakPtr<T> GetWeakPtr() { return WeakPtr<T>(owner_, alive_); }
  void InvalidateWeakPtrs() {
    if (alive_) *alive_ = false;
    alive_ = std::make_shared<bool>(true);
  }
 private:
  T* owner_;
  std::shared_ptr<bool> alive_;
};

template <typename T>
class UnretainedWrapper {
 public:
  explicit UnretainedWrapper(T* p) : p_(p) {}
  T* get() const { return p_; }
 private:
  T* p_;
};

template <typename T>
UnretainedWrapper<T> Unretained(T* p) { return UnretainedWrapper<T>(p); }

template <typename Sig>
class OnceCallback;

template <typename R, typename... Args>
class OnceCallback<R(Args...)> {
 public:
  struct Holder {
    virtual ~Holder() = default;
    virtual R Call(Args...) = 0;
  };
  template <typename F>
  struct Impl : Holder {
    F fn;
    explicit Impl(F&& f) : fn(std::move(f)) {}
    R Call(Args... args) override { return fn(std::forward<Args>(args)...); }
  };
  OnceCallback() = default;
  OnceCallback(std::nullptr_t) {}
  template <typename F, typename = std::enable_if_t<!std::is_same_v<std::decay_t<F>, OnceCallback>>>
  OnceCallback(F&& f) : holder_(std::make_unique<Impl<std::decay_t<F>>>(std::forward<F>(f))) {}
  OnceCallback(OnceCallback&&) noexcept = default;
  OnceCallback& operator=(OnceCallback&&) noexcept = default;
  explicit operator bool() const { return holder_ != nullptr; }
  void Reset() { holder_.reset(); }
  R Run(Args... args) && {
    auto h = std::move(holder_);
    return h->Call(std::forward<Args>(args)...);
  }
 private:
  std::unique_ptr<Holder> holder_;
};

template <typename Sig>
class RepeatingCallback;

template <typename R, typename... Args>
class RepeatingCallback<R(Args...)> {
 public:
  RepeatingCallback() = default;
  RepeatingCallback(std::nullptr_t) {}
  template <typename F, typename = std::enable_if_t<!std::is_same_v<std::decay_t<F>, RepeatingCallback>>>
  RepeatingCallback(F&& f) : fn_(std::forward<F>(f)) {}
  explicit operator bool() const { return static_cast<bool>(fn_); }
  void Reset() { fn_ = nullptr; }
  R Run(Args... args) const { return fn_(std::forward<Args>(args)...); }
 private:
  std::function<R(Args...)> fn_;
};

using OnceClosure = OnceCallback<void()>;
using RepeatingClosure = RepeatingCallback<void()>;

class ScopedClosureRunner {
 public:
  ScopedClosureRunner() = default;
  explicit ScopedClosureRunner(OnceClosure closure) : closure_(std::move(closure)) {}
  ScopedClosureRunner(ScopedClosureRunner&&) noexcept = default;
  ScopedClosureRunner& operator=(ScopedClosureRunner&& other) noexcept {
    if (this != &other) {
      RunAndReset();
      closure_ = std::move(other.closure_);
    }
    return *this;
  }
  ~ScopedClosureRunner() { RunAndReset(); }
  void RunAndReset() {
    if (closure_) std::move(closure_).Run();
  }
  OnceClosure Release() { return std::move(closure_); }
  void ReplaceClosure(OnceClosure closure) { closure_ = std::move(closure); }
 private:
  OnceClosure closure_;
};

template <typename R, typename... Args>
std::pair<OnceCallback<R(Args...)>, OnceCallback<R(Args...)>> SplitOnceCallback(
    OnceCallback<R(Args...)> cb) {
  auto shared = std::make_shared<OnceCallback<R(Args...)>>(std::move(cb));
  OnceCallback<R(Args...)> first([shared](Args... args) {
    if (*shared) {
      OnceCallback<R(Args...)> fn = std::move(*shared);
      std::move(fn).Run(std::forward<Args>(args)...);
    }
  });
  OnceCallback<R(Args...)> second([shared](Args... args) {
    if (*shared) {
      OnceCallback<R(Args...)> fn = std::move(*shared);
      std::move(fn).Run(std::forward<Args>(args)...);
    }
  });
  return {std::move(first), std::move(second)};
}

struct DoNothing {
  operator OnceClosure() const { return OnceClosure([] {}); }
};

template <typename Sig>
struct DoNothingAsImpl;

template <typename R, typename... Args>
struct DoNothingAsImpl<R(Args...)> {
  void operator()(Args...) const {}
  operator OnceCallback<R(Args...)>() const { return OnceCallback<R(Args...)>([](Args...) {}); }
  operator RepeatingCallback<R(Args...)>() const { return RepeatingCallback<R(Args...)>([](Args...) {}); }
};

template <typename Sig>
DoNothingAsImpl<Sig> DoNothingAs() { return {}; }

template <typename T, typename R, typename... MethodArgs, typename... BoundArgs>
auto BindOnce(R (T::*method)(MethodArgs...), WeakPtr<T> weak, BoundArgs&&... bound) {
  auto tup = std::make_tuple(std::forward<BoundArgs>(bound)...);
  return [method, weak, tup = std::move(tup)](auto&&... rest) mutable {
    if (T* ptr = weak.get()) {
      std::apply([&](auto&... b) {
        (ptr->*method)(std::move(b)..., std::forward<decltype(rest)>(rest)...);
      }, tup);
    }
  };
}

template <typename T, typename R, typename... MethodArgs, typename... BoundArgs>
auto BindOnce(R (T::*method)(MethodArgs...), UnretainedWrapper<T> target, BoundArgs&&... bound) {
  auto tup = std::make_tuple(std::forward<BoundArgs>(bound)...);
  return [method, target, tup = std::move(tup)](auto&&... rest) mutable {
    std::apply([&](auto&... b) {
      (target.get()->*method)(std::move(b)..., std::forward<decltype(rest)>(rest)...);
    }, tup);
  };
}

template <typename R, typename... Args, typename... BoundArgs>
auto BindOnce(OnceCallback<R(Args...)> cb, BoundArgs&&... bound) {
  auto tup = std::make_tuple(std::forward<BoundArgs>(bound)...);
  return [cb = std::move(cb), tup = std::move(tup)](auto&&... rest) mutable -> R {
    return std::apply([&](auto&... b) -> R {
      return std::move(cb).Run(std::move(b)..., std::forward<decltype(rest)>(rest)...);
    }, tup);
  };
}

template <typename Fn, typename... BoundArgs,
          typename = std::enable_if_t<!std::is_member_function_pointer_v<std::decay_t<Fn>>>>
auto BindOnce(Fn&& fn, BoundArgs&&... bound) {
  auto tup = std::make_tuple(std::forward<BoundArgs>(bound)...);
  return [f = std::forward<Fn>(fn), tup = std::move(tup)](auto&&... rest) mutable {
    return std::apply([&](auto&... b) {
      return f(std::move(b)..., std::forward<decltype(rest)>(rest)...);
    }, tup);
  };
}

template <typename T, typename R, typename... MethodArgs, typename... BoundArgs>
auto BindRepeating(R (T::*method)(MethodArgs...), WeakPtr<T> weak, BoundArgs&&... bound) {
  auto tup = std::make_tuple(std::forward<BoundArgs>(bound)...);
  return [method, weak, tup](auto&&... rest) {
    if (T* ptr = weak.get()) {
      std::apply([&](const auto&... b) {
        (ptr->*method)(b..., std::forward<decltype(rest)>(rest)...);
      }, tup);
    }
  };
}

}

using base::raw_ptr;
using base::scoped_refptr;
