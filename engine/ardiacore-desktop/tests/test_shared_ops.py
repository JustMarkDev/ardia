import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SOURCE = ROOT / 'src'
DESKTOP = SOURCE / 'ardia' / 'desktop'

STUB_HEADERS = {
    'base/auto_reset.h': r'''
#ifndef BASE_AUTO_RESET_H_
#define BASE_AUTO_RESET_H_
namespace base {
template <typename T>
class AutoReset {
 public:
  AutoReset(T* target, T value) : target_(target), original_(*target) { *target_ = value; }
  AutoReset(AutoReset&& other) noexcept : target_(other.target_), original_(other.original_) { other.target_ = nullptr; }
  ~AutoReset() { if (target_) *target_ = original_; }
 private:
  T* target_;
  T original_;
};
}
#endif
''',
    'base/base64.h': r'''
#ifndef BASE_BASE64_H_
#define BASE_BASE64_H_
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>
#include "base/containers/span.h"
namespace base {
inline std::string Base64Encode(span<const uint8_t> input) {
  static constexpr char kTable[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  std::string out;
  size_t i = 0;
  while (i < input.size()) {
    uint32_t a = input[i++];
    uint32_t b = i < input.size() ? input[i++] : 0;
    uint32_t c = i < input.size() ? input[i++] : 0;
    size_t rem = (i <= input.size()) ? 0 : 0;
    (void)rem;
    uint32_t triple = (a << 16) | (b << 8) | c;
    out.push_back(kTable[(triple >> 18) & 0x3F]);
    out.push_back(kTable[(triple >> 12) & 0x3F]);
    out.push_back(kTable[(triple >> 6) & 0x3F]);
    out.push_back(kTable[triple & 0x3F]);
  }
  const size_t mod = input.size() % 3;
  if (mod == 1) { out[out.size() - 2] = '='; out[out.size() - 1] = '='; }
  else if (mod == 2) { out[out.size() - 1] = '='; }
  return out;
}
inline std::optional<std::vector<uint8_t>> Base64Decode(std::string_view input) {
  if (input.size() % 4 != 0) return std::nullopt;
  auto val = [](char c) -> int {
    if (c >= 'A' && c <= 'Z') return c - 'A';
    if (c >= 'a' && c <= 'z') return c - 'a' + 26;
    if (c >= '0' && c <= '9') return c - '0' + 52;
    if (c == '+') return 62;
    if (c == '/') return 63;
    return -1;
  };
  std::vector<uint8_t> out;
  for (size_t i = 0; i < input.size(); i += 4) {
    int a = val(input[i]), b = val(input[i + 1]);
    int c = input[i + 2] == '=' ? 0 : val(input[i + 2]);
    int d = input[i + 3] == '=' ? 0 : val(input[i + 3]);
    if (a < 0 || b < 0 || c < 0 || d < 0) return std::nullopt;
    uint32_t triple = (static_cast<uint32_t>(a) << 18) | (static_cast<uint32_t>(b) << 12) |
                      (static_cast<uint32_t>(c) << 6) | static_cast<uint32_t>(d);
    out.push_back(static_cast<uint8_t>((triple >> 16) & 0xFF));
    if (input[i + 2] != '=') out.push_back(static_cast<uint8_t>((triple >> 8) & 0xFF));
    if (input[i + 3] != '=') out.push_back(static_cast<uint8_t>(triple & 0xFF));
  }
  return out;
}
}
#endif
''',
    'base/containers/span.h': r'''
#ifndef BASE_CONTAINERS_SPAN_H_
#define BASE_CONTAINERS_SPAN_H_
#include <cstddef>
#include <vector>
namespace base {
template <typename T>
class span {
 public:
  span() = default;
  span(const T* data, size_t size) : data_(data), size_(size) {}
  template <typename Container>
  span(const Container& c) : data_(c.data()), size_(c.size()) {}
  const T* data() const { return data_; }
  size_t size() const { return size_; }
  const T& operator[](size_t i) const { return data_[i]; }
 private:
  const T* data_ = nullptr;
  size_t size_ = 0;
};
}
#endif
''',
    'base/files/file_path.h': r'''
#ifndef BASE_FILES_FILE_PATH_H_
#define BASE_FILES_FILE_PATH_H_
#include <string>
namespace base {
class FilePath {
 public:
  using StringType = std::string;
  FilePath() = default;
  explicit FilePath(std::string value) : value_(std::move(value)) {}
  const std::string& value() const { return value_; }
  bool empty() const { return value_.empty(); }
  FilePath BaseName() const {
    auto pos = value_.find_last_of('/');
    return pos == std::string::npos ? *this : FilePath(value_.substr(pos + 1));
  }
  FilePath Append(const FilePath& other) const {
    return FilePath(value_.empty() ? other.value_ : value_ + "/" + other.value_);
  }
  bool operator==(const FilePath& other) const = default;
  bool operator<(const FilePath& other) const { return value_ < other.value_; }
 private:
  std::string value_;
};
}
#endif
''',
    'base/functional/bind.h': r'''
#ifndef BASE_FUNCTIONAL_BIND_H_
#define BASE_FUNCTIONAL_BIND_H_
#include <functional>
#include <tuple>
#include <utility>
#include "base/functional/callback.h"
namespace base {
template <typename T>
T* Unretained(T* ptr) { return ptr; }
namespace detail {
template <typename F, typename First, typename... Rest>
decltype(auto) CallMemberOrFn(F&& fn, First&& first, Rest&&... rest) {
  if constexpr (requires { first.get(); std::invoke(fn, first.get(), std::forward<Rest>(rest)...); }) {
    if (auto* p = first.get()) {
      return std::invoke(fn, p, std::forward<Rest>(rest)...);
    }
    return;
  } else {
    return std::invoke(fn, std::forward<First>(first), std::forward<Rest>(rest)...);
  }
}
template <typename F, typename Tuple, std::size_t... I, typename... Args>
decltype(auto) InvokeOnce(F&& fn, Tuple&& tup, std::index_sequence<I...>, Args&&... args) {
  if constexpr (requires { std::move(fn).Run(std::get<I>(std::move(tup))..., std::forward<Args>(args)...); }) {
    return std::move(fn).Run(std::get<I>(std::move(tup))..., std::forward<Args>(args)...);
  } else if constexpr (sizeof...(I) > 0) {
    return CallMemberOrFn(fn, std::get<I>(std::move(tup))..., std::forward<Args>(args)...);
  } else {
    return std::invoke(fn, std::forward<Args>(args)...);
  }
}
template <typename F, typename Tuple, std::size_t... I, typename... Args>
decltype(auto) InvokeRepeating(const F& fn, const Tuple& tup, std::index_sequence<I...>, Args&&... args) {
  return std::invoke(fn, std::get<I>(tup)..., std::forward<Args>(args)...);
}
}
template <typename F, typename... Bound>
auto BindOnce(F&& f, Bound&&... bound) {
  return [fn = std::forward<F>(f), tup = std::make_tuple(std::forward<Bound>(bound)...)](auto&&... args) mutable {
    return detail::InvokeOnce(std::move(fn), std::move(tup), std::index_sequence_for<Bound...>{}, std::forward<decltype(args)>(args)...);
  };
}
template <typename F, typename... Bound>
auto BindRepeating(F&& f, Bound&&... bound) {
  return [fn = std::forward<F>(f), tup = std::make_tuple(std::forward<Bound>(bound)...)](auto&&... args) {
    return detail::InvokeRepeating(fn, tup, std::index_sequence_for<Bound...>{}, std::forward<decltype(args)>(args)...);
  };
}
}
#endif
''',
    'base/functional/callback.h': r'''
#ifndef BASE_FUNCTIONAL_CALLBACK_H_
#define BASE_FUNCTIONAL_CALLBACK_H_
#include <concepts>
#include <functional>
#include <memory>
#include <type_traits>
#include <utility>
namespace base {
template <typename Sig> class OnceCallback;
template <typename R, typename... Args>
class OnceCallback<R(Args...)> {
 public:
  struct Concept {
    virtual ~Concept() = default;
    virtual R Call(Args...) = 0;
  };
  template <typename F>
  struct Model : Concept {
    explicit Model(F&& f) : f_(std::forward<F>(f)) {}
    R Call(Args... args) override { return f_(std::forward<Args>(args)...); }
    F f_;
  };
  OnceCallback() = default;
  OnceCallback(std::nullptr_t) {}
  template <typename F>
  requires (!std::same_as<std::decay_t<F>, OnceCallback>)
  OnceCallback(F&& f) : fn_(std::make_unique<Model<std::decay_t<F>>>(std::forward<F>(f))) {}
  OnceCallback(OnceCallback&&) = default;
  OnceCallback& operator=(OnceCallback&&) = default;
  explicit operator bool() const { return static_cast<bool>(fn_); }
  bool is_null() const { return !fn_; }
  void Reset() { fn_.reset(); }
  R Run(Args... args) && {
    auto f = std::move(fn_);
    return f->Call(std::forward<Args>(args)...);
  }
 private:
  std::unique_ptr<Concept> fn_;
};
template <typename Sig> class RepeatingCallback;
template <typename R, typename... Args>
class RepeatingCallback<R(Args...)> {
 public:
  RepeatingCallback() = default;
  RepeatingCallback(const RepeatingCallback&) = default;
  RepeatingCallback(RepeatingCallback&&) = default;
  RepeatingCallback& operator=(const RepeatingCallback&) = default;
  RepeatingCallback& operator=(RepeatingCallback&&) = default;
  RepeatingCallback(std::nullptr_t) {}
  template <typename F>
  requires (!std::same_as<std::decay_t<F>, RepeatingCallback>)
  RepeatingCallback(F&& f) : fn_(std::forward<F>(f)) {}
  explicit operator bool() const { return static_cast<bool>(fn_); }
  bool is_null() const { return !fn_; }
  void Reset() { fn_ = nullptr; }
  R Run(Args... args) const { return fn_(std::forward<Args>(args)...); }
 private:
  std::function<R(Args...)> fn_;
};
using OnceClosure = OnceCallback<void()>;
using RepeatingClosure = RepeatingCallback<void()>;
inline OnceClosure NullCallback() { return OnceClosure(); }
}
#endif
''',
    'base/functional/callback_forward.h': '#include "base/functional/callback.h"\n',
    'base/functional/callback_helpers.h': r'''
#ifndef BASE_FUNCTIONAL_CALLBACK_HELPERS_H_
#define BASE_FUNCTIONAL_CALLBACK_HELPERS_H_
#include "base/functional/callback.h"
namespace base {
class ScopedClosureRunner {
 public:
  ScopedClosureRunner() = default;
  explicit ScopedClosureRunner(OnceClosure c) : c_(std::move(c)) {}
  ~ScopedClosureRunner() { if (c_) std::move(c_).Run(); }
 private:
  OnceClosure c_;
};
}
#endif
''',
    'base/json/json_writer.h': r'''
#ifndef BASE_JSON_JSON_WRITER_H_
#define BASE_JSON_JSON_WRITER_H_
#include <optional>
#include <string>
#include "base/values.h"
namespace base {
inline std::optional<std::string> WriteJson(ValueView) { return std::string("{}"); }
}
#endif
''',
    'base/location.h': '#define FROM_HERE 0\n',
    'base/memory/raw_ptr.h': r'''
#ifndef BASE_MEMORY_RAW_PTR_H_
#define BASE_MEMORY_RAW_PTR_H_
#include <type_traits>
struct DisableDanglingPtrDetection {};
template <typename T, typename Traits = void>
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
  friend bool operator==(const raw_ptr& a, const raw_ptr& b) { return a.p_ == b.p_; }
  friend bool operator==(const raw_ptr& a, T* b) { return a.p_ == b; }
  friend bool operator!=(const raw_ptr& a, T* b) { return a.p_ != b; }
  friend bool operator==(T* a, const raw_ptr& b) { return a == b.p_; }
  friend bool operator!=(T* a, const raw_ptr& b) { return a != b.p_; }
 private:
  T* p_ = nullptr;
};
namespace std {
template <typename T, typename Traits, template <class> class TQ, template <class> class UQ>
struct basic_common_reference<raw_ptr<T, Traits>, T*, TQ, UQ> {
  using type = T*;
};
template <typename T, typename Traits, template <class> class TQ, template <class> class UQ>
struct basic_common_reference<T*, raw_ptr<T, Traits>, TQ, UQ> {
  using type = T*;
};
}
#endif
''',
    'base/memory/ref_counted_memory.h': r'''
#ifndef BASE_MEMORY_REF_COUNTED_MEMORY_H_
#define BASE_MEMORY_REF_COUNTED_MEMORY_H_
#include <cstdint>
#include <vector>
#include "base/memory/scoped_refptr.h"
namespace base {
struct RefCountedMemory {
  std::vector<uint8_t> bytes;
  const uint8_t* data() const { return bytes.data(); }
  size_t size() const { return bytes.size(); }
};
}
#endif
''',
    'base/memory/scoped_refptr.h': r'''
#ifndef BASE_MEMORY_SCOPED_REFPTR_H_
#define BASE_MEMORY_SCOPED_REFPTR_H_
#include <memory>
template <typename T>
class scoped_refptr {
 public:
  scoped_refptr() = default;
  scoped_refptr(std::nullptr_t) {}
  explicit scoped_refptr(std::shared_ptr<T> p) : p_(std::move(p)) {}
  T* get() const { return p_.get(); }
  T* operator->() const { return p_.get(); }
  T& operator*() const { return *p_; }
  explicit operator bool() const { return static_cast<bool>(p_); }
 private:
  std::shared_ptr<T> p_;
};
#endif
''',
    'base/memory/weak_ptr.h': r'''
#ifndef BASE_MEMORY_WEAK_PTR_H_
#define BASE_MEMORY_WEAK_PTR_H_
#include <memory>
namespace base {
template <typename T>
class WeakPtr {
 public:
  WeakPtr() = default;
  WeakPtr(std::nullptr_t) {}
  WeakPtr(T* ptr, std::shared_ptr<bool> alive) : ptr_(ptr), alive_(std::move(alive)) {}
  T* get() const { return alive_ && *alive_ ? ptr_ : nullptr; }
  T* operator->() const { return get(); }
  explicit operator bool() const { return get() != nullptr; }
  void reset() { ptr_ = nullptr; alive_.reset(); }
 private:
  T* ptr_ = nullptr;
  std::shared_ptr<bool> alive_;
};
template <typename T>
class WeakPtrFactory {
 public:
  explicit WeakPtrFactory(T* ptr) : ptr_(ptr), alive_(std::make_shared<bool>(true)) {}
  ~WeakPtrFactory() { *alive_ = false; }
  WeakPtr<T> GetWeakPtr() { return WeakPtr<T>(ptr_, alive_); }
  void InvalidateWeakPtrs() { *alive_ = false; alive_ = std::make_shared<bool>(true); }
 private:
  T* ptr_;
  std::shared_ptr<bool> alive_;
};
}
#endif
''',
    'base/no_destructor.h': r'''
#ifndef BASE_NO_DESTRUCTOR_H_
#define BASE_NO_DESTRUCTOR_H_
#include <cstddef>
#include <new>
#include <utility>
namespace base {
template <typename T>
class NoDestructor {
 public:
  template <typename... Args>
  explicit NoDestructor(Args&&... args) { new (storage_) T(std::forward<Args>(args)...); }
  T* get() { return std::launder(reinterpret_cast<T*>(storage_)); }
  T& operator*() { return *get(); }
  T* operator->() { return get(); }
 private:
  alignas(T) std::byte storage_[sizeof(T)];
};
}
#endif
''',
    'base/pickle.h': r'''
#ifndef BASE_PICKLE_H_
#define BASE_PICKLE_H_
#include <cstdint>
#include <cstring>
#include <string>
#include <vector>
#include "base/containers/span.h"
namespace base {
class Pickle {
 public:
  Pickle() = default;
  static Pickle WithUnownedBuffer(span<const uint8_t> bytes) {
    Pickle p;
    p.data_.assign(bytes.data(), bytes.data() + bytes.size());
    return p;
  }
  void WriteInt(int v) {
    const uint8_t* p = reinterpret_cast<const uint8_t*>(&v);
    data_.insert(data_.end(), p, p + sizeof(v));
  }
  void WriteString(const std::string& s) {
    WriteInt(static_cast<int>(s.size()));
    data_.insert(data_.end(), s.begin(), s.end());
  }
  span<const uint8_t> AsBytes() const { return span<const uint8_t>(data_.data(), data_.size()); }
  const std::vector<uint8_t>& data() const { return data_; }
 private:
  std::vector<uint8_t> data_;
};
class PickleIterator {
 public:
  explicit PickleIterator(const Pickle& pickle) : data_(pickle.data()) {}
  bool ReadInt(int* out) {
    if (offset_ + sizeof(int) > data_.size()) return false;
    std::memcpy(out, data_.data() + offset_, sizeof(int));
    offset_ += sizeof(int);
    return true;
  }
  bool ReadString(std::string* out) {
    int len = 0;
    if (!ReadInt(&len) || len < 0 || offset_ + static_cast<size_t>(len) > data_.size()) return false;
    out->assign(reinterpret_cast<const char*>(data_.data() + offset_), static_cast<size_t>(len));
    offset_ += static_cast<size_t>(len);
    return true;
  }
 private:
  const std::vector<uint8_t>& data_;
  size_t offset_ = 0;
};
}
#endif
''',
    'base/scoped_observation.h': r'''
#ifndef BASE_SCOPED_OBSERVATION_H_
#define BASE_SCOPED_OBSERVATION_H_
namespace base {
template <typename Source, typename Observer>
class ScopedObservation {
 public:
  explicit ScopedObservation(Observer* observer) : observer_(observer) {}
  ~ScopedObservation() { Reset(); }
  void Observe(Source* source) {
    Reset();
    source_ = source;
    if (source_) source_->AddObserver(observer_);
  }
  void Reset() {
    if (source_) source_->RemoveObserver(observer_);
    source_ = nullptr;
  }
  bool IsObserving() const { return source_ != nullptr; }
 private:
  Observer* observer_;
  Source* source_ = nullptr;
};
}
#endif
''',
    'base/strings/strcat.h': r'''
#ifndef BASE_STRINGS_STRCAT_H_
#define BASE_STRINGS_STRCAT_H_
#include <initializer_list>
#include <string>
#include <string_view>
namespace base {
inline std::string StrCat(std::initializer_list<std::string_view> pieces) {
  std::string out;
  for (std::string_view piece : pieces) out.append(piece);
  return out;
}
}
#endif
''',
    'base/strings/string_number_conversions.h': r'''
#ifndef BASE_STRINGS_STRING_NUMBER_CONVERSIONS_H_
#define BASE_STRINGS_STRING_NUMBER_CONVERSIONS_H_
#include <charconv>
#include <cstdint>
#include <string>
#include <string_view>
namespace base {
inline std::string NumberToString(int v) { return std::to_string(v); }
inline std::string NumberToString(uint64_t v) { return std::to_string(v); }
inline bool StringToInt(std::string_view input, int* output) {
  auto result = std::from_chars(input.data(), input.data() + input.size(), *output);
  return result.ec == std::errc() && result.ptr == input.data() + input.size();
}
}
#endif
''',
    'base/strings/utf_string_conversions.h': r'''
#ifndef BASE_STRINGS_UTF_STRING_CONVERSIONS_H_
#define BASE_STRINGS_UTF_STRING_CONVERSIONS_H_
#include <cstdint>
#include <string>
#include <string_view>
namespace base {
inline std::string UTF16ToUTF8(std::u16string_view s) {
  std::string out;
  for (size_t i = 0; i < s.size(); ++i) {
    uint32_t c = s[i];
    if (c >= 0xD800 && c <= 0xDBFF && i + 1 < s.size() &&
        s[i + 1] >= 0xDC00 && s[i + 1] <= 0xDFFF) {
      c = 0x10000 + ((c - 0xD800) << 10) + (s[++i] - 0xDC00);
    } else if (c >= 0xD800 && c <= 0xDFFF) {
      c = 0xFFFD;
    }
    if (c < 0x80) {
      out.push_back(static_cast<char>(c));
    } else if (c < 0x800) {
      out.push_back(static_cast<char>(0xC0 | (c >> 6)));
      out.push_back(static_cast<char>(0x80 | (c & 0x3F)));
    } else if (c < 0x10000) {
      out.push_back(static_cast<char>(0xE0 | (c >> 12)));
      out.push_back(static_cast<char>(0x80 | ((c >> 6) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | (c & 0x3F)));
    } else {
      out.push_back(static_cast<char>(0xF0 | (c >> 18)));
      out.push_back(static_cast<char>(0x80 | ((c >> 12) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | ((c >> 6) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | (c & 0x3F)));
    }
  }
  return out;
}
inline std::u16string UTF8ToUTF16(std::string_view s) {
  std::u16string out;
  for (char c : s) out.push_back(static_cast<char16_t>(static_cast<unsigned char>(c)));
  return out;
}
}
#endif
''',
    'base/task/single_thread_task_runner.h': r'''
#ifndef BASE_TASK_SINGLE_THREAD_TASK_RUNNER_H_
#define BASE_TASK_SINGLE_THREAD_TASK_RUNNER_H_
#include <vector>
#include "base/functional/callback.h"
#include "base/memory/scoped_refptr.h"
#include "base/time/time.h"
namespace base {
class SingleThreadTaskRunner {
 public:
  static SingleThreadTaskRunner* GetCurrentDefault() {
    static SingleThreadTaskRunner runner;
    return &runner;
  }
  bool PostTask(int, OnceClosure task) {
    tasks_.push_back(std::move(task));
    return true;
  }
  bool PostDelayedTask(int, OnceClosure task, TimeDelta) {
    delayed_.push_back(std::move(task));
    return true;
  }
  void RunImmediate() {
    while (!tasks_.empty()) {
      auto batch = std::move(tasks_);
      tasks_.clear();
      for (auto& task : batch) {
        if (task) std::move(task).Run();
      }
    }
  }
  bool RunNextDelayed() {
    if (delayed_.empty()) return false;
    auto task = std::move(delayed_.front());
    delayed_.erase(delayed_.begin());
    if (task) std::move(task).Run();
    return true;
  }
  void RunAll() {
    while (!tasks_.empty() || !delayed_.empty()) {
      RunImmediate();
      if (!delayed_.empty()) {
        auto batch = std::move(delayed_);
        delayed_.clear();
        for (auto& task : batch) {
          if (task) std::move(task).Run();
        }
      }
    }
  }
  size_t pending() const { return tasks_.size() + delayed_.size(); }
  void Clear() {
    tasks_.clear();
    delayed_.clear();
  }
 private:
  std::vector<OnceClosure> tasks_;
  std::vector<OnceClosure> delayed_;
};
}
#endif
''',
    'base/time/time.h': r'''
#ifndef BASE_TIME_TIME_H_
#define BASE_TIME_TIME_H_
namespace base {
inline double g_test_now_ms = 1700000000000.0;
inline double g_test_ticks_s = 100.0;
struct TimeDelta {
  double s = 0;
  bool max_val = false;
  static TimeDelta Max() { return TimeDelta{0.0, true}; }
  double InSecondsF() const { return s; }
  bool is_max() const { return max_val; }
  bool is_zero() const { return !max_val && s == 0.0; }
};
struct Time {
  double ms = 0;
  static Time Now() { return Time{g_test_now_ms}; }
  double InMillisecondsFSinceUnixEpoch() const { return ms; }
};
struct TimeTicks {
  double s = 0;
  static TimeTicks Now() { return TimeTicks{g_test_ticks_s}; }
};
inline TimeDelta Seconds(double s) { return TimeDelta{s, false}; }
}
#endif
''',
    'base/values.h': r'''
#ifndef BASE_VALUES_H_
#define BASE_VALUES_H_
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <variant>
#include <vector>
namespace base {
class Value;
class ListValue {
 public:
  ListValue();
  ListValue(ListValue&&);
  ListValue& operator=(ListValue&&);
  ~ListValue();
  void Append(std::string v);
  void Append(Value v);
  size_t size() const;
  const Value& operator[](size_t i) const;
  std::vector<Value> items_;
};
class DictValue {
 public:
  DictValue() = default;
  DictValue(DictValue&&) = default;
  DictValue& operator=(DictValue&&) = default;
  DictValue& Set(std::string_view key, Value value);
  DictValue& Set(std::string_view key, std::string value);
  DictValue& Set(std::string_view key, std::string_view value);
  DictValue& Set(std::string_view key, const char* value);
  DictValue& Set(std::string_view key, bool value);
  DictValue& Set(std::string_view key, int value);
  DictValue& Set(std::string_view key, double value);
  DictValue& Set(std::string_view key, DictValue value);
  DictValue& Set(std::string_view key, ListValue value);
  const Value* Find(std::string_view key) const;
  bool contains(std::string_view key) const;
  const std::string* FindString(std::string_view key) const;
  std::optional<bool> FindBool(std::string_view key) const;
  std::optional<int> FindInt(std::string_view key) const;
  std::optional<double> FindDouble(std::string_view key) const;
  DictValue* FindDict(std::string_view key);
  const DictValue* FindDict(std::string_view key) const;
  const ListValue* FindList(std::string_view key) const;
  DictValue Clone() const { return DictValue(); }
  std::map<std::string, Value, std::less<>> entries_;
};
class Value {
 public:
  Value() : data_(std::monostate{}) {}
  explicit Value(bool v) : data_(v) {}
  explicit Value(int v) : data_(v) {}
  explicit Value(double v) : data_(v) {}
  explicit Value(std::string v) : data_(std::move(v)) {}
  explicit Value(const char* v) : data_(std::string(v)) {}
  explicit Value(DictValue v) : data_(std::make_unique<DictValue>(std::move(v))) {}
  explicit Value(ListValue v) : data_(std::make_unique<ListValue>(std::move(v))) {}
  bool is_none() const { return std::holds_alternative<std::monostate>(data_); }
  bool is_bool() const { return std::holds_alternative<bool>(data_); }
  bool is_int() const { return std::holds_alternative<int>(data_); }
  bool is_double() const { return std::holds_alternative<double>(data_); }
  bool is_string() const { return std::holds_alternative<std::string>(data_); }
  bool is_dict() const { return std::holds_alternative<std::unique_ptr<DictValue>>(data_); }
  bool is_list() const { return std::holds_alternative<std::unique_ptr<ListValue>>(data_); }
  bool GetBool() const { return std::get<bool>(data_); }
  int GetInt() const { return std::get<int>(data_); }
  double GetDouble() const { return std::get<double>(data_); }
  const std::string& GetString() const { return std::get<std::string>(data_); }
  DictValue& GetDict() { return *std::get<std::unique_ptr<DictValue>>(data_); }
  const DictValue& GetDict() const { return *std::get<std::unique_ptr<DictValue>>(data_); }
  const ListValue& GetList() const { return *std::get<std::unique_ptr<ListValue>>(data_); }
  std::variant<std::monostate, bool, int, double, std::string, std::unique_ptr<DictValue>, std::unique_ptr<ListValue>> data_;
};
inline ListValue::ListValue() = default;
inline ListValue::ListValue(ListValue&&) = default;
inline ListValue& ListValue::operator=(ListValue&&) = default;
inline ListValue::~ListValue() = default;
inline void ListValue::Append(std::string v) { items_.push_back(Value(std::move(v))); }
inline void ListValue::Append(Value v) { items_.push_back(std::move(v)); }
inline size_t ListValue::size() const { return items_.size(); }
inline const Value& ListValue::operator[](size_t i) const { return items_[i]; }
inline DictValue& DictValue::Set(std::string_view key, Value value) { entries_[std::string(key)] = std::move(value); return *this; }
inline DictValue& DictValue::Set(std::string_view key, std::string value) { return Set(key, Value(std::move(value))); }
inline DictValue& DictValue::Set(std::string_view key, std::string_view value) { return Set(key, Value(std::string(value))); }
inline DictValue& DictValue::Set(std::string_view key, const char* value) { return Set(key, Value(std::string(value))); }
inline DictValue& DictValue::Set(std::string_view key, bool value) { return Set(key, Value(value)); }
inline DictValue& DictValue::Set(std::string_view key, int value) { return Set(key, Value(value)); }
inline DictValue& DictValue::Set(std::string_view key, double value) { return Set(key, Value(value)); }
inline DictValue& DictValue::Set(std::string_view key, DictValue value) { return Set(key, Value(std::move(value))); }
inline DictValue& DictValue::Set(std::string_view key, ListValue value) { return Set(key, Value(std::move(value))); }
inline bool DictValue::contains(std::string_view key) const { return Find(key) != nullptr; }
inline const Value* DictValue::Find(std::string_view key) const { auto it = entries_.find(key); return it == entries_.end() ? nullptr : &it->second; }
inline const std::string* DictValue::FindString(std::string_view key) const { auto* v = Find(key); return v && v->is_string() ? &v->GetString() : nullptr; }
inline std::optional<bool> DictValue::FindBool(std::string_view key) const { auto* v = Find(key); return v && v->is_bool() ? std::optional<bool>(v->GetBool()) : std::nullopt; }
inline std::optional<int> DictValue::FindInt(std::string_view key) const { auto* v = Find(key); return v && v->is_int() ? std::optional<int>(v->GetInt()) : std::nullopt; }
inline std::optional<double> DictValue::FindDouble(std::string_view key) const {
  auto* v = Find(key);
  if (!v) return std::nullopt;
  if (v->is_double()) return v->GetDouble();
  if (v->is_int()) return static_cast<double>(v->GetInt());
  return std::nullopt;
}
inline DictValue* DictValue::FindDict(std::string_view key) { auto it = entries_.find(key); return it != entries_.end() && it->second.is_dict() ? &it->second.GetDict() : nullptr; }
inline const DictValue* DictValue::FindDict(std::string_view key) const { auto* v = Find(key); return v && v->is_dict() ? &v->GetDict() : nullptr; }
inline const ListValue* DictValue::FindList(std::string_view key) const { auto* v = Find(key); return v && v->is_list() ? &v->GetList() : nullptr; }
struct ValueView {
  const DictValue* dict = nullptr;
  const Value* val = nullptr;
  ValueView(const DictValue& d) : dict(&d) {}
  ValueView(const Value& v) : val(&v) {}
};
}
#endif
''',
    'url/gurl.h': r'''
#ifndef URL_GURL_H_
#define URL_GURL_H_
#include <string>
#include <string_view>
class GURL {
 public:
  GURL() = default;
  explicit GURL(std::string s) : spec_(std::move(s)) {}
  const std::string& spec() const { return spec_; }
  bool is_valid() const { return !spec_.empty(); }
  bool is_empty() const { return spec_.empty(); }
  bool IsAboutBlank() const { return spec_ == "about:blank"; }
  bool IsAboutSrcdoc() const { return spec_ == "about:srcdoc"; }
  std::string_view host() const { return {}; }
  bool SchemeIsHTTPOrHTTPS() const {
    return spec_.starts_with("http://") || spec_.starts_with("https://");
  }
  bool SchemeIsFile() const { return spec_.starts_with("file://"); }
 private:
  std::string spec_;
};
#endif
''',
    'url/origin.h': r'''
#ifndef URL_ORIGIN_H_
#define URL_ORIGIN_H_
#include <string>
namespace url {
class Origin {
 public:
  Origin() = default;
  explicit Origin(std::string serialized)
      : opaque_(serialized.empty()), serialized_(std::move(serialized)) {}
  bool opaque() const { return opaque_; }
  std::string Serialize() const { return opaque_ ? "null" : serialized_; }
 private:
  bool opaque_ = true;
  std::string serialized_;
};
}
#endif
''',
    'base/containers/flat_map.h': r'''
#ifndef BASE_CONTAINERS_FLAT_MAP_H_
#define BASE_CONTAINERS_FLAT_MAP_H_
#include <map>
namespace base {
template <typename K, typename V>
using flat_map = std::map<K, V>;
}
#endif
''',
    'ui/gfx/geometry/size.h': r'''
#ifndef UI_GFX_GEOMETRY_SIZE_H_
#define UI_GFX_GEOMETRY_SIZE_H_
namespace gfx {
class Size {
 public:
  Size() = default;
  Size(int w, int h) : w_(w), h_(h) {}
  int width() const { return w_; }
  int height() const { return h_; }
 private:
  int w_ = 0;
  int h_ = 0;
};
}
#endif
''',
    'mojo/public/cpp/bindings/receiver.h': r'''
#ifndef MOJO_PUBLIC_CPP_BINDINGS_RECEIVER_H_
#define MOJO_PUBLIC_CPP_BINDINGS_RECEIVER_H_
namespace mojo {
template <typename T>
class PendingRemote {
 public:
  PendingRemote() = default;
  explicit PendingRemote(T* impl) : impl_(impl) {}
  T* impl() const { return impl_; }
 private:
  T* impl_ = nullptr;
};
template <typename T>
class Receiver {
 public:
  explicit Receiver(T* impl) : impl_(impl) {}
  bool is_bound() const { return bound_; }
  void reset() { bound_ = false; }
  PendingRemote<T> BindNewPipeAndPassRemote() {
    bound_ = true;
    return PendingRemote<T>(impl_);
  }
 private:
  T* impl_ = nullptr;
  bool bound_ = false;
};
}
#endif
''',
    'services/media_session/public/cpp/media_metadata.h': r'''
#ifndef SERVICES_MEDIA_SESSION_PUBLIC_CPP_MEDIA_METADATA_H_
#define SERVICES_MEDIA_SESSION_PUBLIC_CPP_MEDIA_METADATA_H_
#include <string>
namespace media_session {
struct MediaMetadata {
  std::u16string title;
  std::u16string artist;
  std::u16string album;
};
}
#endif
''',
    'services/media_session/public/cpp/media_image.h': r'''
#ifndef SERVICES_MEDIA_SESSION_PUBLIC_CPP_MEDIA_IMAGE_H_
#define SERVICES_MEDIA_SESSION_PUBLIC_CPP_MEDIA_IMAGE_H_
#include <vector>
#include "ui/gfx/geometry/size.h"
#include "url/gurl.h"
namespace media_session {
struct MediaImage {
  GURL src;
  std::vector<gfx::Size> sizes;
};
}
#endif
''',
    'services/media_session/public/cpp/media_position.h': r'''
#ifndef SERVICES_MEDIA_SESSION_PUBLIC_CPP_MEDIA_POSITION_H_
#define SERVICES_MEDIA_SESSION_PUBLIC_CPP_MEDIA_POSITION_H_
#include "base/time/time.h"
namespace media_session {
class MediaPosition {
 public:
  MediaPosition() = default;
  MediaPosition(double rate, base::TimeDelta duration, base::TimeDelta position,
                base::TimeTicks updated_at = base::TimeTicks::Now())
      : rate_(rate), duration_(duration), position_(position), updated_at_(updated_at) {}
  base::TimeDelta GetPositionAtTime(base::TimeTicks now) const {
    const double dt = now.s - updated_at_.s;
    double pos = position_.s + dt * rate_;
    if (pos < 0.0) pos = 0.0;
    if (!duration_.is_max() && duration_.s > 0.0 && pos > duration_.s) pos = duration_.s;
    return base::Seconds(pos);
  }
  base::TimeDelta duration() const { return duration_; }
  double playback_rate() const { return rate_; }
 private:
  double rate_ = 1.0;
  base::TimeDelta duration_;
  base::TimeDelta position_;
  base::TimeTicks updated_at_;
};
}
#endif
''',
    'services/media_session/public/mojom/media_session.mojom.h': r'''
#ifndef SERVICES_MEDIA_SESSION_PUBLIC_MOJOM_MEDIA_SESSION_MOJOM_H_
#define SERVICES_MEDIA_SESSION_PUBLIC_MOJOM_MEDIA_SESSION_MOJOM_H_
#include <memory>
#include <optional>
#include <vector>
#include "base/containers/flat_map.h"
#include "services/media_session/public/cpp/media_image.h"
#include "services/media_session/public/cpp/media_metadata.h"
#include "services/media_session/public/cpp/media_position.h"
namespace media_session::mojom {
enum class MediaSessionAction {
  kPlay, kPause, kPreviousTrack, kNextTrack, kSeekBackward, kSeekForward,
  kSkipAd, kStop, kSeekTo, kScrubTo, kEnterPictureInPicture,
  kExitPictureInPicture, kSwitchAudioDevice, kToggleMicrophone, kToggleCamera,
  kHangUp, kRaise, kSetMute, kPreviousSlide, kNextSlide,
  kEnterAutoPictureInPicture, kSaveVideoFrame,
};
enum class MediaPlaybackState { kPaused, kPlaying };
enum class MediaAudioVideoState { kDeprecatedUnknown, kAudioOnly, kAudioVideo, kVideoOnly };
enum class MediaSessionImageType { kArtwork, kSourceIcon, kChapter };
struct MediaSession {
  enum class SuspendType { kSystem, kUI, kContent };
};
struct MediaSessionInfo {
  enum class SessionState { kActive, kDucking, kSuspended, kInactive };
  SessionState state = SessionState::kInactive;
  bool is_controllable = false;
  MediaPlaybackState playback_state = MediaPlaybackState::kPaused;
  std::optional<std::vector<MediaAudioVideoState>> audio_video_states;
};
using MediaSessionInfoPtr = std::unique_ptr<MediaSessionInfo>;
class MediaSessionObserver {
 public:
  virtual ~MediaSessionObserver() = default;
  virtual void MediaSessionInfoChanged(MediaSessionInfoPtr info) = 0;
  virtual void MediaSessionMetadataChanged(const std::optional<media_session::MediaMetadata>& metadata) = 0;
  virtual void MediaSessionActionsChanged(const std::vector<MediaSessionAction>& actions) = 0;
  virtual void MediaSessionImagesChanged(
      const base::flat_map<MediaSessionImageType, std::vector<media_session::MediaImage>>& images) = 0;
  virtual void MediaSessionPositionChanged(const std::optional<media_session::MediaPosition>& position) = 0;
};
}
#endif
''',
    'content/public/browser/media_session.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_MEDIA_SESSION_H_
#define CONTENT_PUBLIC_BROWSER_MEDIA_SESSION_H_
#include <map>
#include <string>
#include <utility>
#include <vector>
#include "base/time/time.h"
#include "mojo/public/cpp/bindings/receiver.h"
#include "services/media_session/public/mojom/media_session.mojom.h"
namespace content {
class RenderFrameHost;
class WebContents;
class MediaSession {
 public:
  using SuspendType = media_session::mojom::MediaSession::SuspendType;
  static MediaSession* GetIfExists(WebContents* wc) {
    auto it = Sessions().find(wc);
    return it == Sessions().end() ? nullptr : it->second;
  }
  static std::map<WebContents*, MediaSession*>& Sessions() {
    static std::map<WebContents*, MediaSession*> map;
    return map;
  }
  void AddObserver(mojo::PendingRemote<media_session::mojom::MediaSessionObserver> obs) {
    observers_.push_back(obs.impl());
  }
  media_session::mojom::MediaSessionInfoPtr GetMediaSessionInfoSync() {
    auto out = std::make_unique<media_session::mojom::MediaSessionInfo>();
    out->state = sync_state_;
    out->playback_state = sync_playback_;
    out->is_controllable = sync_controllable_;
    out->audio_video_states = sync_av_states_;
    return out;
  }
  void Resume(SuspendType) {
    sync_playback_ = media_session::mojom::MediaPlaybackState::kPlaying;
    calls_.emplace_back("resume", 0.0);
  }
  void Suspend(SuspendType) {
    sync_playback_ = media_session::mojom::MediaPlaybackState::kPaused;
    calls_.emplace_back("suspend", 0.0);
  }
  void Stop(SuspendType) {
    if (sync_state_ == media_session::mojom::MediaSessionInfo::SessionState::kInactive) {
      std::abort();
    }
    sync_state_ = media_session::mojom::MediaSessionInfo::SessionState::kInactive;
    sync_playback_ = media_session::mojom::MediaPlaybackState::kPaused;
    calls_.emplace_back("stop", 0.0);
  }
  void NextTrack() { calls_.emplace_back("next", 0.0); }
  void PreviousTrack() { calls_.emplace_back("previous", 0.0); }
  void Seek(base::TimeDelta d) {
    if (d.is_zero()) {
      std::abort();
    }
    calls_.emplace_back("seek", d.InSecondsF());
  }
  void SeekTo(base::TimeDelta d) { calls_.emplace_back("seekTo", d.InSecondsF()); }
  void EnterPictureInPicture() { ++enter_pip_calls_; }
  RenderFrameHost* GetRoutedFrame() { return nullptr; }
  media_session::mojom::MediaSessionInfo::SessionState sync_state_ =
      media_session::mojom::MediaSessionInfo::SessionState::kInactive;
  media_session::mojom::MediaPlaybackState sync_playback_ =
      media_session::mojom::MediaPlaybackState::kPaused;
  bool sync_controllable_ = true;
  std::optional<std::vector<media_session::mojom::MediaAudioVideoState>> sync_av_states_;
  std::vector<media_session::mojom::MediaSessionObserver*> observers_;
  std::vector<std::pair<std::string, double>> calls_;
  int enter_pip_calls_ = 0;
};
}
#endif
''',
    'ui/base/page_transition_types.h': r'''
#ifndef UI_BASE_PAGE_TRANSITION_TYPES_H_
#define UI_BASE_PAGE_TRANSITION_TYPES_H_
namespace ui {
enum PageTransition { PAGE_TRANSITION_TYPED = 1, PAGE_TRANSITION_FROM_ADDRESS_BAR = 2, PAGE_TRANSITION_AUTO_TOPLEVEL = 4 };
inline PageTransition PageTransitionFromInt(int v) { return static_cast<PageTransition>(v); }
}
#endif
''',
    'ui/gfx/image/image.h': r'''
#ifndef UI_GFX_IMAGE_IMAGE_H_
#define UI_GFX_IMAGE_IMAGE_H_
#include <memory>
#include <vector>
#include "base/memory/ref_counted_memory.h"
namespace gfx {
class Image {
 public:
  std::vector<uint8_t> png_bytes;
  bool IsEmpty() const { return png_bytes.empty(); }
  scoped_refptr<base::RefCountedMemory> As1xPNGBytes() const {
    if (png_bytes.empty()) return nullptr;
    auto mem = std::make_shared<base::RefCountedMemory>();
    mem->bytes = png_bytes;
    return scoped_refptr<base::RefCountedMemory>(std::move(mem));
  }
};
}
#endif
''',
    'chrome/app/chrome_command_ids.h': '#pragma once\n#define IDC_INSTALL_PWA 35022\n#define IDC_PRINT 35003\n',
    'chrome/common/chrome_isolated_world_ids.h': '#pragma once\n#define ISOLATED_WORLD_ID_CHROME_INTERNAL 1\n',
    'chrome/browser/ardia/ac_sensitive_args.h': '#pragma once\n#include <string>\nnamespace ardia { struct Secret { std::string v; const std::string& value() const { return v; } }; }\n',
    'chrome/browser/ardia/ac_engine.h': '#ifndef AC_ENGINE_H_\n#define AC_ENGINE_H_\n#endif\n',
    'chrome/browser/ardia/ac_profile_deletion.h': '#pragma once\n#include "base/files/file_path.h"\nnamespace ardia { inline bool g_deleting = false; inline bool IsProfileDeletionPending(const base::FilePath&) { return g_deleting; } }\n',
    'chrome/browser/ardia/ac_container_partitions.h': r'''
#ifndef AC_CONTAINER_PARTITIONS_H_
#define AC_CONTAINER_PARTITIONS_H_
#include <string>
#include "base/memory/scoped_refptr.h"
#include "content/public/browser/site_instance.h"
#include "url/gurl.h"
class Profile;
namespace content { class WebContents; }
namespace ardia {
inline bool g_container_site_available = true;
inline bool g_in_requested_partition = true;
inline std::string g_last_container_requested;
inline scoped_refptr<content::SiteInstance> ContainerSiteInstance(Profile*, const std::string& container, const GURL&) {
  g_last_container_requested = container;
  return g_container_site_available ? scoped_refptr<content::SiteInstance>(std::make_shared<content::SiteInstance>(container)) : nullptr;
}
inline bool IsInRequestedPartition(Profile*, const std::string& container, content::WebContents*) {
  g_last_container_requested = container;
  return g_in_requested_partition;
}
}
#endif
''',
    'chrome/browser/ardia/ac_devtools_call_shared.h': r'''
#ifndef CHROME_BROWSER_ARDIA_AC_DEVTOOLS_CALL_SHARED_H_
#define CHROME_BROWSER_ARDIA_AC_DEVTOOLS_CALL_SHARED_H_
#include <optional>
#include <string>
#include <string_view>
#include "base/functional/callback.h"
#include "base/time/time.h"
#include "base/values.h"
namespace content { class WebContents; }
namespace ardia {
using DevToolsReply = base::OnceCallback<void(std::optional<base::DictValue>, std::optional<std::string>)>;
using DevToolsPreCall = base::RepeatingCallback<std::optional<std::string>(content::WebContents*, std::string_view)>;
inline void CallDevTools(content::WebContents*, const std::string&, base::DictValue, std::optional<base::TimeDelta>, DevToolsReply reply, DevToolsPreCall = {}) {
  std::move(reply).Run(base::DictValue(), std::nullopt);
}
}
#endif
''',
    'chrome/browser/ardia/ac_page_commands.h': r'''
#ifndef AC_PAGE_COMMANDS_H_
#define AC_PAGE_COMMANDS_H_
#include <string_view>
#include <vector>
class Browser;
namespace content { class WebContents; }
namespace ardia {
inline std::vector<int> g_executed_tab_commands;
inline std::vector<int> g_executed_browser_commands;
inline bool g_command_result = true;
inline void FindInPage(content::WebContents*, std::string_view, bool) {}
inline void StopFindingInPage(content::WebContents*, bool) {}
inline void ZoomStepInPage(content::WebContents*, int) {}
inline void SetZoomInPage(content::WebContents*, double) {}
inline void ShowDevTools(content::WebContents*, std::string_view) {}
inline bool OpenBlockedPopup(content::WebContents*, int, bool) { return false; }
inline bool ExecuteChromeCommand(content::WebContents*, int command_id) {
  g_executed_tab_commands.push_back(command_id);
  return g_command_result;
}
inline bool ExecuteChromeCommand(Browser*, int command_id) {
  g_executed_browser_commands.push_back(command_id);
  return g_command_result;
}
}
#endif
''',
    'chrome/browser/ardia/ac_tab_info_shared.h': r'''
#ifndef AC_TAB_INFO_SHARED_H_
#define AC_TAB_INFO_SHARED_H_
#include "base/values.h"
namespace content { class WebContents; }
namespace ardia {
inline base::ListValue NavigationEntriesFor(content::WebContents*, bool) { return base::ListValue(); }
inline base::DictValue SecurityInfoFor(content::WebContents*) { return base::DictValue(); }
}
#endif
''',
    'chrome/browser/profiles/profile_observer.h': r'''
#ifndef CHROME_BROWSER_PROFILES_PROFILE_OBSERVER_H_
#define CHROME_BROWSER_PROFILES_PROFILE_OBSERVER_H_
class Profile;
class ProfileObserver {
 public:
  virtual ~ProfileObserver() = default;
  virtual void OnProfileWillBeDestroyed(Profile*) {}
};
#endif
''',
    'chrome/browser/profiles/profile.h': r'''
#ifndef CHROME_BROWSER_PROFILES_PROFILE_H_
#define CHROME_BROWSER_PROFILES_PROFILE_H_
#include <algorithm>
#include <vector>
#include "base/files/file_path.h"
#include "base/memory/weak_ptr.h"
#include "chrome/browser/profiles/profile_observer.h"
namespace content { class BrowserContext; }
class Profile {
 public:
  explicit Profile(std::string path = "/profiles/Default", bool otr = false, Profile* orig = nullptr)
      : path_(std::move(path)), otr_(otr), original_(orig ? orig : this) {}
  ~Profile() { NotifyWillBeDestroyed(); }
  void NotifyWillBeDestroyed() {
    shutting_down_ = true;
    auto list = observers_;
    for (auto* obs : list) obs->OnProfileWillBeDestroyed(this);
  }
  void AddObserver(ProfileObserver* obs) { observers_.push_back(obs); }
  void RemoveObserver(ProfileObserver* obs) {
    observers_.erase(std::remove(observers_.begin(), observers_.end(), obs), observers_.end());
  }
  static Profile* FromBrowserContext(Profile* p) { return p; }
  const base::FilePath& GetPath() const { return path_; }
  Profile* GetOriginalProfile() { return original_; }
  bool IsOffTheRecord() const { return otr_; }
  bool ShutdownStarted() const { return shutting_down_; }
  Profile* GetPrimaryOTRProfile(bool) { return otr_child_; }
  base::WeakPtr<Profile> GetWeakPtr() { return weak_factory_.GetWeakPtr(); }
  base::FilePath path_;
  bool otr_ = false;
  bool shutting_down_ = false;
  Profile* original_ = nullptr;
  Profile* otr_child_ = nullptr;
  std::vector<ProfileObserver*> observers_;
  base::WeakPtrFactory<Profile> weak_factory_{this};
};
#endif
''',
    'chrome/browser/profiles/profile_manager_observer.h': r'''
#ifndef CHROME_BROWSER_PROFILES_PROFILE_MANAGER_OBSERVER_H_
#define CHROME_BROWSER_PROFILES_PROFILE_MANAGER_OBSERVER_H_
class Profile;
class ProfileManagerObserver {
 public:
  virtual ~ProfileManagerObserver() = default;
  virtual void OnProfileAdded(Profile*) {}
  virtual void OnProfileManagerDestroying() {}
};
#endif
''',
    'chrome/browser/profiles/profile_manager.h': r'''
#ifndef CHROME_BROWSER_PROFILES_PROFILE_MANAGER_H_
#define CHROME_BROWSER_PROFILES_PROFILE_MANAGER_H_
#include <algorithm>
#include <map>
#include <vector>
#include "base/files/file_path.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_manager_observer.h"
class ProfileManager {
 public:
  ~ProfileManager() {
    auto list = observers_;
    for (auto* obs : list) obs->OnProfileManagerDestroying();
  }
  static base::FilePath GetInitialProfileDir() { return base::FilePath("Default"); }
  base::FilePath user_data_dir() const { return base::FilePath("/profiles"); }
  Profile* GetProfileByPath(const base::FilePath& path) {
    auto it = by_path_.find(path);
    return it == by_path_.end() ? nullptr : it->second;
  }
  std::vector<Profile*> GetLoadedProfiles() const {
    std::vector<Profile*> out;
    for (const auto& [p, prof] : by_path_) out.push_back(prof);
    return out;
  }
  void AddProfile(Profile* profile) {
    by_path_[profile->GetPath()] = profile;
    for (auto* obs : observers_) obs->OnProfileAdded(profile);
  }
  void AddObserver(ProfileManagerObserver* obs) { observers_.push_back(obs); }
  void RemoveObserver(ProfileManagerObserver* obs) {
    observers_.erase(std::remove(observers_.begin(), observers_.end(), obs), observers_.end());
  }
  std::map<base::FilePath, Profile*> by_path_;
  std::vector<ProfileManagerObserver*> observers_;
};
#endif
''',
    'chrome/browser/browser_process.h': r'''
#ifndef CHROME_BROWSER_BROWSER_PROCESS_H_
#define CHROME_BROWSER_BROWSER_PROCESS_H_
#include "chrome/browser/profiles/profile_manager.h"
class BrowserProcess {
 public:
  ProfileManager* profile_manager() { return &manager_; }
  ProfileManager manager_;
};
inline BrowserProcess* g_browser_process = nullptr;
#endif
''',
    'components/content_settings/core/common/content_settings.h': r'''
#ifndef CONTENT_SETTINGS_H_
#define CONTENT_SETTINGS_H_
enum ContentSetting { CONTENT_SETTING_DEFAULT = 0, CONTENT_SETTING_ALLOW = 1, CONTENT_SETTING_BLOCK = 2 };
#endif
''',
    'components/content_settings/core/common/content_settings_types.h': r'''
#ifndef CONTENT_SETTINGS_TYPES_H_
#define CONTENT_SETTINGS_TYPES_H_
enum class ContentSettingsType { AUTO_PICTURE_IN_PICTURE };
#endif
''',
    'components/content_settings/core/browser/host_content_settings_map.h': r'''
#ifndef HOST_CONTENT_SETTINGS_MAP_H_
#define HOST_CONTENT_SETTINGS_MAP_H_
#include <map>
#include "components/content_settings/core/common/content_settings.h"
#include "components/content_settings/core/common/content_settings_types.h"
class HostContentSettingsMap {
 public:
  void SetDefaultContentSetting(ContentSettingsType type, ContentSetting setting) {
    settings_[type] = setting;
  }
  std::map<ContentSettingsType, ContentSetting> settings_;
};
#endif
''',
    'chrome/browser/content_settings/host_content_settings_map_factory.h': r'''
#ifndef HOST_CONTENT_SETTINGS_MAP_FACTORY_H_
#define HOST_CONTENT_SETTINGS_MAP_FACTORY_H_
#include <map>
#include "components/content_settings/core/browser/host_content_settings_map.h"
class Profile;
class HostContentSettingsMapFactory {
 public:
  static HostContentSettingsMap* GetForProfile(Profile* profile) {
    return &Maps()[profile];
  }
  static std::map<Profile*, HostContentSettingsMap>& Maps() {
    static std::map<Profile*, HostContentSettingsMap> maps;
    return maps;
  }
};
#endif
''',
    'components/sessions/core/session_id.h': r'''
#ifndef SESSION_ID_H_
#define SESSION_ID_H_
class SessionID {
 public:
  explicit SessionID(int id = -1) : id_(id) {}
  int id() const { return id_; }
 private:
  int id_;
};
#endif
''',
    'components/sessions/core/serialized_navigation_entry.h': r'''
#ifndef SERIALIZED_NAVIGATION_ENTRY_H_
#define SERIALIZED_NAVIGATION_ENTRY_H_
#include <string>
#include "base/pickle.h"
#include "url/gurl.h"
namespace sessions {
class SerializedNavigationEntry {
 public:
  bool ReadFromPickle(base::PickleIterator* it) {
    std::string spec;
    if (!it->ReadString(&spec)) return false;
    url_ = GURL(std::move(spec));
    return true;
  }
  const GURL& virtual_url() const { return url_; }
 private:
  GURL url_;
};
}
#endif
''',
    'components/sessions/core/serialized_user_agent_override.h': r'''
#ifndef SERIALIZED_USER_AGENT_OVERRIDE_H_
#define SERIALIZED_USER_AGENT_OVERRIDE_H_
namespace sessions { struct SerializedUserAgentOverride {}; }
#endif
''',
    'components/sessions/content/content_serialized_navigation_builder.h': r'''
#ifndef CONTENT_SERIALIZED_NAVIGATION_BUILDER_H_
#define CONTENT_SERIALIZED_NAVIGATION_BUILDER_H_
#include <memory>
#include <vector>
#include "components/sessions/core/serialized_navigation_entry.h"
#include "content/public/browser/navigation_entry.h"
class Profile;
namespace sessions {
class ContentSerializedNavigationBuilder {
 public:
  static std::vector<std::unique_ptr<content::NavigationEntry>> ToNavigationEntries(
      const std::vector<SerializedNavigationEntry>& navs, Profile*) {
    std::vector<std::unique_ptr<content::NavigationEntry>> out;
    for (const auto& n : navs) out.push_back(std::make_unique<content::NavigationEntry>(n.virtual_url()));
    return out;
  }
};
}
#endif
''',
    'content/public/browser/browser_thread.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_BROWSER_THREAD_H_
#define CONTENT_PUBLIC_BROWSER_BROWSER_THREAD_H_
#include "base/task/single_thread_task_runner.h"
namespace content {
struct BrowserThreadTraits {};
inline base::SingleThreadTaskRunner* GetUIThreadTaskRunner(BrowserThreadTraits) {
  return base::SingleThreadTaskRunner::GetCurrentDefault();
}
}
#endif
''',
    'content/public/browser/navigation_entry.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_NAVIGATION_ENTRY_H_
#define CONTENT_PUBLIC_BROWSER_NAVIGATION_ENTRY_H_
#include "url/gurl.h"
namespace content {
struct NavigationEntry {
  explicit NavigationEntry(GURL u = {}) : url(std::move(u)) {}
  GURL url;
};
}
#endif
''',
    'content/public/browser/navigation_controller.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_NAVIGATION_CONTROLLER_H_
#define CONTENT_PUBLIC_BROWSER_NAVIGATION_CONTROLLER_H_
#include <memory>
#include <vector>
#include "content/public/browser/navigation_entry.h"
#include "ui/base/page_transition_types.h"
#include "url/gurl.h"
namespace content {
enum class RestoreType { kRestored };
enum class ReloadType { NORMAL, BYPASSING_CACHE };
class NavigationController {
 public:
  struct LoadURLParams {
    explicit LoadURLParams(GURL u) : url(std::move(u)) {}
    GURL url;
    ui::PageTransition transition_type = ui::PAGE_TRANSITION_AUTO_TOPLEVEL;
    bool has_user_gesture = false;
    bool should_replace_current_entry = false;
  };
  void LoadURLWithParams(const LoadURLParams&) {}
  bool CanGoBack() const { return false; }
  void GoBack() {}
  bool CanGoForward() const { return false; }
  void GoForward() {}
  bool CanGoToOffset(int) const { return false; }
  void GoToOffset(int) {}
  void Reload(ReloadType, bool) {}
  void LoadIfNecessary() { ++load_if_necessary_calls; }
  void Restore(int selected, RestoreType, std::vector<std::unique_ptr<NavigationEntry>>* entries) {
    restored_selected = selected;
    restored_count = static_cast<int>(entries->size());
  }
  int load_if_necessary_calls = 0;
  int restored_selected = -1;
  int restored_count = 0;
};
}
#endif
''',
    'content/public/browser/page.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_PAGE_H_
#define CONTENT_PUBLIC_BROWSER_PAGE_H_
namespace content {
class Page {
 public:
  bool IsPrimary() const { return true; }
};
}
#endif
''',
    'content/public/browser/global_routing_id.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_GLOBAL_ROUTING_ID_H_
#define CONTENT_PUBLIC_BROWSER_GLOBAL_ROUTING_ID_H_
namespace content {
struct ChildProcessId {
  int value = 0;
  int GetUnsafeValue() const { return value; }
};
struct GlobalRenderFrameHostId {
  bool operator==(const GlobalRenderFrameHostId& other) const {
    return child_id.value == other.child_id.value && frame_routing_id == other.frame_routing_id;
  }
  ChildProcessId child_id;
  int frame_routing_id = 0;
};
}
#endif
''',
    'content/public/browser/media_player_id.h': r'''
#pragma once
#include "content/public/browser/global_routing_id.h"
namespace content {
struct MediaPlayerId {
  GlobalRenderFrameHostId frame_routing_id;
  int player_id;
};
}
''',
    'ui/views/widget/widget.h': r'''
#pragma once
namespace views {
class Widget {
 public:
  static Widget* GetWidgetForNativeWindow(Widget* window) { return window; }
  bool IsClosed() const { return false; }
  void Activate() { ++activations; }
  int activations = 0;
};
}
''',
    'chrome/browser/ui/views/overlay/video_overlay_window_views.h': r'''
#pragma once
#include "ui/views/widget/widget.h"
class VideoOverlayWindowViews : public views::Widget {};
''',
    'content/public/browser/video_picture_in_picture_window_controller.h': r'''
#pragma once
#include "chrome/browser/ui/views/overlay/video_overlay_window_views.h"
namespace content {
class WebContents;
struct PictureInPictureWindowController {
  static PictureInPictureWindowController* GetOrCreateVideoPictureInPictureController(WebContents*) {
    static PictureInPictureWindowController instance;
    return &instance;
  }
  VideoOverlayWindowViews* GetWindowForTesting() { return &window; }
  VideoOverlayWindowViews window;
};
}
''',
    'content/public/browser/render_frame_host.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_RENDER_FRAME_HOST_H_
#define CONTENT_PUBLIC_BROWSER_RENDER_FRAME_HOST_H_
#include <string>
#include <vector>
#include "base/functional/callback.h"
#include "content/public/browser/global_routing_id.h"
#include "content/public/browser/page.h"
#include "url/gurl.h"
#include "url/origin.h"
namespace content {
class RenderWidgetHost;
class RenderFrameHost {
 public:
  GlobalRenderFrameHostId GetGlobalId() const { return id; }
  bool IsRenderFrameLive() const { return live; }
  bool IsActive() const { return true; }
  Page& GetPage() { return page_; }
  const GURL& GetLastCommittedURL() const { return url_; }
  const url::Origin& GetLastCommittedOrigin() const { return origin_; }
  RenderFrameHost* GetParentOrOuterDocument() { return nullptr; }
  RenderFrameHost* GetParent() { return nullptr; }
  RenderWidgetHost* GetRenderWidgetHost() { return nullptr; }
  template <typename Fn>
  void ForEachRenderFrameHost(Fn&& fn) { fn(this); }
  void ExecuteJavaScriptInIsolatedWorld(const std::u16string& script, base::OnceClosure, int) {
    executed_scripts_.push_back(script);
  }
  GlobalRenderFrameHostId id;
  bool live = true;
  Page page_;
  GURL url_;
  url::Origin origin_;
  std::vector<std::u16string> executed_scripts_;
};
}
#endif
''',
    'content/public/browser/site_instance.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_SITE_INSTANCE_H_
#define CONTENT_PUBLIC_BROWSER_SITE_INSTANCE_H_
#include <string>
namespace content {
struct SiteInstance {
  explicit SiteInstance(std::string c = {}) : container(std::move(c)) {}
  std::string container;
};
}
#endif
''',
    'content/public/browser/visibility.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_VISIBILITY_H_
#define CONTENT_PUBLIC_BROWSER_VISIBILITY_H_
namespace content { enum class Visibility { HIDDEN, VISIBLE }; }
#endif
''',
    'content/public/browser/web_contents.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_WEB_CONTENTS_H_
#define CONTENT_PUBLIC_BROWSER_WEB_CONTENTS_H_
#include "ui/views/widget/widget.h"
#include <cstdint>
#include <map>
#include <memory>
#include <string>
#include <vector>
#include "base/memory/weak_ptr.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/site_instance.h"
#include "content/public/browser/visibility.h"
class Profile;
namespace content {
class WebContentsObserver;
class WebContents {
 public:
  struct CreateParams {
    CreateParams(Profile* p, SiteInstance* si = nullptr) : profile(p), site_instance(si) {}
    Profile* profile;
    SiteInstance* site_instance;
    bool initially_hidden = false;
  };
  static std::unique_ptr<WebContents> Create(const CreateParams& params) {
    auto wc = std::make_unique<WebContents>(params.profile);
    wc->visibility_ = params.initially_hidden ? Visibility::HIDDEN : Visibility::VISIBLE;
    if (params.site_instance) wc->container_ = params.site_instance->container;
    return wc;
  }
  explicit WebContents(Profile* p = nullptr, int id = 100) : profile_(p), tab_id_(id) {}
  ~WebContents();
  Profile* GetBrowserContext() const { return profile_; }
  NavigationController& GetController() { return controller_; }
  RenderFrameHost* GetPrimaryMainFrame() { return &main_frame_; }
  RenderFrameHost* GetFocusedFrame() { return focused_frame_; }
  Visibility GetVisibility() const { return visibility_; }
  bool WasDiscarded() const { return discarded_; }
  bool IsFullscreen() const { return false; }
  auto* GetTopLevelNativeWindow() { return &window_; }
  views::Widget window_;
  bool HasPictureInPictureVideo() const { return pip_video_; }
  bool HasPictureInPictureDocument() const { return pip_document_; }
  bool IsLoading() const { return shows_loading_ui_; }
  bool ShouldShowLoadingUI() const { return shows_loading_ui_; }
  int GetCrashedErrorCode() const { return -139; }
  GURL GetVisibleURL() const { return main_frame_.url_; }
  GURL GetLastCommittedURL() const { return main_frame_.url_; }
  std::u16string GetTitle() const { return title_; }
  std::optional<uint32_t> GetThemeColor() const { return std::nullopt; }
  void UpdateWebContentsVisibility(Visibility v) { visibility_ = v; }
  void DispatchBeforeUnload(bool auto_cancel) { before_unload_calls_.push_back(auto_cancel); }
  void ClosePage() { ++close_page_calls_; }
  void ExitFullscreen(bool) {}
  void Stop() {}
  void SetAudioMuted(bool muted) { audio_muted_ = muted; }
  bool IsAudioMuted() const { return audio_muted_; }
  void Focus() {}
  void SetPageFrozen(bool) {}
  std::unique_ptr<WebContents> Clone() {
    if (!allow_clone_) return nullptr;
    auto copy = std::make_unique<WebContents>(profile_, tab_id_ + 1);
    copy->cloned_from_ = this;
    return copy;
  }
  base::WeakPtr<WebContents> GetWeakPtr() { return weak_factory_.GetWeakPtr(); }
  void SetUserData(const void* key, std::shared_ptr<void> data) { user_data_[key] = std::move(data); }
  void* GetUserData(const void* key) const { auto it = user_data_.find(key); return it == user_data_.end() ? nullptr : it->second.get(); }
  void AddObserver(WebContentsObserver* o) { observers_.push_back(o); }
  void RemoveObserver(WebContentsObserver* o);
  Profile* profile_ = nullptr;
  int tab_id_ = 100;
  Visibility visibility_ = Visibility::HIDDEN;
  bool discarded_ = false;
  bool pip_video_ = false;
  bool pip_document_ = false;
  bool shows_loading_ui_ = false;
  std::vector<bool> before_unload_calls_;
  int close_page_calls_ = 0;
  std::u16string title_;
  std::string container_;
  bool allow_clone_ = true;
  bool audio_muted_ = false;
  WebContents* cloned_from_ = nullptr;
  NavigationController controller_;
  RenderFrameHost main_frame_;
  RenderFrameHost* focused_frame_ = &main_frame_;
  std::map<const void*, std::shared_ptr<void>> user_data_;
  std::vector<WebContentsObserver*> observers_;
  base::WeakPtrFactory<WebContents> weak_factory_{this};
};
}
#endif
''',
    'content/public/browser/web_contents_observer.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_WEB_CONTENTS_OBSERVER_H_
#define CONTENT_PUBLIC_BROWSER_WEB_CONTENTS_OBSERVER_H_
#include <algorithm>
#include "content/public/browser/web_contents.h"
namespace content {
class WebContentsObserver {
 public:
  explicit WebContentsObserver(WebContents* wc) : wc_(wc) { if (wc_) wc_->AddObserver(this); }
  virtual ~WebContentsObserver() { if (wc_) wc_->RemoveObserver(this); }
  virtual void WebContentsDestroyed() {}
  WebContents* web_contents() const { return wc_; }
  void ClearWebContents() { wc_ = nullptr; }
 private:
  WebContents* wc_ = nullptr;
};
inline void WebContents::RemoveObserver(WebContentsObserver* o) {
  observers_.erase(std::remove(observers_.begin(), observers_.end(), o), observers_.end());
}
}
#endif
''',
    'content/public/browser/web_contents_user_data.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_WEB_CONTENTS_USER_DATA_H_
#define CONTENT_PUBLIC_BROWSER_WEB_CONTENTS_USER_DATA_H_
#include <memory>
#include <utility>
#include "content/public/browser/web_contents.h"
#define WEB_CONTENTS_USER_DATA_KEY_DECL() static const int kUserDataKey
#define WEB_CONTENTS_USER_DATA_KEY_IMPL(T) const int T::kUserDataKey = 0
namespace content {
template <typename T>
class WebContentsUserData {
 public:
  explicit WebContentsUserData(WebContents& wc) : wc_(wc) {}
  virtual ~WebContentsUserData() = default;
  template <typename... Args>
  static void CreateForWebContents(WebContents* wc, Args&&... args) {
    if (!FromWebContents(wc)) {
      wc->SetUserData(&T::kUserDataKey, std::shared_ptr<T>(new T(wc, std::forward<Args>(args)...)));
    }
  }
  static T* FromWebContents(WebContents* wc) {
    return wc ? static_cast<T*>(wc->GetUserData(&T::kUserDataKey)) : nullptr;
  }
  WebContents& GetWebContents() { return wc_; }
 private:
  WebContents& wc_;
};
}
#endif
''',
    'chrome/browser/ui/tabs/tab_enums.h': r'''
#pragma once
struct AddTabTypes { static constexpr int ADD_NONE = 0; static constexpr int ADD_ACTIVE = 1; };
enum class TabMutedReason { kNone, kExtension, kAudioIndicator, kContentSetting, kContentSettingChrome };
''',
    'chrome/browser/ui/tabs/tab_muted_utils.h': r'''
#ifndef CHROME_BROWSER_UI_TABS_TAB_MUTED_UTILS_H_
#define CHROME_BROWSER_UI_TABS_TAB_MUTED_UTILS_H_
#include <memory>
#include <string>
#include "chrome/browser/ui/tabs/tab_enums.h"
#include "content/public/browser/web_contents.h"
struct LastMuteMetadata {
  static const void* Key() { static const int key = 0; return &key; }
  TabMutedReason reason = TabMutedReason::kNone;
};
inline TabMutedReason GetTabAudioMutedReason(content::WebContents* contents) {
  auto* metadata = static_cast<LastMuteMetadata*>(contents->GetUserData(LastMuteMetadata::Key()));
  return metadata ? metadata->reason : TabMutedReason::kNone;
}
inline bool SetTabAudioMuted(content::WebContents* contents, bool mute, TabMutedReason reason, const std::string&) {
  auto metadata = std::make_shared<LastMuteMetadata>();
  metadata->reason = reason;
  contents->SetUserData(LastMuteMetadata::Key(), metadata);
  contents->SetAudioMuted(mute);
  return true;
}
#endif
''',
    'chrome/browser/ui/tabs/tab_strip_model.h': r'''
#ifndef TAB_STRIP_MODEL_H_
#define TAB_STRIP_MODEL_H_
#include <memory>
#include <vector>
#include "content/public/browser/web_contents.h"
class TabStripModel {
 public:
  static constexpr int kNoTab = -1;
  int count() const { return static_cast<int>(tabs_.size()); }
  int active_index() const { return active_index_; }
  void InsertWebContentsAt(int index, std::unique_ptr<content::WebContents> wc, int add_types) {
    if (index < 0 || index > count()) index = count();
    tabs_.insert(tabs_.begin() + index, std::move(wc));
    if (add_types & 1) active_index_ = index;
  }
  int GetIndexOfWebContents(const content::WebContents* wc) const {
    for (int i = 0; i < count(); ++i) {
      if (tabs_[static_cast<size_t>(i)].get() == wc) return i;
    }
    return kNoTab;
  }
  void ActivateTabAt(int index) { active_index_ = index; ++activate_calls_; }
  std::vector<std::unique_ptr<content::WebContents>> tabs_;
  int active_index_ = 0;
  int activate_calls_ = 0;
};
#endif
''',
    'chrome/browser/ui/browser.h': r'''
#ifndef CHROME_BROWSER_UI_BROWSER_H_
#define CHROME_BROWSER_UI_BROWSER_H_
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "components/sessions/core/session_id.h"
class Profile;
class Browser {
 public:
  explicit Browser(Profile* p = nullptr, int session_id = 77) : profile_(p), session_id_(session_id) {}
  Profile* GetProfile() const { return profile_; }
  SessionID GetSessionID() const { return session_id_; }
  TabStripModel* GetTabStripModel() { return &model_; }
  Profile* profile_ = nullptr;
  SessionID session_id_;
  TabStripModel model_;
};
#endif
''',
    'chrome/browser/ui/browser_tabrestore.h': r'''
#ifndef BROWSER_TABRESTORE_H_
#define BROWSER_TABRESTORE_H_
#include <optional>
#include <string>
#include <vector>
#include "base/time/time.h"
#include "chrome/browser/ui/browser.h"
#include "components/sessions/core/serialized_navigation_entry.h"
#include "components/sessions/core/serialized_user_agent_override.h"
#include "content/public/browser/web_contents.h"
namespace chrome {
inline int g_add_restored_tab_calls = 0;
inline int g_add_restored_tab_selected = -1;
inline bool g_add_restored_tab_foreground = false;
inline bool g_add_restored_tab_succeeds = true;
inline content::WebContents* AddRestoredTab(
    Browser* browser,
    const std::vector<sessions::SerializedNavigationEntry>& navs,
    int index,
    int selected,
    const std::string&,
    std::optional<int>,
    bool select,
    bool,
    base::TimeTicks,
    base::Time,
    void*,
    const sessions::SerializedUserAgentOverride&,
    std::vector<int>,
    bool,
    std::optional<int>) {
  ++g_add_restored_tab_calls;
  g_add_restored_tab_selected = selected;
  g_add_restored_tab_foreground = select;
  if (!g_add_restored_tab_succeeds || navs.empty()) return nullptr;
  auto wc = std::make_unique<content::WebContents>(browser->GetProfile(), 200 + g_add_restored_tab_calls);
  content::WebContents* raw = wc.get();
  browser->GetTabStripModel()->InsertWebContentsAt(index, std::move(wc), select ? 1 : 0);
  return raw;
}
}
#endif
''',
    'chrome/browser/devtools/devtools_window.h': r'''
#ifndef DEVTOOLS_WINDOW_H_
#define DEVTOOLS_WINDOW_H_
#include <map>
namespace content { class WebContents; }
struct DevToolsWindow {
  static inline void (*ardia_devtools_changed)(content::WebContents*) = nullptr;
  static inline std::map<content::WebContents*, DevToolsWindow*> windows;
  static DevToolsWindow* GetInstanceForInspectedWebContents(content::WebContents* tab) {
    return windows.contains(tab) ? windows.at(tab) : nullptr;
  }
  void CloseWindow() { ++closes; }
  int closes = 0;
};
#endif
''',
    'chrome/browser/picture_in_picture/picture_in_picture_window_manager.h': r'''
#ifndef PIP_WINDOW_MANAGER_H_
#define PIP_WINDOW_MANAGER_H_
namespace content { class WebContents; }
class PictureInPictureWindowManager {
 public:
  static PictureInPictureWindowManager* GetInstance() {
    static PictureInPictureWindowManager instance;
    return &instance;
  }
  content::WebContents* GetWebContents() const { return active_; }
  content::WebContents* GetChildWebContents() const { return child_; }
  content::WebContents* child_ = nullptr;
  void ExitPictureInPicture() { ++exit_calls_; active_ = nullptr; }
  content::WebContents* active_ = nullptr;
  int exit_calls_ = 0;
};
#endif
''',
    'chrome/browser/ui/exclusive_access/exclusive_access_manager.h': r'''
#ifndef EXCLUSIVE_ACCESS_MANAGER_H_
#define EXCLUSIVE_ACCESS_MANAGER_H_
#include <map>
class Browser;
namespace content { class WebContents; }
class ExclusiveAccessManager {
 public:
  static ExclusiveAccessManager* From(Browser* browser) {
    auto it = Managers().find(browser);
    return it == Managers().end() ? nullptr : it->second;
  }
  static std::map<Browser*, ExclusiveAccessManager*>& Managers() {
    static std::map<Browser*, ExclusiveAccessManager*> map;
    return map;
  }
  void OnTabDeactivated(content::WebContents* wc) { deactivated_.push_back(wc); }
  std::vector<content::WebContents*> deactivated_;
};
#endif
''',
    'chrome/browser/resource_coordinator/lifecycle_unit_state.mojom.h': '#pragma once\nnamespace mojom { enum class LifecycleUnitDiscardReason { EXTERNAL }; }\n',
    'chrome/browser/resource_coordinator/tab_lifecycle_unit_external.h': r'''
#pragma once
#include "chrome/browser/resource_coordinator/lifecycle_unit_state.mojom.h"
namespace content { class WebContents; }
namespace resource_coordinator {
struct TabLifecycleUnitExternal {
  static inline bool available = false;
  static inline bool (*discard)(content::WebContents*) = nullptr;
  static TabLifecycleUnitExternal* FromWebContents(content::WebContents* contents) {
    static TabLifecycleUnitExternal unit;
    unit.contents_ = contents;
    return available ? &unit : nullptr;
  }
  bool DiscardTab(::mojom::LifecycleUnitDiscardReason) { return discard && discard(contents_); }
  content::WebContents* contents_ = nullptr;
};
}
''',
    'components/zoom/zoom_controller.h': '#pragma once\nnamespace zoom { struct ZoomController { static double GetZoomLevelForWebContents(content::WebContents*) { return 0; } }; }\n',
    'third_party/blink/public/common/page/page_zoom.h': '#pragma once\nnamespace blink { inline double ZoomFactorToZoomLevel(double f) { return f; } }\n',
    'components/autofill/core/common/aliases.h': '#pragma once\nnamespace autofill { enum class AutofillSuggestionTriggerSource { kFormControlElementClicked, kManualFallbackPasswords }; }\n',
    'components/autofill/core/common/unique_ids.h': '#pragma once\nnamespace autofill { struct FormData {}; struct LocalFrameToken { int token = 0; bool operator==(const LocalFrameToken&) const = default; }; struct FormGlobalId { int id = 0; }; struct FieldGlobalId { int id = 0; LocalFrameToken frame_token{}; bool operator==(const FieldGlobalId&) const = default; }; }\n',
    'components/autofill/core/browser/foundations/autofill_manager.h': r'''
#ifndef AUTOFILL_MANAGER_H_
#define AUTOFILL_MANAGER_H_
#include <vector>
#include "base/memory/weak_ptr.h"
#include "components/autofill/core/browser/foundations/autofill_driver.h"
#include "components/autofill/core/common/unique_ids.h"
namespace autofill {
class AutofillManager {
 public:
  enum class LifecycleState { kInactive, kActive, kPendingReset, kPendingDeletion };
  class Observer {
   public:
    virtual ~Observer() = default;
    virtual void OnAutofillManagerStateChanged(AutofillManager&, LifecycleState, LifecycleState) {}
    virtual void OnBeforeFocusOnFormField(AutofillManager&, FormGlobalId, FieldGlobalId) {}
    virtual void OnBeforeAskForValuesToFill(AutofillManager&, FormGlobalId, FieldGlobalId, const FormData&) {}
    virtual void OnBeforeFocusOnNonFormField(AutofillManager&) {}
  };
  explicit AutofillManager(AutofillDriver* driver = nullptr) : driver_(driver) {}
  AutofillDriver& driver() { return *driver_; }
  base::WeakPtr<AutofillManager> GetWeakPtr() { return weak_factory_.GetWeakPtr(); }
  void NotifyFocus(FieldGlobalId field) { for (auto* o : observers_) o->OnBeforeFocusOnFormField(*this, {}, field); }
  void NotifyBlur() { for (auto* o : observers_) o->OnBeforeFocusOnNonFormField(*this); }
  void NotifyStateChanged(LifecycleState prev, LifecycleState next) { for (auto* o : observers_) o->OnAutofillManagerStateChanged(*this, prev, next); }
  AutofillDriver* driver_ = nullptr;
  std::vector<Observer*> observers_;
  base::WeakPtrFactory<AutofillManager> weak_factory_{this};
};
}
#endif
''',
    'components/autofill/core/browser/foundations/autofill_driver.h': r'''
#ifndef AUTOFILL_DRIVER_H_
#define AUTOFILL_DRIVER_H_
#include "components/autofill/core/common/aliases.h"
#include "components/autofill/core/common/unique_ids.h"
namespace autofill {
class AutofillDriver {
 public:
  virtual ~AutofillDriver() = default;
  virtual LocalFrameToken GetFrameToken() const = 0;
  virtual void RendererShouldTriggerSuggestions(FieldGlobalId, AutofillSuggestionTriggerSource) = 0;
};
}
#endif
''',
    'components/autofill/content/browser/content_autofill_driver.h': r'''
#ifndef CONTENT_AUTOFILL_DRIVER_H_
#define CONTENT_AUTOFILL_DRIVER_H_
#include <map>
#include "components/autofill/core/browser/foundations/autofill_driver.h"
#include "components/autofill/core/browser/foundations/autofill_manager.h"
namespace content { class RenderFrameHost; }
namespace autofill {
class ContentAutofillDriver : public AutofillDriver {
 public:
  static ContentAutofillDriver* GetForRenderFrameHost(content::RenderFrameHost* rfh) {
    auto it = Drivers().find(rfh);
    return it == Drivers().end() ? nullptr : it->second;
  }
  static std::map<content::RenderFrameHost*, ContentAutofillDriver*>& Drivers() {
    static std::map<content::RenderFrameHost*, ContentAutofillDriver*> map;
    return map;
  }
  bool IsActive() const { return active_; }
  LocalFrameToken GetFrameToken() const override { return frame_token_; }
  AutofillManager& GetAutofillManager() { return manager_; }
  void RendererShouldTriggerSuggestions(FieldGlobalId field, AutofillSuggestionTriggerSource source) override {
    triggered_field_ = field;
    triggered_source_ = source;
    ++trigger_count_;
  }
  bool active_ = true;
  LocalFrameToken frame_token_{7};
  AutofillManager manager_{this};
  FieldGlobalId triggered_field_{};
  AutofillSuggestionTriggerSource triggered_source_ = AutofillSuggestionTriggerSource::kFormControlElementClicked;
  int trigger_count_ = 0;
};
}
#endif
''',
    'components/autofill/content/browser/content_autofill_client.h': r'''
#ifndef CONTENT_AUTOFILL_CLIENT_H_
#define CONTENT_AUTOFILL_CLIENT_H_
#include <map>
#include "components/autofill/core/browser/foundations/autofill_manager.h"
namespace content { class WebContents; }
namespace autofill {
class ContentAutofillClient {
 public:
  static ContentAutofillClient* FromWebContents(content::WebContents* wc) {
    auto it = Clients().find(wc);
    return it == Clients().end() ? nullptr : it->second;
  }
  static std::map<content::WebContents*, ContentAutofillClient*>& Clients() {
    static std::map<content::WebContents*, ContentAutofillClient*> map;
    return map;
  }
  AutofillManager* manager_ = nullptr;
};
}
#endif
''',
    'components/autofill/core/browser/foundations/scoped_autofill_managers_observation.h': r'''
#ifndef SCOPED_AUTOFILL_MANAGERS_OBSERVATION_H_
#define SCOPED_AUTOFILL_MANAGERS_OBSERVATION_H_
#include "components/autofill/content/browser/content_autofill_client.h"
namespace autofill {
class ScopedAutofillManagersObservation {
 public:
  enum class InitializationPolicy { kObservePreexistingManagers };
  explicit ScopedAutofillManagersObservation(AutofillManager::Observer* obs) : obs_(obs) {}
  void Observe(ContentAutofillClient* client, InitializationPolicy) {
    if (client && client->manager_) client->manager_->observers_.push_back(obs_);
  }
 private:
  AutofillManager::Observer* obs_;
};
}
#endif
''',
    'extensions/common/extension.h': r'''
#ifndef EXTENSIONS_COMMON_EXTENSION_H_
#define EXTENSIONS_COMMON_EXTENSION_H_
#include <string>
namespace extensions {
class Extension {
 public:
  std::string id_;
  std::string name_;
  std::string version_;
  const std::string& id() const { return id_; }
  const std::string& name() const { return name_; }
  std::string VersionString() const { return version_; }
};
}
#endif
''',
    'extensions/browser/extension_install_prompt_client.h': r'''
#ifndef EXTENSION_INSTALL_PROMPT_CLIENT_H_
#define EXTENSION_INSTALL_PROMPT_CLIENT_H_
#include "base/functional/callback.h"
namespace extensions {
class ExtensionInstallPromptClient {
 public:
  enum class Result { ACCEPTED, USER_CANCELED, ABORTED };
  struct DoneCallbackPayload {
    explicit DoneCallbackPayload(Result r) : result(r) {}
    Result result;
  };
  using DoneCallback = base::OnceCallback<void(DoneCallbackPayload)>;
};
}
#endif
''',
    'extensions/browser/install_prompt_data.h': r'''
#ifndef INSTALL_PROMPT_DATA_H_
#define INSTALL_PROMPT_DATA_H_
#include <string>
#include <vector>
#include "extensions/common/extension.h"
#include "ui/gfx/image/image.h"
namespace extensions {
class InstallPromptData {
 public:
  enum PromptType { INSTALL_PROMPT, RE_ENABLE_PROMPT, PERMISSIONS_PROMPT, EXTERNAL_INSTALL_PROMPT, REMOTE_INSTALL_PROMPT, REPAIR_PROMPT, OTHER_PROMPT };
  const Extension* extension() const { return extension_; }
  PromptType type() const { return type_; }
  size_t GetPermissionCount() const { return permissions_.size(); }
  std::u16string GetPermission(size_t i) const { return permissions_[i]; }
  const gfx::Image& icon() const { return icon_; }
  const Extension* extension_ = nullptr;
  PromptType type_ = INSTALL_PROMPT;
  std::vector<std::u16string> permissions_;
  gfx::Image icon_;
};
}
#endif
''',
    'ardia/core/ac_content_hooks.h': r'''
#ifndef ARDIA_CORE_AC_CONTENT_HOOKS_H_
#define ARDIA_CORE_AC_CONTENT_HOOKS_H_
inline bool g_ardia_auto_picture_in_picture_off = false;
namespace content {
class WebContents;
bool ArdiaMainFrameHandlesEnterPictureInPicture(WebContents*);
}
#endif
''',
    'ardia/core/ac_hooks.h': r'''
#ifndef ARDIA_CORE_AC_HOOKS_H_
#define ARDIA_CORE_AC_HOOKS_H_
#include "ardia/core/ac_content_hooks.h"
#include "extensions/browser/extension_install_prompt_client.h"
class Profile;
namespace content { class WebContents; }
namespace extensions { class InstallPromptData; }
inline bool (*g_ardia_extension_install_prompt)(
    Profile*, content::WebContents*, const extensions::InstallPromptData&,
    extensions::ExtensionInstallPromptClient::DoneCallback*) = nullptr;
#endif
''',
    'ardia/desktop/ac_desktop_engine_api.h': r'''
#ifndef ARDIA_DESKTOP_AC_DESKTOP_ENGINE_API_H_
#define ARDIA_DESKTOP_AC_DESKTOP_ENGINE_API_H_
#include <cmath>
#include <optional>
#include <sstream>
#include <string>
#include <string_view>
#include "base/values.h"
namespace ardia::desktop {
inline std::string SerializeDict(const base::DictValue& dict);
inline std::string EscapeJsonString(const std::string& s) {
  std::string out = "\"";
  for (char c : s) {
    if (c == '"' || c == '\\') { out.push_back('\\'); out.push_back(c); }
    else if (c == '\n') out += "\\n";
    else out.push_back(c);
  }
  out.push_back('"');
  return out;
}
inline std::string SerializeVal(const base::Value& v) {
  if (v.is_string()) return EscapeJsonString(v.GetString());
  if (v.is_bool()) return v.GetBool() ? "true" : "false";
  if (v.is_int()) return std::to_string(v.GetInt());
  if (v.is_double()) {
    std::ostringstream oss;
    oss << v.GetDouble();
    return oss.str();
  }
  if (v.is_dict()) return SerializeDict(v.GetDict());
  if (v.is_list()) {
    std::string out = "[";
    bool first = true;
    for (const auto& item : v.GetList().items_) {
      if (!first) out.push_back(',');
      first = false;
      out += SerializeVal(item);
    }
    return out + "]";
  }
  return "null";
}
inline std::string SerializeDict(const base::DictValue& dict) {
  std::string out = "{";
  bool first = true;
  for (const auto& [k, v] : dict.entries_) {
    if (!first) out.push_back(',');
    first = false;
    out += EscapeJsonString(k) + ":" + SerializeVal(v);
  }
  return out + "}";
}
inline std::string SerializeJson(base::ValueView value) {
  if (value.dict) return SerializeDict(*value.dict);
  return value.val ? SerializeVal(*value.val) : "{}";
}
inline base::DictValue OkDict() { base::DictValue d; d.Set("ok", true); return d; }
inline base::DictValue ErrorDict(std::string_view m) { base::DictValue d; d.Set("error", std::string(m)); return d; }
inline std::string StringArg(const base::DictValue& args, std::string_view key) {
  const std::string* v = args.FindString(key);
  return v ? *v : std::string();
}
inline std::optional<int> OptionalIntArg(const base::DictValue& args, std::string_view key) {
  return args.FindInt(key);
}
}
#endif
''',
    'ardia/desktop/ac_desktop_sleep_core.h': r'''
#ifndef ARDIA_DESKTOP_AC_DESKTOP_SLEEP_CORE_H_
#define ARDIA_DESKTOP_AC_DESKTOP_SLEEP_CORE_H_
#include <vector>
#include "base/values.h"
namespace content { class WebContents; }
namespace ardia::desktop {
inline base::ListValue SleepDesktopTabIfHidden(content::WebContents*, double, std::vector<int>, bool) { return {}; }
inline base::ListValue SleepDesktopTabIfUnused(content::WebContents*, double, std::vector<int>) { return {}; }
}
#endif
''',
    'ardia/desktop/ac_desktop_tab_observer.h': r'''
#ifndef ARDIA_DESKTOP_AC_DESKTOP_TAB_OBSERVER_H_
#define ARDIA_DESKTOP_AC_DESKTOP_TAB_OBSERVER_H_
#include <map>
#include <string>
#include "content/public/browser/web_contents.h"
namespace ardia::desktop {
class DesktopTabObserver {
 public:
  ~DesktopTabObserver() {
    auto& all = All();
    for (auto it = all.begin(); it != all.end(); ) {
      if (it->second == this) it = all.erase(it);
      else ++it;
    }
  }
  static DesktopTabObserver* FromWebContents(content::WebContents* wc) {
    auto it = All().find(wc);
    return it == All().end() ? nullptr : it->second;
  }
  static std::map<content::WebContents*, DesktopTabObserver*>& All() {
    static std::map<content::WebContents*, DesktopTabObserver*> map;
    return map;
  }
  static int TabIdOf(content::WebContents* wc) { return wc ? wc->tab_id_ : -1; }
  const std::string& key() const { return key_; }
  const std::string& profile_name() const { return profile_name_; }
  void set_profile_name(std::string name) { profile_name_ = std::move(name); }
  bool OnlyShowedOpeningBlank() const { return false; }
  void SendZoom(bool) {}
  void NoteNavigation() { ++note_navigation_calls_; }
  bool media_session_active() const { return media_active_; }
  bool media_session_playing() const { return media_active_ && media_playing_; }
  bool media_session_has_video() const { return media_active_ && media_has_video_; }
  bool media_session_controllable() const { return media_active_ && media_controllable_; }
  std::string key_;
  std::string profile_name_;
  int note_navigation_calls_ = 0;
  bool media_active_ = false;
  bool media_playing_ = false;
  bool media_has_video_ = false;
  bool media_controllable_ = false;
};
}
#endif
''',
    'ardia/desktop/ac_desktop_host_core.h': r'''
#ifndef ARDIA_DESKTOP_AC_DESKTOP_HOST_CORE_H_
#define ARDIA_DESKTOP_AC_DESKTOP_HOST_CORE_H_
#include <map>
#include <string>
#include "base/auto_reset.h"
#include "chrome/browser/ui/browser.h"
#include "content/public/browser/web_contents.h"
namespace ardia::desktop {
class DesktopHostCore {
 public:
  static Browser* BrowserOf(content::WebContents* wc) {
    auto it = Browsers().find(wc);
    return it == Browsers().end() ? nullptr : it->second;
  }
  static std::map<content::WebContents*, Browser*>& Browsers() {
    static std::map<content::WebContents*, Browser*> map;
    return map;
  }
  content::WebContents* FindTab(const std::string& key) const {
    auto it = tabs_.find(key);
    return it == tabs_.end() ? nullptr : it->second;
  }
  void SetTab(const std::string& key, content::WebContents* wc) { tabs_[key] = wc; }
  base::AutoReset<bool> ScopedCreatingTab() { return base::AutoReset<bool>(&creating_tab_, true); }
  bool creating_tab() const { return creating_tab_; }
  std::map<std::string, content::WebContents*> tabs_;
  bool creating_tab_ = false;
};
}
#endif
''',
    'ardia/desktop/ac_desktop_profile_ops.h': r'''
#ifndef ARDIA_DESKTOP_AC_DESKTOP_PROFILE_OPS_H_
#define ARDIA_DESKTOP_AC_DESKTOP_PROFILE_OPS_H_
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include "base/files/file_path.h"
#include "base/functional/callback.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_manager.h"
namespace ardia::desktop {
using ProfileDirectoryFn = base::RepeatingCallback<std::optional<std::string>(std::string_view)>;
using ProfileDisplayNameFn = base::RepeatingCallback<std::string(std::string_view)>;
struct ParsedDesktopProfile {
  std::string directory;
  bool off_the_record = false;
};
inline std::optional<ParsedDesktopProfile> ParseDesktopProfile(std::string_view name, ProfileDirectoryFn = {}) {
  ParsedDesktopProfile p;
  std::string_view orig = name;
  if (auto at = name.find('@'); at != std::string_view::npos) {
    p.off_the_record = true;
    orig = name.substr(at + 1);
  }
  if (orig.empty() || orig == "Default") p.directory = "Default";
  else p.directory = "Profile " + std::string(orig);
  return p;
}
inline base::FilePath DesktopProfilePath(ProfileManager* manager, const ParsedDesktopProfile& parsed) {
  return manager->user_data_dir().Append(base::FilePath(parsed.directory));
}
inline std::string DesktopNameOfProfile(Profile* profile, ProfileDisplayNameFn = {}, std::string_view = "@") {
  if (!profile) return "";
  std::string base = profile->GetOriginalProfile()->GetPath().BaseName().value();
  if (base == "Default") return "";
  if (base.starts_with("Profile ")) return base.substr(8);
  return base;
}
class DesktopPrivateSessions {
 public:
  static DesktopPrivateSessions* Get() {
    static DesktopPrivateSessions sessions;
    return &sessions;
  }
  bool IsReleased(std::string_view name) const { return released_.contains(std::string(name)); }
  bool IsEnding(Profile* profile) const { return ending_.contains(profile); }
  std::set<std::string> released_;
  std::set<Profile*> ending_;
};
}
#endif
''',
}

TEST_MAIN = r'''
#include <cassert>
#include <cmath>
#include <limits>
#include <memory>
#include <string>
#include <vector>

#include "ardia/core/ac_hooks.h"
#include "ardia/desktop/ac_desktop_engine_ops.h"
#include "ardia/desktop/ac_desktop_host_core.h"
#include "ardia/desktop/ac_desktop_media_policy.h"
#include "ardia/desktop/ac_desktop_tab_calls.h"
#include "ardia/desktop/ac_desktop_tab_observer.h"
#include "ardia/desktop/ac_desktop_window_ops.h"
#include "chrome/browser/ardia/ac_profile_deletion.h"
#include "base/base64.h"
#include "base/functional/bind.h"
#include "base/pickle.h"
#include "base/task/single_thread_task_runner.h"
#include "chrome/app/chrome_command_ids.h"
#include "chrome/browser/ardia/ac_container_partitions.h"
#include "chrome/browser/ardia/ac_page_commands.h"
#include "chrome/browser/devtools/devtools_window.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/content_settings/host_content_settings_map_factory.h"
#include "chrome/browser/picture_in_picture/picture_in_picture_window_manager.h"
#include "chrome/browser/resource_coordinator/tab_lifecycle_unit_external.h"
#include "chrome/browser/ui/browser_tabrestore.h"
#include "chrome/browser/ui/exclusive_access/exclusive_access_manager.h"
#include "chrome/browser/ui/tabs/tab_muted_utils.h"
#include "components/autofill/content/browser/content_autofill_client.h"
#include "components/autofill/content/browser/content_autofill_driver.h"
#include "content/public/browser/media_session.h"
#include "content/public/browser/web_contents_observer.h"
#include "extensions/browser/install_prompt_data.h"

#include "ardia/desktop/ac_desktop_pip.h"
#include "content/public/browser/video_picture_in_picture_window_controller.h"

namespace content {
WebContents* pip_handler = nullptr;
WebContents* pip_source = nullptr;
int requested_player = -1;
bool ArdiaMainFrameHandlesEnterPictureInPicture(WebContents* tab) { return tab == pip_handler; }
std::vector<ArdiaLinuxPictureInPictureCandidate> ArdiaLinuxPictureInPictureCandidates(WebContents* tab) {
  if (tab != pip_source) return {};
  const auto frame = tab->GetPrimaryMainFrame()->GetGlobalId();
  return {{{frame, 1}, false, false}, {{frame, 2}, true, false}, {{frame, 3}, true, true}};
}
bool ArdiaLinuxRequestPictureInPicture(WebContents* tab, const MediaPlayerId& id) {
  assert(tab == pip_source);
  requested_player = id.player_id;
  return true;
}
WebContents::~WebContents() {
  auto list = observers_;
  observers_.clear();
  for (auto* o : list) {
    o->WebContentsDestroyed();
    o->ClearWebContents();
  }
}
}

namespace {

using namespace ardia::desktop;

std::string MakeState(int version, int selected, const std::vector<std::string>& urls) {
  base::Pickle pickle;
  pickle.WriteInt(version);
  pickle.WriteInt(selected);
  pickle.WriteInt(static_cast<int>(urls.size()));
  for (const auto& u : urls) pickle.WriteString(u);
  return base::Base64Encode(pickle.AsBytes());
}

void TestWindowOps() {
  BrowserProcess process;
  g_browser_process = &process;
  Profile default_profile("/profiles/Default", false);
  Profile work_profile("/profiles/Profile Work", false);
  Profile private_profile("/profiles/Default", true, &default_profile);
  default_profile.otr_child_ = &private_profile;
  process.manager_.AddProfile(&default_profile);
  process.manager_.AddProfile(&work_profile);

  DesktopHostCore core;
  std::vector<std::unique_ptr<Browser>> created_browsers;
  std::vector<std::unique_ptr<DesktopTabObserver>> observers;
  int closed_browsers = 0;
  bool window_open = true;
  bool shutting_down = false;
  Browser existing_browser(&work_profile, 505);

  DesktopWindowOpHooks hooks;
  hooks.core = &core;
  hooks.is_window_open = base::BindRepeating([&](uint64_t) { return window_open; });
  hooks.existing_browser = base::BindRepeating([&](uint64_t win, Profile* p) -> Browser* {
    return (win == 10 && p == &work_profile) ? &existing_browser : nullptr;
  });
  hooks.create_browser = base::BindRepeating([&](uint64_t, Profile* p) -> Browser* {
    auto b = std::make_unique<Browser>(p, 600 + static_cast<int>(created_browsers.size()));
    Browser* raw = b.get();
    created_browsers.push_back(std::move(b));
    return raw;
  });
  hooks.close_browser = base::BindRepeating([&](Browser*) { ++closed_browsers; });
  hooks.attach_tab = base::BindRepeating([&](content::WebContents* wc, std::string key) -> DesktopTabObserver* {
    assert(core.creating_tab() == false);
    auto obs = std::make_unique<DesktopTabObserver>();
    obs->key_ = std::move(key);
    DesktopTabObserver* raw = obs.get();
    DesktopTabObserver::All()[wc] = raw;
    observers.push_back(std::move(obs));
    return raw;
  });
  hooks.is_shutting_down = base::BindRepeating([&]() { return shutting_down; });

  {
    base::DictValue args;
    args.Set("profile", "Work");
    auto res = DispatchDesktopWindowOp("chromeWindowId", args, 10, hooks);
    assert(res && res->is_dict() && res->GetDict().FindInt("id") == 505);
    auto missing = DispatchDesktopWindowOp("chromeWindowId", args, 99, hooks);
    assert(missing && missing->is_dict() && missing->GetDict().FindInt("id") == -1);
    ardia::g_deleting = true;
    auto deleting = DispatchDesktopWindowOp("chromeWindowId", args, 10, hooks);
    assert(deleting && deleting->GetDict().FindInt("id") == -1);
    ardia::g_deleting = false;
  }

  {
    ardia::g_executed_browser_commands.clear();
    ardia::g_command_result = true;
    base::DictValue args;
    args.Set("profile", "Work");
    args.Set("command", IDC_PRINT);
    auto res = DispatchDesktopWindowOp("executeChromeCommand", args, 10, hooks);
    assert(res && res->is_bool() && res->GetBool());
    assert(ardia::g_executed_browser_commands == std::vector<int>{IDC_PRINT});
    auto miss = DispatchDesktopWindowOp("executeChromeCommand", args, 99, hooks);
    assert(miss && miss->is_bool() && !miss->GetBool());
    shutting_down = true;
    auto during_shutdown = DispatchDesktopWindowOp("executeChromeCommand", args, 10, hooks);
    assert(during_shutdown && during_shutdown->is_bool() && !during_shutdown->GetBool());
    assert(ardia::g_executed_browser_commands == std::vector<int>{IDC_PRINT});
    shutting_down = false;
  }

  {
    base::DictValue bad;
    bad.Set("key", "t-bad");
    bad.Set("profile", "");
    bad.Set("state", "not-valid-base64!!!");
    auto res = DispatchDesktopWindowOp("restoreTab", bad, 10, hooks);
    assert(res && res->is_dict() && res->GetDict().Find("tab")->is_none());

    base::DictValue wrong_ver;
    wrong_ver.Set("key", "t-ver");
    wrong_ver.Set("profile", "");
    wrong_ver.Set("state", MakeState(2, 0, {"https://a.test"}));
    auto res_ver = DispatchDesktopWindowOp("restoreTab", wrong_ver, 10, hooks);
    assert(res_ver && res_ver->is_dict() && res_ver->GetDict().Find("tab")->is_none());

    base::DictValue ok;
    ok.Set("key", "t-restored");
    ok.Set("profile", "Work");
    ok.Set("foreground", true);
    ok.Set("state", MakeState(1, 99, {"https://one.test", "https://two.test"}));
    auto res_ok = DispatchDesktopWindowOp("restoreTab", ok, 10, hooks);
    assert(res_ok && res_ok->is_dict() && res_ok->GetDict().FindInt("tab").has_value());
    assert(chrome::g_add_restored_tab_calls == 1);
    assert(chrome::g_add_restored_tab_selected == 1);
    assert(chrome::g_add_restored_tab_foreground == true);
    assert(core.FindTab("t-restored") != nullptr);
    assert(DesktopTabObserver::FromWebContents(core.FindTab("t-restored"))->profile_name() == "Work");
  }

  {
    base::DictValue container_args;
    container_args.Set("key", "t-container");
    container_args.Set("profile", "Work");
    container_args.Set("foreground", true);
    container_args.Set("container", "work-box");
    container_args.Set("state", MakeState(1, 0, {"https://box.test"}));
    ardia::g_container_site_available = true;
    auto res = DispatchDesktopWindowOp("restoreTab", container_args, 10, hooks);
    assert(res && res->is_dict() && res->GetDict().FindInt("tab").has_value());
    content::WebContents* wc = core.FindTab("t-container");
    assert(wc && wc->container_ == "work-box");
    assert(wc->GetController().restored_count == 1);
    assert(wc->GetController().load_if_necessary_calls == 1);
  }

  {
    content::WebContents* source = core.FindTab("t-restored");
    ardia::g_in_requested_partition = true;
    base::DictValue dup;
    dup.Set("key", "t-dup");
    dup.Set("source", "t-restored");
    dup.Set("profile", "Work");
    dup.Set("foreground", false);
    auto res = DispatchDesktopWindowOp("duplicateTab", dup, 10, hooks);
    assert(res && res->is_dict() && res->GetDict().FindInt("tab").has_value());
    content::WebContents* copy = core.FindTab("t-dup");
    assert(copy && copy->cloned_from_ == source);

    base::DictValue wrong_profile;
    wrong_profile.Set("key", "t-dup-bad");
    wrong_profile.Set("source", "t-restored");
    wrong_profile.Set("profile", "");
    auto res_bad = DispatchDesktopWindowOp("duplicateTab", wrong_profile, 10, hooks);
    assert(res_bad && res_bad->is_dict() && res_bad->GetDict().Find("tab")->is_none());

    ardia::g_in_requested_partition = false;
    base::DictValue wrong_container;
    wrong_container.Set("key", "t-dup-part");
    wrong_container.Set("source", "t-restored");
    wrong_container.Set("profile", "Work");
    wrong_container.Set("container", "other");
    auto res_part = DispatchDesktopWindowOp("duplicateTab", wrong_container, 10, hooks);
    assert(res_part && res_part->is_dict() && res_part->GetDict().Find("tab")->is_none());
    ardia::g_in_requested_partition = true;
  }

  {
    window_open = false;
    base::DictValue args;
    args.Set("key", "t-closed-win");
    args.Set("profile", "Work");
    args.Set("state", MakeState(1, 0, {"https://a.test"}));
    auto res = DispatchDesktopWindowOp("restoreTab", args, 10, hooks);
    assert(res && res->is_dict() && res->GetDict().FindString("error") != nullptr);
    window_open = true;
  }

  assert(!DispatchDesktopWindowOp("unknownWindowOp", base::DictValue(), 10, hooks).has_value());
  (void)closed_browsers;
  DesktopTabObserver::All().clear();
  DesktopHostCore::Browsers().clear();
  g_browser_process = nullptr;
}

void TestTabOps() {
  Profile profile("/profiles/Default", false);
  Browser browser(&profile, 10);
  auto wc0 = std::make_unique<content::WebContents>(&profile, 1);
  auto wc1 = std::make_unique<content::WebContents>(&profile, 2);
  content::WebContents* tab0 = wc0.get();
  content::WebContents* tab1 = wc1.get();
  browser.GetTabStripModel()->InsertWebContentsAt(0, std::move(wc0), 1);
  browser.GetTabStripModel()->InsertWebContentsAt(1, std::move(wc1), 0);
  DesktopHostCore::Browsers()[tab0] = &browser;
  DesktopHostCore::Browsers()[tab1] = &browser;

  DesktopTabCallHooks hooks;

  for (const bool muted : {true, false, true}) {
    base::DictValue args;
    args.Set("muted", muted);
    base::Value reply_val;
    DesktopTabCallReply reply = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
    assert(DispatchDesktopTabCall(tab0, "setMuted", args, reply, hooks));
    assert(reply_val.is_dict() && reply_val.GetDict().FindBool("ok") == true);
    assert(tab0->IsAudioMuted() == muted);
    assert(GetTabAudioMutedReason(tab0) == TabMutedReason::kAudioIndicator);
  }
  assert(GetTabAudioMutedReason(tab1) == TabMutedReason::kNone);

  {
    DevToolsWindow active, background;
    DevToolsWindow::windows = {{tab0, &active}, {tab1, &background}};
    auto close = [&] {
      DesktopTabCallReply reply = base::BindOnce([](base::Value v) {
        assert(v.GetDict().FindBool("ok") == true);
      });
      assert(DispatchDesktopTabOp(tab1, "closeDevTools", base::DictValue(), reply, hooks));
    };
    close();
    DevToolsWindow::windows.erase(tab1);
    close();
    assert(active.closes == 0 && background.closes == 1);
    DevToolsWindow::windows.clear();
  }

  {
    PictureInPictureWindowManager::GetInstance()->active_ = tab1;
    PictureInPictureWindowManager::GetInstance()->exit_calls_ = 0;
    base::Value reply_val;
    DesktopTabCallReply reply = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
    assert(DispatchDesktopTabOp(tab0, "exitPictureInPicture", base::DictValue(), reply, hooks));
    assert(reply_val.is_dict() && reply_val.GetDict().FindBool("ok") == true);
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(PictureInPictureWindowManager::GetInstance()->exit_calls_ == 0);

    DesktopTabCallReply reply2 = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
    assert(DispatchDesktopTabOp(tab1, "exitPictureInPicture", base::DictValue(), reply2, hooks));
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(PictureInPictureWindowManager::GetInstance()->exit_calls_ == 1);
  }

  {
    ExclusiveAccessManager manager;
    ExclusiveAccessManager::Managers()[&browser] = &manager;
    base::Value reply_val;
    DesktopTabCallReply reply = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
    assert(DispatchDesktopTabOp(tab1, "exitExclusiveAccess", base::DictValue(), reply, hooks));
    assert(reply_val.is_dict() && reply_val.GetDict().FindBool("ok") == true);
    assert(manager.deactivated_ == std::vector<content::WebContents*>{tab1});
    ExclusiveAccessManager::Managers().clear();
  }

  {
    ardia::g_executed_tab_commands.clear();
    ardia::g_command_result = true;
    assert(browser.GetTabStripModel()->active_index() == 0);
    base::DictValue args;
    args.Set("command", IDC_INSTALL_PWA);
    base::Value reply_val;
    DesktopTabCallReply reply = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
    assert(DispatchDesktopTabOp(tab1, "executeChromeCommand", args, reply, hooks));
    assert(reply_val.is_bool() && reply_val.GetBool());
    assert(browser.GetTabStripModel()->active_index() == 1);
    assert(ardia::g_executed_tab_commands == std::vector<int>{IDC_INSTALL_PWA});

    base::Value missing_reply;
    DesktopTabCallReply r2 = base::BindOnce([&](base::Value v) { missing_reply = std::move(v); });
    assert(DispatchDesktopTabOp(tab1, "executeChromeCommand", base::DictValue(), r2, hooks));
    assert(missing_reply.is_bool() && !missing_reply.GetBool());
  }

  {
    autofill::ContentAutofillDriver driver;
    autofill::ContentAutofillClient client;
    client.manager_ = &driver.GetAutofillManager();
    autofill::ContentAutofillClient::Clients()[tab0] = &client;
    autofill::ContentAutofillDriver::Drivers()[tab0->GetFocusedFrame()] = &driver;

    TrackDesktopAutofillFocus(tab0);
    base::Value reply_val;
    base::DictValue args;
    args.Set("passwords", false);
    DesktopTabCallReply r1 = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
    assert(DispatchDesktopTabOp(tab0, "showAutofillSuggestions", args, r1, hooks));
    assert(reply_val.is_bool() && !reply_val.GetBool());

    driver.GetAutofillManager().NotifyFocus({42, {7}});
    DesktopTabCallReply r2 = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
    assert(DispatchDesktopTabOp(tab0, "showAutofillSuggestions", args, r2, hooks));
    assert(reply_val.is_bool() && reply_val.GetBool());
    assert(driver.triggered_field_.id == 42);
    assert(driver.triggered_source_ == autofill::AutofillSuggestionTriggerSource::kFormControlElementClicked);

    args.Set("passwords", true);
    DesktopTabCallReply r3 = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
    assert(DispatchDesktopTabOp(tab0, "showAutofillSuggestions", args, r3, hooks));
    assert(reply_val.is_bool() && reply_val.GetBool());
    assert(driver.triggered_source_ == autofill::AutofillSuggestionTriggerSource::kManualFallbackPasswords);

    content::RenderFrameHost child_frame;
    autofill::ContentAutofillDriver child_driver;
    child_driver.frame_token_ = {99};
    child_driver.GetAutofillManager().observers_ = driver.GetAutofillManager().observers_;
    autofill::ContentAutofillDriver::Drivers()[&child_frame] = &child_driver;
    tab0->focused_frame_ = &child_frame;
    driver.GetAutofillManager().NotifyFocus({77, {99}});
    DesktopTabCallReply r4 = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
    assert(DispatchDesktopTabOp(tab0, "showAutofillSuggestions", args, r4, hooks));
    assert(reply_val.is_bool() && reply_val.GetBool());
    assert(child_driver.triggered_field_.id == 77);

    child_driver.GetAutofillManager().NotifyStateChanged(
        autofill::AutofillManager::LifecycleState::kActive,
        autofill::AutofillManager::LifecycleState::kPendingReset);
    DesktopTabCallReply r4b = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
    assert(DispatchDesktopTabOp(tab0, "showAutofillSuggestions", args, r4b, hooks));
    assert(reply_val.is_bool() && !reply_val.GetBool());

    driver.GetAutofillManager().NotifyFocus({78, {99}});
    driver.GetAutofillManager().NotifyStateChanged(
        autofill::AutofillManager::LifecycleState::kActive,
        autofill::AutofillManager::LifecycleState::kPendingReset);
    DesktopTabCallReply r5 = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
    assert(DispatchDesktopTabOp(tab0, "showAutofillSuggestions", args, r5, hooks));
    assert(reply_val.is_bool() && !reply_val.GetBool());
    tab0->focused_frame_ = &tab0->main_frame_;

    autofill::ContentAutofillClient::Clients().clear();
    autofill::ContentAutofillDriver::Drivers().clear();
  }
  DesktopHostCore::Browsers().clear();
  DesktopTabObserver::All().clear();
}

void TestEngineOpsAndInstallPrompt() {
  BrowserProcess process;
  g_browser_process = &process;
  Profile default_profile("/profiles/Default", false);
  Profile otr_profile("/profiles/Default", true, &default_profile);
  Profile later_profile("/profiles/Profile Later", false);
  process.manager_.AddProfile(&default_profile);

  bool pip_pauses = false;
  DesktopEngineOpHooks hooks;
  hooks.set_pip_close_pauses_video = base::BindRepeating([&](bool v) { pip_pauses = v; });

  {
    base::DictValue args;
    args.Set("enabled", false);
    auto res = DispatchDesktopEngineOp("setAutoPictureInPicture", args, hooks);
    assert(res && res->is_dict() && res->GetDict().FindBool("ok") == true);
    assert(g_ardia_auto_picture_in_picture_off == true);
    assert(HostContentSettingsMapFactory::GetForProfile(&default_profile)->settings_[ContentSettingsType::AUTO_PICTURE_IN_PICTURE] == CONTENT_SETTING_BLOCK);

    process.manager_.AddProfile(&later_profile);
    assert(HostContentSettingsMapFactory::GetForProfile(&later_profile)->settings_[ContentSettingsType::AUTO_PICTURE_IN_PICTURE] == CONTENT_SETTING_BLOCK);

    args.Set("enabled", true);
    DispatchDesktopEngineOp("setAutoPictureInPicture", args, hooks);
    assert(g_ardia_auto_picture_in_picture_off == false);
    assert(HostContentSettingsMapFactory::GetForProfile(&default_profile)->settings_[ContentSettingsType::AUTO_PICTURE_IN_PICTURE] == CONTENT_SETTING_ALLOW);
    assert(HostContentSettingsMapFactory::GetForProfile(&later_profile)->settings_[ContentSettingsType::AUTO_PICTURE_IN_PICTURE] == CONTENT_SETTING_ALLOW);
  }

  {
    base::DictValue args;
    args.Set("pauses", true);
    auto res = DispatchDesktopEngineOp("setPictureInPictureClosePausesVideo", args, hooks);
    assert(res && res->is_dict() && res->GetDict().FindBool("ok") == true);
    assert(pip_pauses == true);

    pip_pauses = false;
    DesktopEngineOpHooks empty_hooks;
    assert(!DispatchDesktopEngineOp("setPictureInPictureClosePausesVideo", args, empty_hooks).has_value());
    assert(pip_pauses == false);
  }

  {
    std::vector<base::DictValue> emitted;
    InstallDesktopExtensionInstallPrompt(base::BindRepeating([&](base::DictValue ev) {
      emitted.push_back(std::move(ev));
    }));
    assert(g_ardia_extension_install_prompt != nullptr);

    extensions::Extension ext{"abcdefghijklmnopabcdefghijklmnop", "Test Ext", "1.2.3"};
    extensions::InstallPromptData ext_prompt;
    ext_prompt.extension_ = &ext;
    ext_prompt.type_ = extensions::InstallPromptData::EXTERNAL_INSTALL_PROMPT;
    std::optional<extensions::ExtensionInstallPromptClient::Result> ext_res;
    extensions::ExtensionInstallPromptClient::DoneCallback ext_done =
        base::BindOnce([&](extensions::ExtensionInstallPromptClient::DoneCallbackPayload p) { ext_res = p.result; });
    assert(g_ardia_extension_install_prompt(&default_profile, nullptr, ext_prompt, &ext_done));
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(ext_res == extensions::ExtensionInstallPromptClient::Result::ABORTED);
    assert(emitted.empty());

    content::WebContents parent_tab(&default_profile, 30);
    DesktopTabObserver parent_obs;
    parent_obs.key_ = "tab-key-30";
    DesktopTabObserver::All()[&parent_tab] = &parent_obs;

    extensions::InstallPromptData prompt;
    prompt.extension_ = &ext;
    prompt.type_ = extensions::InstallPromptData::INSTALL_PROMPT;
    prompt.permissions_ = {u"Read your data"};
    prompt.icon_.png_bytes = {1, 2, 3, 4};
    std::optional<extensions::ExtensionInstallPromptClient::Result> res1;
    extensions::ExtensionInstallPromptClient::DoneCallback done1 =
        base::BindOnce([&](extensions::ExtensionInstallPromptClient::DoneCallbackPayload p) { res1 = p.result; });
    assert(g_ardia_extension_install_prompt(&default_profile, &parent_tab, prompt, &done1));
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(emitted.size() == 1);
    assert(*emitted[0].FindString("event") == "extensionInstallPrompt");
    assert(*emitted[0].FindString("profile") == "");
    assert(*emitted[0].FindString("key") == "tab-key-30");
    const base::DictValue* pdict = emitted[0].FindDict("prompt");
    assert(pdict != nullptr);
    const std::string req1 = *pdict->FindString("requestId");
    assert(*pdict->FindString("id") == ext.id_);
    assert(*pdict->FindString("name") == ext.name_);
    assert(*pdict->FindString("type") == "install");
    assert(pdict->FindString("icon")->starts_with("data:image/png;base64,"));

    base::DictValue resolve_args;
    resolve_args.Set("requestId", req1);
    resolve_args.Set("accepted", true);
    auto r = DispatchDesktopEngineOp("resolveExtensionInstall", resolve_args, hooks);
    assert(r && r->is_dict() && r->GetDict().FindBool("ok") == true);
    assert(res1 == extensions::ExtensionInstallPromptClient::Result::ACCEPTED);

    extensions::InstallPromptData huge_icon_prompt = prompt;
    huge_icon_prompt.icon_.png_bytes.assign(60000, 0xAB);
    content::WebContents otr_tab(&otr_profile, 31);
    DesktopTabObserver otr_obs;
    otr_obs.key_ = "otr-key-31";
    DesktopTabObserver::All()[&otr_tab] = &otr_obs;
    std::optional<extensions::ExtensionInstallPromptClient::Result> res2;
    extensions::ExtensionInstallPromptClient::DoneCallback done2 =
        base::BindOnce([&](extensions::ExtensionInstallPromptClient::DoneCallbackPayload p) { res2 = p.result; });
    assert(g_ardia_extension_install_prompt(&otr_profile, &otr_tab, huge_icon_prompt, &done2));
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(emitted.size() == 2);
    assert(emitted[1].FindString("key") == nullptr);
    assert(emitted[1].FindDict("prompt")->FindString("icon")->empty());
    const std::string req2 = *emitted[1].FindDict("prompt")->FindString("requestId");

    base::DictValue reject_args;
    reject_args.Set("requestId", req2);
    reject_args.Set("accepted", false);
    DispatchDesktopEngineOp("resolveExtensionInstall", reject_args, hooks);
    assert(res2 == extensions::ExtensionInstallPromptClient::Result::USER_CANCELED);

    auto dying_tab = std::make_unique<content::WebContents>(&default_profile, 32);
    std::optional<extensions::ExtensionInstallPromptClient::Result> res3;
    extensions::ExtensionInstallPromptClient::DoneCallback done3 =
        base::BindOnce([&](extensions::ExtensionInstallPromptClient::DoneCallbackPayload p) { res3 = p.result; });
    assert(g_ardia_extension_install_prompt(&default_profile, dying_tab.get(), prompt, &done3));
    dying_tab.reset();
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(res3 == extensions::ExtensionInstallPromptClient::Result::USER_CANCELED);
    assert(emitted.size() == 2);

    extensions::InstallPromptData huge_perms_prompt = prompt;
    huge_perms_prompt.permissions_.assign(1, std::u16string(70000, u'P'));
    std::optional<extensions::ExtensionInstallPromptClient::Result> res_oversize;
    extensions::ExtensionInstallPromptClient::DoneCallback done_oversize =
        base::BindOnce([&](extensions::ExtensionInstallPromptClient::DoneCallbackPayload p) { res_oversize = p.result; });
    assert(g_ardia_extension_install_prompt(&default_profile, &parent_tab, huge_perms_prompt, &done_oversize));
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(res_oversize == extensions::ExtensionInstallPromptClient::Result::ABORTED);
    assert(emitted.size() == 2);

    auto dying_profile = std::make_unique<Profile>("/profiles/Profile Dying", false);
    std::optional<extensions::ExtensionInstallPromptClient::Result> res_prof;
    extensions::ExtensionInstallPromptClient::DoneCallback done_prof =
        base::BindOnce([&](extensions::ExtensionInstallPromptClient::DoneCallbackPayload p) { res_prof = p.result; });
    assert(g_ardia_extension_install_prompt(dying_profile.get(), nullptr, prompt, &done_prof));
    dying_profile->NotifyWillBeDestroyed();
    assert(res_prof == extensions::ExtensionInstallPromptClient::Result::ABORTED);
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(emitted.size() == 2);

    auto dying_ext_profile = std::make_unique<Profile>("/profiles/Profile DyingExt", false);
    int ext_done_calls = 0;
    std::optional<extensions::ExtensionInstallPromptClient::Result> res_dying_ext;
    extensions::ExtensionInstallPromptClient::DoneCallback done_dying_ext =
        base::BindOnce([&](extensions::ExtensionInstallPromptClient::DoneCallbackPayload p) {
          ++ext_done_calls;
          res_dying_ext = p.result;
        });
    assert(g_ardia_extension_install_prompt(dying_ext_profile.get(), nullptr, ext_prompt, &done_dying_ext));
    dying_ext_profile->NotifyWillBeDestroyed();
    assert(ext_done_calls == 1);
    assert(res_dying_ext == extensions::ExtensionInstallPromptClient::Result::ABORTED);
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(ext_done_calls == 1);

    std::optional<extensions::ExtensionInstallPromptClient::Result> res4;
    extensions::ExtensionInstallPromptClient::DoneCallback done4 =
        base::BindOnce([&](extensions::ExtensionInstallPromptClient::DoneCallbackPayload p) { res4 = p.result; });
    assert(g_ardia_extension_install_prompt(&default_profile, &parent_tab, prompt, &done4));
    UninstallDesktopExtensionInstallPrompt();
    assert(g_ardia_extension_install_prompt == nullptr);
    assert(res4 == extensions::ExtensionInstallPromptClient::Result::ABORTED);
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(emitted.size() == 2);

    emitted.clear();
    InstallDesktopExtensionInstallPrompt(base::BindRepeating([&](base::DictValue ev) {
      emitted.push_back(std::move(ev));
    }));

    auto closing_otr_tab = std::make_unique<content::WebContents>(&otr_profile, 33);
    DesktopTabObserver closing_otr_obs;
    closing_otr_obs.key_ = "otr-key-33";
    DesktopTabObserver::All()[closing_otr_tab.get()] = &closing_otr_obs;
    std::optional<extensions::ExtensionInstallPromptClient::Result> res_otr_close;
    extensions::ExtensionInstallPromptClient::DoneCallback done_otr_close =
        base::BindOnce([&](extensions::ExtensionInstallPromptClient::DoneCallbackPayload p) {
          res_otr_close = p.result;
        });
    assert(g_ardia_extension_install_prompt(&otr_profile, closing_otr_tab.get(), prompt, &done_otr_close));
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(emitted.size() == 1);
    assert(*emitted[0].FindString("event") == "extensionInstallPrompt");
    assert(emitted[0].FindString("key") == nullptr);
    const std::string otr_req = *emitted[0].FindDict("prompt")->FindString("requestId");
    closing_otr_tab.reset();
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(res_otr_close == extensions::ExtensionInstallPromptClient::Result::USER_CANCELED);
    assert(emitted.size() == 2);
    assert(*emitted[1].FindString("event") == "extensionInstallDismissed");
    assert(*emitted[1].FindString("requestId") == otr_req);

    auto emitted_dying_profile = std::make_unique<Profile>("/profiles/Profile EmittedDying", false);
    std::optional<extensions::ExtensionInstallPromptClient::Result> res_emitted_prof;
    extensions::ExtensionInstallPromptClient::DoneCallback done_emitted_prof =
        base::BindOnce([&](extensions::ExtensionInstallPromptClient::DoneCallbackPayload p) {
          res_emitted_prof = p.result;
        });
    assert(g_ardia_extension_install_prompt(emitted_dying_profile.get(), nullptr, prompt, &done_emitted_prof));
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    assert(emitted.size() == 3);
    const std::string dying_req = *emitted[2].FindDict("prompt")->FindString("requestId");
    emitted_dying_profile->NotifyWillBeDestroyed();
    assert(res_emitted_prof == extensions::ExtensionInstallPromptClient::Result::ABORTED);
    assert(emitted.size() == 4);
    assert(*emitted[3].FindString("event") == "extensionInstallDismissed");
    assert(*emitted[3].FindString("requestId") == dying_req);

    UninstallDesktopExtensionInstallPrompt();
  }

  assert(!DispatchDesktopEngineOp("unknownEngineOp", base::DictValue(), hooks).has_value());
  DesktopTabObserver::All().clear();
  HostContentSettingsMapFactory::Maps().clear();
  g_browser_process = nullptr;
}

void TestDesktopMediaPolicy() {
  using namespace ardia::desktop_media;

  assert(AllowedArtworkUrl("https://cdn.ardia.test/art.png"));
  assert(AllowedArtworkUrl("http://cdn.ardia.test/art.png"));
  assert(AllowedArtworkUrl("data:image/png;base64,AAAA"));
  assert(!AllowedArtworkUrl(""));
  assert(!AllowedArtworkUrl("javascript:alert(1)"));
  assert(!AllowedArtworkUrl("file:///etc/passwd"));
  assert(!AllowedArtworkUrl("data:text/html,<script>"));
  assert(!AllowedArtworkUrl("https://" + std::string(kMaxArtworkBytes, 'a')));
  assert(AllowedArtworkUrl("https://" + std::string(kMaxArtworkBytes - 8, 'a')));

  assert(PickBestArtworkUrl({
             {"javascript:alert(1)", 999999},
             {"https://a.test/small.png", 64 * 64},
             {"https://a.test/big.png", 512 * 512},
             {"https://a.test/mid.png", 128 * 128},
         }) == "https://a.test/big.png");
  assert(PickBestArtworkUrl({
             {"file:///tmp/a.png", 1000},
             {"https://a.test/first.png", 0},
             {"https://a.test/second.png", 0},
         }) == "https://a.test/first.png");
  assert(PickBestArtworkUrl({
             {"https://a.test/unsized.png", 0},
             {"https://a.test/sized.png", 32 * 32},
         }) == "https://a.test/sized.png");
  assert(!PickBestArtworkUrl({{"javascript:x", 100}, {"file:///x", 200}}));

  assert(TruncateUtf8CodePoints(std::string(1050, 'x')).size() == 1024);
  std::string emojis;
  for (int i = 0; i < 1030; ++i) emojis += "\xF0\x9F\x8E\xB5";
  const std::string clipped_emojis = TruncateUtf8CodePoints(emojis);
  assert(clipped_emojis.size() == 1024 * 4);
  assert(clipped_emojis.substr(clipped_emojis.size() - 4) == "\xF0\x9F\x8E\xB5");
  std::string mixed = std::string(1022, 'a') + "\xC3\xA9" + "\xE4\xB8\xAD" + "\xF0\x9F\x8E\xB5";
  const std::string clipped_mixed = TruncateUtf8CodePoints(mixed);
  assert(clipped_mixed == std::string(1022, 'a') + "\xC3\xA9" + "\xE4\xB8\xAD");
  std::string truncated_tail = "hi\xF0\x9F";
  assert(TruncateUtf8CodePoints(truncated_tail) == "hi");

  assert(MediaSessionActionName(DesktopMediaSessionAction::kPlay) == "play");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kPause) == "pause");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kPreviousTrack) == "previoustrack");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kNextTrack) == "nexttrack");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kSeekBackward) == "seekbackward");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kSeekForward) == "seekforward");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kSkipAd) == "skipad");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kStop) == "stop");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kSeekTo) == "seekto");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kEnterPictureInPicture) == "enterpictureinpicture");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kExitPictureInPicture) == "exitpictureinpicture");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kToggleMicrophone) == "togglemicrophone");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kToggleCamera) == "togglecamera");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kHangUp) == "hangup");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kPreviousSlide) == "previousslide");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kNextSlide) == "nextslide");
  assert(MediaSessionActionName(DesktopMediaSessionAction::kEnterAutoPictureInPicture) == "enterautopictureinpicture");
  assert(!MediaSessionActionName(static_cast<DesktopMediaSessionAction>(999)));

  DesktopMediaSessionSample sample;
  assert(!BuildDesktopNowPlaying(sample));
  sample.active = true;
  sample.playing = true;
  sample.controllable = true;
  sample.has_video = true;
  sample.title = "Song";
  sample.artist = "Artist";
  sample.album = "Album";
  sample.artwork = "https://cdn.ardia.test/cover.jpg";
  sample.position = 12.5;
  sample.duration = 200.0;
  sample.playback_rate = 1.5;
  sample.now_ms = 1700000000000.0;
  sample.actions = {
      DesktopMediaSessionAction::kPlay,
      DesktopMediaSessionAction::kPause,
      DesktopMediaSessionAction::kPlay,
      DesktopMediaSessionAction::kNextTrack,
      static_cast<DesktopMediaSessionAction>(999),
  };
  auto built = BuildDesktopNowPlaying(sample);
  assert(built.has_value());
  assert(built->title == "Song" && built->artist == "Artist" && built->album == "Album");
  assert(built->artwork == "https://cdn.ardia.test/cover.jpg");
  assert(built->playback_state == "playing");
  assert(built->position == 12.5 && built->duration == 200.0 && built->playback_rate == 1.5);
  assert(built->timestamp == 1700000000000.0 && built->has_video && built->controllable);
  assert((built->actions == std::vector<std::string>{"play", "pause", "nexttrack"}));

  DesktopMediaSessionSample clamped = sample;
  clamped.playing = false;
  clamped.position = 999.0;
  clamped.playback_rate = std::numeric_limits<double>::infinity();
  clamped.artwork = "javascript:bad";
  auto built_clamped = BuildDesktopNowPlaying(clamped);
  assert(built_clamped && built_clamped->playback_state == "paused");
  assert(built_clamped->position == 200.0 && built_clamped->playback_rate == 1.0);
  assert(!built_clamped->artwork.has_value());

  DesktopMediaSessionSample negative_pos = sample;
  negative_pos.position = -5.0;
  negative_pos.duration = 0.0;
  auto built_neg = BuildDesktopNowPlaying(negative_pos);
  assert(built_neg && built_neg->position == 0.0 && !built_neg->duration.has_value());

  DesktopMediaSessionSample many = sample;
  many.actions.clear();
  for (int i = 0; i < 100; ++i) {
    many.actions.push_back(static_cast<DesktopMediaSessionAction>(i % 17));
  }
  assert(BuildDesktopNowPlaying(many)->actions.size() <= kMaxActions);
  assert(BuildDesktopNowPlaying(many)->actions.size() == 17);

  assert(SameDesktopNowPlaying(std::nullopt, std::nullopt));
  assert(!SameDesktopNowPlaying(built, std::nullopt));
  assert(!SameDesktopNowPlaying(std::nullopt, built));
  DesktopNowPlaying ticked = *built;
  ticked.timestamp += 2000.0;
  ticked.position += 3.0;
  assert(SameDesktopNowPlaying(built, ticked));
  DesktopNowPlaying sought = ticked;
  sought.position = 100.0;
  assert(!SameDesktopNowPlaying(built, sought));
  DesktopNowPlaying retitled = *built;
  retitled.title = "Other";
  assert(!SameDesktopNowPlaying(built, retitled));
  DesktopNowPlaying paused_before = *built;
  paused_before.playback_state = "paused";
  DesktopNowPlaying paused_later = paused_before;
  paused_later.timestamp += 5000.0;
  assert(SameDesktopNowPlaying(paused_before, paused_later));

  assert(ResolveDesktopMediaCommand("play", 0.0, false)->operation == DesktopMediaCommandOp::kResume);
  assert(ResolveDesktopMediaCommand("pause", std::nullopt, true)->operation == DesktopMediaCommandOp::kSuspend);
  assert(ResolveDesktopMediaCommand("toggle", std::nullopt, true)->operation == DesktopMediaCommandOp::kSuspend);
  assert(ResolveDesktopMediaCommand("toggle", std::nullopt, false)->operation == DesktopMediaCommandOp::kResume);
  assert(ResolveDesktopMediaCommand("next", 0.0, true)->operation == DesktopMediaCommandOp::kNextTrack);
  assert(ResolveDesktopMediaCommand("previous", 0.0, true)->operation == DesktopMediaCommandOp::kPreviousTrack);
  assert(ResolveDesktopMediaCommand("stop", 0.0, true)->operation == DesktopMediaCommandOp::kStop);
  auto seek_by = ResolveDesktopMediaCommand("seekBy", -15.0, true);
  assert(seek_by && seek_by->operation == DesktopMediaCommandOp::kSeek && seek_by->seconds == -15.0);
  auto seek_to = ResolveDesktopMediaCommand("seekTo", 42.5, false);
  assert(seek_to && seek_to->operation == DesktopMediaCommandOp::kSeekTo && seek_to->seconds == 42.5);
  assert(ResolveDesktopMediaCommand("seekTo", 0.0, false)->seconds == 0.0);
  auto rate_cmd = ResolveDesktopMediaCommand("rate", 1.5, true);
  assert(rate_cmd && rate_cmd->operation == DesktopMediaCommandOp::kRate && rate_cmd->seconds == 1.5);
  auto vol_cmd = ResolveDesktopMediaCommand("volume", 0.5, true);
  assert(vol_cmd && vol_cmd->operation == DesktopMediaCommandOp::kVolume && vol_cmd->seconds == 0.5);
  assert(ResolveDesktopMediaCommand("volume", 0.0, true)->seconds == 0.0);
  assert(ResolveDesktopMediaCommand("volume", 1.0, true)->seconds == 1.0);
  assert(!ResolveDesktopMediaCommand("volume", -0.01, true));
  assert(!ResolveDesktopMediaCommand("volume", 1.01, true));
  assert(!ResolveDesktopMediaCommand("volume", std::nullopt, true));
  assert(!ResolveDesktopMediaCommand("volume", std::numeric_limits<double>::quiet_NaN(), true));
  assert(!ResolveDesktopMediaCommand("volume", std::numeric_limits<double>::infinity(), true));
  assert(!ResolveDesktopMediaCommand("seekTo", -1.0, true));
  assert(!ResolveDesktopMediaCommand("seekTo", std::nullopt, true));
  assert(!ResolveDesktopMediaCommand("seekBy", 0.0, true));
  assert(!ResolveDesktopMediaCommand("seekBy", 1e-9, true));
  assert(!ResolveDesktopMediaCommand("seekBy", -1e-9, true));
  assert(!ResolveDesktopMediaCommand("seekBy", std::nullopt, true));
  assert(!ResolveDesktopMediaCommand("seekBy", std::numeric_limits<double>::quiet_NaN(), true));
  assert(!ResolveDesktopMediaCommand("seekBy", std::numeric_limits<double>::infinity(), true));
  assert(!ResolveDesktopMediaCommand("seekBy", 1e12, true));
  assert(!ResolveDesktopMediaCommand("seekTo", 1e12, true));
  assert(!ResolveDesktopMediaCommand("play", std::numeric_limits<double>::quiet_NaN(), true));
  assert(!ResolveDesktopMediaCommand("rate", 0.0, true));
  assert(!ResolveDesktopMediaCommand("rate", 17.0, true));
  assert(!ResolveDesktopMediaCommand("rate", std::numeric_limits<double>::quiet_NaN(), true));
  assert(!ResolveDesktopMediaCommand("unknown", 0.0, true));
}

void TestEnterPipAndMediaCommands() {
  Profile profile("/profiles/Default", false);
  content::WebContents tab(&profile, 50);
  tab.main_frame_.url_ = GURL("https://watch.ardia.test/video");
  DesktopTabObserver obs;
  obs.key_ = "t50";
  DesktopTabObserver::All()[&tab] = &obs;
  content::MediaSession session;
  content::MediaSession::Sessions()[&tab] = &session;
  DesktopTabCallHooks hooks;

  {
    auto enter = [&](bool opened = false) {
      base::Value answer;
      DesktopTabCallReply done = base::BindOnce([&](base::Value v) { answer = std::move(v); });
      assert(DispatchDesktopTabOp(&tab, "enterPip", base::DictValue(), done, hooks));
      assert(answer.GetDict().FindBool("opened") == opened);
      return *answer.GetDict().FindString("route");
    };
    auto* manager = PictureInPictureWindowManager::GetInstance();
    auto* overlay = content::PictureInPictureWindowController::GetOrCreateVideoPictureInPictureController(&tab);
    content::WebContents child(&profile, 51);
    manager->active_ = &child;
    tab.pip_video_ = true;
    assert(enter(true) == "session");
    assert(overlay->window.activations == 0);
    manager->active_ = &tab;
    assert(enter(true) == "session");
    assert(overlay->window.activations == 1);
    tab.pip_video_ = false;
    tab.pip_document_ = true;
    manager->child_ = &child;
    assert(enter(true) == "session");
    assert(child.window_.activations == 1);
    manager->active_ = nullptr;
    manager->child_ = nullptr;
    assert(enter(true) == "session");
    tab.pip_document_ = false;
    manager->active_ = &tab;
    assert(enter(true) == "session");
    manager->active_ = nullptr;

    session.sync_state_ = media_session::mojom::MediaSessionInfo::SessionState::kActive;
    session.sync_av_states_ = {media_session::mojom::MediaAudioVideoState::kAudioOnly};
    assert(enter() == "none");
    assert(session.enter_pip_calls_ == 0);

    session.sync_av_states_ = {media_session::mojom::MediaAudioVideoState::kAudioVideo};
    assert(enter() == "session");
    assert(session.enter_pip_calls_ == 1);

    session.sync_state_ = media_session::mojom::MediaSessionInfo::SessionState::kInactive;
    assert(enter() == "none");
    assert(session.enter_pip_calls_ == 1);

    content::pip_source = &tab;
    content::MediaSession::Sessions().erase(&tab);
    assert(enter() == "element");
    assert(content::requested_player == 2);
    content::MediaSession::Sessions()[&tab] = &session;
    content::requested_player = -1;
    session.sync_state_ = media_session::mojom::MediaSessionInfo::SessionState::kActive;
    assert(enter() == "element");
    assert(content::requested_player == 2);
    assert(session.enter_pip_calls_ == 1);
    content::requested_player = -1;
    content::pip_handler = &tab;
    assert(enter() == "session");
    assert(content::requested_player == -1);
    assert(session.enter_pip_calls_ == 2);
    content::pip_handler = nullptr;
    content::pip_source = nullptr;
    session.sync_state_ = media_session::mojom::MediaSessionInfo::SessionState::kInactive;
  }

  {
    obs.media_active_ = true;
    obs.media_playing_ = true;
    session.sync_state_ = media_session::mojom::MediaSessionInfo::SessionState::kActive;
    session.sync_playback_ = media_session::mojom::MediaPlaybackState::kPlaying;
    session.calls_.clear();
    tab.main_frame_.executed_scripts_.clear();

    RunDesktopMediaCommand(&tab, "toggle", 0.0);
    RunDesktopMediaCommand(&tab, "toggle", 0.0);
    RunDesktopMediaCommand(&tab, "play", 0.0);
    RunDesktopMediaCommand(&tab, "pause", 0.0);
    RunDesktopMediaCommand(&tab, "next", 0.0);
    RunDesktopMediaCommand(&tab, "previous", 0.0);
    RunDesktopMediaCommand(&tab, "seekBy", -15.0);
    RunDesktopMediaCommand(&tab, "seekTo", 30.5);
    RunDesktopMediaCommand(&tab, "seekTo", -5.0);
    RunDesktopMediaCommand(&tab, "seekBy", 0.0);
    RunDesktopMediaCommand(&tab, "seekBy", 1e-9);
    RunDesktopMediaCommand(&tab, "seekBy", std::numeric_limits<double>::quiet_NaN());

    assert(tab.main_frame_.executed_scripts_.empty());
    assert(session.calls_.size() == 8);
    assert(session.calls_[0].first == "suspend");
    assert(session.calls_[1].first == "resume");
    assert(session.calls_[2].first == "resume");
    assert(session.calls_[3].first == "suspend");
    assert(session.calls_[4].first == "next");
    assert(session.calls_[5].first == "previous");
    assert(session.calls_[6].first == "seek" && session.calls_[6].second == -15.0);
    assert(session.calls_[7].first == "seekTo" && session.calls_[7].second == 30.5);

    RunDesktopMediaCommand(&tab, "rate", 1.5);
    assert(tab.main_frame_.executed_scripts_.size() == 1);
    assert(session.calls_.size() == 8);

    RunDesktopMediaCommand(&tab, "rate", 0.0);
    assert(tab.main_frame_.executed_scripts_.size() == 1);

    assert(!TryHandleDesktopMediaCommand(&tab, "volume", 0.4));
    assert(TryHandleDesktopMediaCommand(&tab, "volume", 1.5));
    RunDesktopMediaCommand(&tab, "volume", 0.4);
    assert(tab.main_frame_.executed_scripts_.size() == 2);
    assert(session.calls_.size() == 8);
    RunDesktopMediaCommand(&tab, "volume", -0.1);
    assert(tab.main_frame_.executed_scripts_.size() == 2);

    RunDesktopMediaCommand(&tab, "stop", 0.0);
    assert(session.calls_.size() == 9 && session.calls_[8].first == "stop");
    assert(obs.media_active_ == true);
    tab.main_frame_.executed_scripts_.clear();
    RunDesktopMediaCommand(&tab, "stop", 0.0);
    assert(session.calls_.size() == 9);
    assert(tab.main_frame_.executed_scripts_.size() == 1);

    session.sync_state_ = media_session::mojom::MediaSessionInfo::SessionState::kInactive;
    session.calls_.clear();
    tab.main_frame_.executed_scripts_.clear();
    RunDesktopMediaCommand(&tab, "play", 0.0);
    RunDesktopMediaCommand(&tab, "seekBy", 15.0);
    RunDesktopMediaCommand(&tab, "next", 0.0);
    RunDesktopMediaCommand(&tab, "previous", 0.0);
    assert(session.calls_.empty());
    assert(tab.main_frame_.executed_scripts_.size() == 2);
  }

  content::MediaSession::Sessions().clear();
  DesktopTabObserver::All().clear();
}

}

std::vector<std::string> g_search_engine_requests;
std::optional<std::string> g_search_engine_error;

namespace ardia::desktop {
std::optional<std::string> SetDesktopDefaultSearchEngine(std::string name, std::string keyword, std::string url) {
  g_search_engine_requests.push_back(name + "|" + keyword + "|" + url);
  return g_search_engine_error;
}
}

base::Value RunTabOp(content::WebContents* contents, std::string_view op, const base::DictValue& args,
                     const DesktopTabCallHooks& hooks) {
  base::Value reply_val;
  DesktopTabCallReply reply = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
  assert(DispatchDesktopTabOp(contents, op, args, reply, hooks));
  return reply_val;
}

base::Value RunTabCall(content::WebContents* contents, std::string_view method, const base::DictValue& args,
                       const DesktopTabCallHooks& hooks) {
  base::Value reply_val;
  DesktopTabCallReply reply = base::BindOnce([&](base::Value v) { reply_val = std::move(v); });
  assert(DispatchDesktopTabCall(contents, method, args, reply, hooks));
  return reply_val;
}

void TestDiscardAndUnloadShareOneOutcome() {
  Profile profile("/profiles/Default", false);
  DesktopTabCallHooks hooks;
  using Unit = resource_coordinator::TabLifecycleUnitExternal;
  for (const bool available : {false, true}) {
    for (const bool accepts : {false, true}) {
      for (const bool already : {false, true}) {
        for (const bool unload : {false, true}) {
          content::WebContents call_tab(&profile, 70);
          content::WebContents op_tab(&profile, 71);
          call_tab.discarded_ = already;
          op_tab.discarded_ = already;
          Unit::available = available;
          Unit::discard = accepts ? +[](content::WebContents* c) { c->discarded_ = true; return true; }
                                  : +[](content::WebContents*) { return false; };
          base::DictValue args;
          args.Set("unload", unload);
          const base::Value call = RunTabCall(&call_tab, "discard", args, hooks);
          const std::string outcome = *call.GetDict().FindString("outcome");
          const std::string discard = already ? "already" : (available && accepts ? "discarded" : "refused");
          assert(outcome == (unload ? "unsupported" : discard));
          assert(call_tab.discarded_ == (unload ? already : (already || (available && accepts))));
          if (unload) {
            base::Value untouched;
            DesktopTabCallReply refused = base::BindOnce([&](base::Value v) { untouched = std::move(v); });
            assert(!DispatchDesktopTabOp(&op_tab, "unloadKeepingHistory", base::DictValue(), refused, hooks));
            assert(untouched.is_none() && op_tab.discarded_ == already);
          } else {
            const base::Value op = RunTabOp(&op_tab, "discard", base::DictValue(), hooks);
            assert(op.is_bool() && op.GetBool() == (discard == "discarded"));
          }
        }
      }
    }
  }
  Unit::available = false;
  Unit::discard = nullptr;
}

void TestNativeViewReplyShape() {
  base::DictValue none;
  assert(WantsDesktopPageView(none));
  base::DictValue page;
  page.Set("which", 0);
  assert(WantsDesktopPageView(page));
  base::DictValue devtools;
  devtools.Set("which", 1);
  assert(!WantsDesktopPageView(devtools));
  base::DictValue bad;
  bad.Set("which", "page");
  assert(!WantsDesktopPageView(bad));
  assert(DesktopNativeViewReply(0).is_none());
  const base::Value handle = DesktopNativeViewReply(18446744073709551615ull);
  assert(*handle.GetDict().FindString("handle") == "18446744073709551615");
}

void TestSharedEngineOpsServeEveryDesktopHost() {
  base::DictValue args;
  args.Set("name", "Example");
  args.Set("keyword", "ex");
  args.Set("url", "https://example.org/?q=%s");
  g_search_engine_requests.clear();
  g_search_engine_error.reset();
  auto ok = DispatchDesktopEngineOp("setDefaultSearchEngine", args, DesktopEngineOpHooks());
  assert(ok && ok->GetDict().FindBool("ok") == true);
  assert(g_search_engine_requests == std::vector<std::string>{"Example|ex|https://example.org/?q=%s"});
  g_search_engine_error = "No installed search engine named Example";
  auto refused = DispatchDesktopEngineOp("setDefaultSearchEngine", args, DesktopEngineOpHooks());
  assert(refused && *refused->GetDict().FindString("error") == "No installed search engine named Example");
  g_search_engine_error.reset();

}

int main() {
  TestWindowOps();
  TestTabOps();
  TestDiscardAndUnloadShareOneOutcome();
  TestNativeViewReplyShape();
  TestSharedEngineOpsServeEveryDesktopHost();
  TestEngineOpsAndInstallPrompt();
  TestDesktopMediaPolicy();
  TestEnterPipAndMediaCommands();
  return 0;
}
'''


OBSERVER_EXTRA_STUBS = {
    'ardia/core/ac_host_visibility.h': r'''
#ifndef ARDIA_CORE_AC_HOST_VISIBILITY_H_
#define ARDIA_CORE_AC_HOST_VISIBILITY_H_
#include <optional>
namespace content { class WebContents; }
namespace ardiacore {
inline std::optional<bool> ShownByHost(content::WebContents*) { return std::nullopt; }
}
#endif
''',
    'ardia/desktop/ac_desktop_tab_calls.h': r'''
#ifndef ARDIA_DESKTOP_AC_DESKTOP_TAB_CALLS_H_
#define ARDIA_DESKTOP_AC_DESKTOP_TAB_CALLS_H_
namespace content { class WebContents; }
namespace ardia::desktop {
inline void TrackDesktopAutofillFocus(content::WebContents*) {}
}
#endif
''',
    'base/callback_list.h': r'''
#ifndef BASE_CALLBACK_LIST_H_
#define BASE_CALLBACK_LIST_H_
namespace base {
class CallbackListSubscription {
 public:
  explicit operator bool() const { return false; }
};
}
#endif
''',
    'base/process/kill.h': r'''
#ifndef BASE_PROCESS_KILL_H_
#define BASE_PROCESS_KILL_H_
namespace base {
enum TerminationStatus {
  TERMINATION_STATUS_NORMAL_TERMINATION,
  TERMINATION_STATUS_ABNORMAL_TERMINATION,
  TERMINATION_STATUS_PROCESS_WAS_KILLED,
  TERMINATION_STATUS_LAUNCH_FAILED,
  TERMINATION_STATUS_INTEGRITY_FAILURE,
  TERMINATION_STATUS_OOM,
  TERMINATION_STATUS_PROCESS_CRASHED,
  TERMINATION_STATUS_STILL_RUNNING,
};
}
#endif
''',
    'base/strings/stringprintf.h': r'''
#ifndef BASE_STRINGS_STRINGPRINTF_H_
#define BASE_STRINGS_STRINGPRINTF_H_
#include <cstdio>
#include <string>
namespace base {
template <typename... Args>
inline std::string StringPrintf(const char* fmt, Args... args) {
  char buf[128];
  std::snprintf(buf, sizeof(buf), fmt, args...);
  return std::string(buf);
}
}
#endif
''',
    'chrome/browser/ardia/ac_load_signals.h': r'''
#ifndef CHROME_BROWSER_ARDIA_AC_LOAD_SIGNALS_H_
#define CHROME_BROWSER_ARDIA_AC_LOAD_SIGNALS_H_
#include <optional>
namespace ardia {
class LoadSignals {
 public:
  struct ProgressStep {
    std::optional<double> progress;
    bool progress_before_loading = false;
    bool loading_changed = false;
  };
  bool shows_loading_ui() const { return shows_loading_ui_; }
  void NoteLoadingUi(bool shows) { shows_loading_ui_ = shows; }
  bool NoteHistory(bool, bool) { return false; }
  ProgressStep NoteProgressTick(double, bool) { return {}; }
 private:
  bool shows_loading_ui_ = false;
};
}
#endif
''',
    'chrome/browser/ardia/ac_tab_info_shared.h': r'''
#ifndef AC_TAB_INFO_SHARED_H_
#define AC_TAB_INFO_SHARED_H_
#include <string>
#include "base/values.h"
#include "url/gurl.h"
namespace content { class WebContents; }
namespace ardia {
inline base::DictValue SecurityInfoFor(content::WebContents*) { return base::DictValue(); }
inline base::DictValue MediaStateFor(content::WebContents*) { return base::DictValue(); }
inline std::string OriginOf(const GURL&) { return {}; }
}
#endif
''',
    'chrome/browser/ui/recently_audible_helper.h': r'''
#ifndef CHROME_BROWSER_UI_RECENTLY_AUDIBLE_HELPER_H_
#define CHROME_BROWSER_UI_RECENTLY_AUDIBLE_HELPER_H_
#include "base/callback_list.h"
#include "base/functional/callback.h"
namespace content { class WebContents; }
class RecentlyAudibleHelper {
 public:
  static RecentlyAudibleHelper* FromWebContents(content::WebContents*) { return nullptr; }
  base::CallbackListSubscription RegisterRecentlyAudibleChangedCallback(base::RepeatingCallback<void(bool)>) {
    return {};
  }
};
#endif
''',
    'components/blocked_content/url_list_manager.h': r'''
#ifndef COMPONENTS_BLOCKED_CONTENT_URL_LIST_MANAGER_H_
#define COMPONENTS_BLOCKED_CONTENT_URL_LIST_MANAGER_H_
#include <cstdint>
#include "url/gurl.h"
namespace blocked_content {
class UrlListManager {
 public:
  class Observer {
   public:
    virtual ~Observer() = default;
    virtual void BlockedUrlAdded(int32_t, const GURL&) {}
  };
  void AddObserver(Observer*) {}
  void RemoveObserver(Observer*) {}
};
}
#endif
''',
    'components/blocked_content/popup_blocker_tab_helper.h': r'''
#ifndef COMPONENTS_BLOCKED_CONTENT_POPUP_BLOCKER_TAB_HELPER_H_
#define COMPONENTS_BLOCKED_CONTENT_POPUP_BLOCKER_TAB_HELPER_H_
#include <map>
#include "components/blocked_content/url_list_manager.h"
namespace content { class WebContents; }
namespace blocked_content {
class PopupBlockerTabHelper {
 public:
  static PopupBlockerTabHelper* FromWebContents(content::WebContents*) { return nullptr; }
  UrlListManager* manager() { return &manager_; }
  const std::map<int32_t, int>& GetBlockedPopupRequests() const { return blocked_; }
  UrlListManager manager_;
  std::map<int32_t, int> blocked_;
};
}
#endif
''',
    'components/favicon/core/favicon_driver_observer.h': r'''
#ifndef COMPONENTS_FAVICON_CORE_FAVICON_DRIVER_OBSERVER_H_
#define COMPONENTS_FAVICON_CORE_FAVICON_DRIVER_OBSERVER_H_
#include "url/gurl.h"
namespace gfx { class Image; }
namespace favicon {
class FaviconDriver;
class FaviconDriverObserver {
 public:
  enum NotificationIconType { NON_TOUCH_16_DIP };
  virtual ~FaviconDriverObserver() = default;
  virtual void OnFaviconUpdated(FaviconDriver*, NotificationIconType, const GURL&, bool, const gfx::Image&) {}
};
class FaviconDriver {
 public:
  void AddObserver(FaviconDriverObserver*) {}
  void RemoveObserver(FaviconDriverObserver*) {}
};
}
#endif
''',
    'components/favicon/content/content_favicon_driver.h': r'''
#ifndef COMPONENTS_FAVICON_CONTENT_CONTENT_FAVICON_DRIVER_H_
#define COMPONENTS_FAVICON_CONTENT_CONTENT_FAVICON_DRIVER_H_
#include "components/favicon/core/favicon_driver_observer.h"
namespace content { class WebContents; }
namespace favicon {
class ContentFaviconDriver : public FaviconDriver {
 public:
  static ContentFaviconDriver* FromWebContents(content::WebContents*) { return nullptr; }
};
}
#endif
''',
    'components/find_in_page/find_notification_details.h': r'''
#ifndef COMPONENTS_FIND_IN_PAGE_FIND_NOTIFICATION_DETAILS_H_
#define COMPONENTS_FIND_IN_PAGE_FIND_NOTIFICATION_DETAILS_H_
namespace find_in_page {
struct FindNotificationDetails {
  int number_of_matches() const { return 0; }
  int active_match_ordinal() const { return 0; }
  bool final_update() const { return true; }
};
}
#endif
''',
    'components/find_in_page/find_result_observer.h': r'''
#ifndef COMPONENTS_FIND_IN_PAGE_FIND_RESULT_OBSERVER_H_
#define COMPONENTS_FIND_IN_PAGE_FIND_RESULT_OBSERVER_H_
namespace content { class WebContents; }
namespace find_in_page {
class FindTabHelper;
class FindResultObserver {
 public:
  virtual ~FindResultObserver() = default;
  virtual void OnFindResultAvailable(content::WebContents*) {}
  virtual void OnFindTabHelperDestroyed(FindTabHelper*) {}
};
}
#endif
''',
    'components/find_in_page/find_tab_helper.h': r'''
#ifndef COMPONENTS_FIND_IN_PAGE_FIND_TAB_HELPER_H_
#define COMPONENTS_FIND_IN_PAGE_FIND_TAB_HELPER_H_
#include "components/find_in_page/find_notification_details.h"
#include "components/find_in_page/find_result_observer.h"
namespace content { class WebContents; }
namespace find_in_page {
class FindTabHelper {
 public:
  static FindTabHelper* FromWebContents(content::WebContents*) { return nullptr; }
  void AddObserver(FindResultObserver*) {}
  void RemoveObserver(FindResultObserver*) {}
  const FindNotificationDetails& find_result() const { return details_; }
  FindNotificationDetails details_;
};
}
#endif
''',
    'components/sessions/content/session_tab_helper.h': r'''
#ifndef COMPONENTS_SESSIONS_CONTENT_SESSION_TAB_HELPER_H_
#define COMPONENTS_SESSIONS_CONTENT_SESSION_TAB_HELPER_H_
#include "components/sessions/core/session_id.h"
#include "content/public/browser/web_contents.h"
namespace sessions {
struct SessionTabHelper {
  static SessionID IdForTab(content::WebContents* wc) { return SessionID(wc ? wc->tab_id_ : -1); }
};
}
#endif
''',
    'components/zoom/zoom_controller.h': r'''
#ifndef COMPONENTS_ZOOM_ZOOM_CONTROLLER_H_
#define COMPONENTS_ZOOM_ZOOM_CONTROLLER_H_
namespace content { class WebContents; }
namespace zoom {
class ZoomObserver;
class ZoomController {
 public:
  struct ZoomChangedEventData {
    content::WebContents* web_contents = nullptr;
  };
  static ZoomController* FromWebContents(content::WebContents*) { return nullptr; }
  static double GetZoomLevelForWebContents(content::WebContents*) { return 0.0; }
  void AddObserver(ZoomObserver*) {}
  void RemoveObserver(ZoomObserver*) {}
};
}
#endif
''',
    'components/zoom/zoom_observer.h': r'''
#ifndef COMPONENTS_ZOOM_ZOOM_OBSERVER_H_
#define COMPONENTS_ZOOM_ZOOM_OBSERVER_H_
#include "components/zoom/zoom_controller.h"
namespace zoom {
class ZoomObserver {
 public:
  virtual ~ZoomObserver() = default;
  virtual void OnZoomChanged(const ZoomController::ZoomChangedEventData&) {}
  virtual void OnZoomControllerDestroyed(ZoomController*) {}
};
}
#endif
''',
    'content/public/browser/navigation_entry.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_NAVIGATION_ENTRY_H_
#define CONTENT_PUBLIC_BROWSER_NAVIGATION_ENTRY_H_
#include "url/gurl.h"
namespace content {
class NavigationEntry {
 public:
  explicit NavigationEntry(GURL u = {}) : url(std::move(u)) {}
  bool IsInitialEntry() const { return false; }
  int GetUniqueID() const { return 1; }
  const GURL& GetURL() const { return url; }
  GURL url;
};
}
#endif
''',
    'content/public/browser/navigation_controller.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_NAVIGATION_CONTROLLER_H_
#define CONTENT_PUBLIC_BROWSER_NAVIGATION_CONTROLLER_H_
#include <memory>
#include <vector>
#include "content/public/browser/navigation_entry.h"
#include "ui/base/page_transition_types.h"
#include "url/gurl.h"
namespace content {
enum class RestoreType { kRestored };
enum class ReloadType { NORMAL, BYPASSING_CACHE };
class NavigationController {
 public:
  int GetEntryCount() const { return 0; }
  NavigationEntry* GetLastCommittedEntry() const { return nullptr; }
  bool CanGoBack() const { return false; }
  bool CanGoForward() const { return false; }
};
}
#endif
''',
    'content/public/browser/navigation_handle.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_NAVIGATION_HANDLE_H_
#define CONTENT_PUBLIC_BROWSER_NAVIGATION_HANDLE_H_
#include <cstdint>
#include "net/base/net_errors.h"
#include "net/http/http_response_headers.h"
#include "url/gurl.h"
namespace content {
class NavigationEntry;
class NavigationHandle {
 public:
  bool primary = true;
  bool committed = false;
  bool same_document = false;
  bool error_page = false;
  bool IsInPrimaryMainFrame() const { return primary; }
  bool HasCommitted() const { return committed; }
  bool IsSameDocument() const { return same_document; }
  bool IsDownload() const { return false; }
  bool IsErrorPage() const { return error_page; }
  int64_t GetNavigationId() const { return 0; }
  NavigationEntry* GetNavigationEntry() const { return nullptr; }
  const GURL& GetURL() const { return url_; }
  const net::HttpResponseHeaders* GetResponseHeaders() const { return nullptr; }
  net::Error GetNetErrorCode() const { return net::OK; }
  GURL url_;
};
}
#endif
''',
    'content/public/browser/render_process_host.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_RENDER_PROCESS_HOST_H_
#define CONTENT_PUBLIC_BROWSER_RENDER_PROCESS_HOST_H_
namespace content {
class RenderProcessHost {
 public:
  int GetDeprecatedID() const { return 1; }
  bool IsInitializedAndNotDead() const { return true; }
  void Shutdown(int) {}
};
}
#endif
''',
    'content/public/browser/render_widget_host.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_RENDER_WIDGET_HOST_H_
#define CONTENT_PUBLIC_BROWSER_RENDER_WIDGET_HOST_H_
#include "content/public/browser/render_process_host.h"
#include "third_party/blink/public/common/input/web_input_event.h"
#include "third_party/blink/public/mojom/input/input_event_result.mojom-shared.h"
namespace content {
class RenderWidgetHostObserver;
class RenderWidgetHost {
 public:
  class InputEventObserver {
   public:
    virtual ~InputEventObserver() = default;
    virtual void OnInputEventAck(const RenderWidgetHost&, blink::mojom::InputEventResultSource,
                                 blink::mojom::InputEventResultState, const blink::WebInputEvent&) {}
  };
  static RenderWidgetHost* FromID(int, int) { return nullptr; }
  RenderProcessHost* GetProcess() { return &proc_; }
  int GetRoutingID() const { return 1; }
  void AddInputEventObserver(InputEventObserver*) {}
  void RemoveInputEventObserver(InputEventObserver*) {}
  void AddObserver(RenderWidgetHostObserver*) {}
  void RemoveObserver(RenderWidgetHostObserver*) {}
  RenderProcessHost proc_;
};
}
#endif
''',
    'content/public/browser/render_widget_host_observer.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_RENDER_WIDGET_HOST_OBSERVER_H_
#define CONTENT_PUBLIC_BROWSER_RENDER_WIDGET_HOST_OBSERVER_H_
namespace content {
class RenderWidgetHost;
class RenderWidgetHostObserver {
 public:
  virtual ~RenderWidgetHostObserver() = default;
  virtual void RenderWidgetHostDestroyed(RenderWidgetHost*) {}
};
}
#endif
''',
    'content/public/browser/weak_document_ptr.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_WEAK_DOCUMENT_PTR_H_
#define CONTENT_PUBLIC_BROWSER_WEAK_DOCUMENT_PTR_H_
namespace content {
class RenderFrameHost;
class WeakDocumentPtr {
 public:
  RenderFrameHost* AsRenderFrameHostIfValid() const { return nullptr; }
};
}
#endif
''',
    'content/public/browser/web_contents_observer.h': r'''
#ifndef CONTENT_PUBLIC_BROWSER_WEB_CONTENTS_OBSERVER_H_
#define CONTENT_PUBLIC_BROWSER_WEB_CONTENTS_OBSERVER_H_
#include <algorithm>
#include "base/process/kill.h"
#include "content/public/browser/visibility.h"
#include "content/public/browser/web_contents.h"
#include "ui/base/page_transition_types.h"
#include "ui/base/window_open_disposition.h"
namespace content {
class MediaSession;
class NavigationEntry;
class NavigationHandle;
struct PrunedDetails {};
struct Referrer {};
class RenderFrameHost;
class RenderWidgetHost;
class WebContentsObserver {
 public:
  explicit WebContentsObserver(WebContents* wc) : wc_(wc) { if (wc_) wc_->AddObserver(this); }
  virtual ~WebContentsObserver() { if (wc_) wc_->RemoveObserver(this); }
  virtual void OnVisibilityChanged(Visibility) {}
  virtual void DidStartNavigation(NavigationHandle*) {}
  virtual void DidFinishNavigation(NavigationHandle*) {}
  virtual void DidOpenRequestedURL(WebContents*, RenderFrameHost*, const GURL&, const Referrer&,
                                   WindowOpenDisposition, ui::PageTransition, bool, bool) {}
  virtual void DidStartLoading() {}
  virtual void DidStopLoading() {}
  virtual void LoadProgressChanged(double) {}
  virtual void TitleWasSet(NavigationEntry*) {}
  virtual void DidChangeThemeColor() {}
  virtual void DidChangeVisibleSecurityState() {}
  virtual void NavigationListPruned(const PrunedDetails&) {}
  virtual void NavigationEntriesDeleted() {}
  virtual void OnAudioStateChanged(bool) {}
  virtual void DidUpdateAudioMutingState(bool) {}
  virtual void MediaPictureInPictureChanged(bool) {}
  virtual void MediaSessionCreated(MediaSession*) {}
  virtual void OnWebContentsFocused(RenderWidgetHost*) {}
  virtual void PrimaryMainFrameRenderProcessGone(base::TerminationStatus) {}
  virtual void WasDiscarded() {}
  virtual void OnPageScaleFactorChanged(float) {}
  virtual void DidToggleFullscreenModeForTab(bool, bool) {}
  virtual void WebContentsDestroyed() {}
  virtual void BeforeUnloadFired(bool) {}
  virtual void RenderFrameCreated(RenderFrameHost*) {}
  virtual void RenderFrameHostChanged(RenderFrameHost*, RenderFrameHost*) {}
  WebContents* web_contents() const { return wc_; }
  void ClearWebContents() { wc_ = nullptr; }
 private:
  WebContents* wc_ = nullptr;
};
inline void WebContents::RemoveObserver(WebContentsObserver* o) {
  observers_.erase(std::remove(observers_.begin(), observers_.end(), o), observers_.end());
}
}
#endif
''',
    'content/public/common/result_codes.h': '#pragma once\nnamespace content { constexpr int RESULT_CODE_HUNG = 1; }\n',
    'net/base/net_errors.h': r'''
#ifndef NET_BASE_NET_ERRORS_H_
#define NET_BASE_NET_ERRORS_H_
#include <string>
namespace net {
enum Error { OK = 0 };
inline std::string ErrorToShortString(Error) { return "OK"; }
}
#endif
''',
    'net/http/http_response_headers.h': r'''
#ifndef NET_HTTP_HTTP_RESPONSE_HEADERS_H_
#define NET_HTTP_HTTP_RESPONSE_HEADERS_H_
namespace net {
class HttpResponseHeaders {
 public:
  int response_code() const { return 200; }
};
}
#endif
''',
    'third_party/blink/public/common/input/web_input_event.h': r'''
#ifndef THIRD_PARTY_BLINK_PUBLIC_COMMON_INPUT_WEB_INPUT_EVENT_H_
#define THIRD_PARTY_BLINK_PUBLIC_COMMON_INPUT_WEB_INPUT_EVENT_H_
namespace blink {
class WebInputEvent {
 public:
  enum class Type { kRawKeyDown };
  static constexpr int kKeyModifiers = 1;
  Type GetType() const { return Type::kRawKeyDown; }
  int GetModifiers() const { return 0; }
};
}
#endif
''',
    'third_party/blink/public/common/input/web_keyboard_event.h': r'''
#ifndef THIRD_PARTY_BLINK_PUBLIC_COMMON_INPUT_WEB_KEYBOARD_EVENT_H_
#define THIRD_PARTY_BLINK_PUBLIC_COMMON_INPUT_WEB_KEYBOARD_EVENT_H_
#include "third_party/blink/public/common/input/web_input_event.h"
namespace blink {
class WebKeyboardEvent : public WebInputEvent {
 public:
  int windows_key_code = 0;
};
}
#endif
''',
    'third_party/blink/public/common/page/page_zoom.h': r'''
#ifndef THIRD_PARTY_BLINK_PUBLIC_COMMON_PAGE_PAGE_ZOOM_H_
#define THIRD_PARTY_BLINK_PUBLIC_COMMON_PAGE_PAGE_ZOOM_H_
namespace blink {
inline double ZoomLevelToZoomFactor(double z) { return 1.0 + z; }
inline double ZoomFactorToZoomLevel(double f) { return f; }
}
#endif
''',
    'third_party/blink/public/mojom/input/input_event_result.mojom-shared.h': r'''
#ifndef THIRD_PARTY_BLINK_PUBLIC_MOJOM_INPUT_INPUT_EVENT_RESULT_MOJOM_SHARED_H_
#define THIRD_PARTY_BLINK_PUBLIC_MOJOM_INPUT_INPUT_EVENT_RESULT_MOJOM_SHARED_H_
namespace blink::mojom {
enum class InputEventResultSource { kUnknown };
enum class InputEventResultState { kNotConsumed, kNoConsumerExists, kConsumed };
}
#endif
''',
    'third_party/skia/include/core/SkColor.h': r'''
#ifndef THIRD_PARTY_SKIA_INCLUDE_CORE_SKCOLOR_H_
#define THIRD_PARTY_SKIA_INCLUDE_CORE_SKCOLOR_H_
#include <cstdint>
using SkColor = uint32_t;
inline int SkColorGetR(SkColor c) { return (c >> 16) & 0xFF; }
inline int SkColorGetG(SkColor c) { return (c >> 8) & 0xFF; }
inline int SkColorGetB(SkColor c) { return c & 0xFF; }
#endif
''',
    'ui/base/window_open_disposition.h': '#pragma once\nenum class WindowOpenDisposition { NEW_FOREGROUND_TAB };\n',
    'ui/events/keycodes/keyboard_codes.h': '#pragma once\nnamespace ui { constexpr int VKEY_ESCAPE = 0x1B; }\n',
}

OBSERVER_TEST_MAIN = r'''
#include <cassert>
#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "ardia/desktop/ac_desktop_tab_observer.h"
#include "base/functional/bind.h"
#include "base/time/time.h"
#include "base/task/single_thread_task_runner.h"
#include "chrome/browser/devtools/devtools_window.h"
#include "content/public/browser/media_session.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/web_contents.h"
#include "ui/gfx/image/image.h"

namespace content {
WebContents::~WebContents() {
  auto list = observers_;
  observers_.clear();
  for (auto* o : list) {
    o->WebContentsDestroyed();
    o->ClearWebContents();
  }
}
}

namespace {

using namespace ardia::desktop;
using media_session::mojom::MediaAudioVideoState;
using media_session::mojom::MediaPlaybackState;
using media_session::mojom::MediaSessionAction;
using media_session::mojom::MediaSessionImageType;
using media_session::mojom::MediaSessionInfo;

struct SentEvent {
  std::string topic;
  base::DictValue payload;
};

media_session::mojom::MediaSessionInfoPtr MakeInfo(
    MediaSessionInfo::SessionState state,
    MediaPlaybackState playback,
    bool controllable,
    std::vector<MediaAudioVideoState> av_states) {
  auto info = std::make_unique<MediaSessionInfo>();
  info->state = state;
  info->playback_state = playback;
  info->is_controllable = controllable;
  info->audio_video_states = std::move(av_states);
  return info;
}

void TestDesktopDevToolsLifetime() {
  std::vector<SentEvent> sent;
  DesktopTabObserverDelegate delegate;
  delegate.send = base::BindRepeating([&](std::string_view topic, base::DictValue payload) {
    sent.push_back({std::string(topic), std::move(payload)});
  });
  auto expect = [&](std::string key, bool open) {
    assert(sent.size() == 1 && sent.front().topic == "bridge");
    const auto& event = sent.front().payload;
    assert(*event.FindString("event") == "devToolsChanged");
    assert(*event.FindString("key") == key && event.FindBool("open") == open);
    sent.clear();
  };
  DevToolsWindow first, second;
  auto a = std::make_unique<content::WebContents>(nullptr, 1);
  auto b = std::make_unique<content::WebContents>(nullptr, 2);
  auto* observer = DesktopTabObserver::Attach(a.get(), "a", delegate);
  assert(sent.empty());
  DevToolsWindow::windows[a.get()] = &first;
  DevToolsWindow::ardia_devtools_changed(a.get());
  expect("a", true);
  DevToolsWindow::ardia_devtools_changed(a.get());
  DevToolsWindow::windows[b.get()] = &second;
  DevToolsWindow::ardia_devtools_changed(b.get());
  assert(sent.empty());
  DesktopTabObserver::Attach(b.get(), "b", delegate);
  expect("b", true);
  DevToolsWindow::windows.erase(a.get());
  DevToolsWindow::ardia_devtools_changed(a.get());
  expect("a", false);
  DevToolsWindow::windows[a.get()] = &first;
  DevToolsWindow::ardia_devtools_changed(a.get());
  expect("a", true);
  observer->ReleaseKey(true);
  assert(sent.size() == 2 && sent.back().topic == "tab");
  assert(*sent.back().payload.FindString("name") == "windowClose");
  sent.pop_back();
  expect("a", false);
  DevToolsWindow::ardia_devtools_changed(a.get());
  assert(sent.empty());
  b.reset();
  expect("b", false);
  DevToolsWindow::windows.clear();
}

void TestDesktopTabObserverMediaSession() {
  std::vector<SentEvent> sent;
  auto make_delegate = [&]() {
    DesktopTabObserverDelegate d;
    d.send = base::BindRepeating([&](std::string_view topic, base::DictValue payload) {
      sent.push_back({std::string(topic), std::move(payload)});
    });
    return d;
  };

  auto wc = std::make_unique<content::WebContents>(nullptr, 1);
  wc->main_frame_.url_ = GURL("https://watch.ardia.test/v/1");
  wc->main_frame_.origin_ = url::Origin("https://watch.ardia.test");

  DesktopTabObserver* obs = DesktopTabObserver::Attach(wc.get(), "t1", make_delegate());
  assert(obs != nullptr);
  assert(!obs->media_session_active());
  assert(!obs->media_session_playing());
  assert(!obs->media_session_has_video());
  assert(!obs->media_session_controllable());

  content::MediaSession session;
  content::MediaSession::Sessions()[wc.get()] = &session;
  obs->MediaSessionCreated(&session);
  assert(session.observers_.size() == 1);
  assert(session.observers_[0] == obs);

  obs->MediaSessionInfoChanged(MakeInfo(
      MediaSessionInfo::SessionState::kInactive,
      MediaPlaybackState::kPaused, false, {}));
  assert(sent.empty());

  base::g_test_now_ms = 1700000000000.0;
  base::g_test_ticks_s = 100.0;
  obs->MediaSessionInfoChanged(MakeInfo(
      MediaSessionInfo::SessionState::kActive,
      MediaPlaybackState::kPlaying, true, {MediaAudioVideoState::kAudioVideo}));
  assert(obs->media_session_active());
  assert(obs->media_session_playing());
  assert(obs->media_session_has_video());
  assert(obs->media_session_controllable());
  assert(sent.size() == 1);
  assert(sent[0].topic == "bridge");
  assert(*sent[0].payload.FindString("event") == "pageMessage");
  assert(*sent[0].payload.FindString("key") == "t1");
  assert(*sent[0].payload.FindString("kind") == "nowPlaying");
  assert(*sent[0].payload.FindString("frame") == "");
  assert(sent[0].payload.FindBool("main") == true);
  assert(*sent[0].payload.FindString("origin") == "https://watch.ardia.test");
  const std::string& first_json = *sent[0].payload.FindString("json");
  assert(first_json.find("\"playbackState\":\"playing\"") != std::string::npos);
  assert(first_json.find("\"hasVideo\":true") != std::string::npos);
  assert(first_json.find("\"controllable\":true") != std::string::npos);

  obs->MediaSessionInfoChanged(MakeInfo(
      MediaSessionInfo::SessionState::kActive,
      MediaPlaybackState::kPlaying, true, {MediaAudioVideoState::kAudioVideo}));
  assert(sent.size() == 1);

  media_session::MediaMetadata meta;
  meta.title = u"Live \U0001F3B5 Stream";
  meta.artist = u"Creator";
  meta.album = u"Show";
  obs->MediaSessionMetadataChanged(meta);
  assert(sent.size() == 2);
  const std::string& meta_json = *sent[1].payload.FindString("json");
  assert(meta_json.find("\"title\":\"Live \xF0\x9F\x8E\xB5 Stream\"") != std::string::npos);
  assert(meta_json.find("\"artist\":\"Creator\"") != std::string::npos);
  assert(meta_json.find("\"album\":\"Show\"") != std::string::npos);

  obs->MediaSessionActionsChanged({
      MediaSessionAction::kPlay,
      MediaSessionAction::kPause,
      MediaSessionAction::kPlay,
      MediaSessionAction::kNextTrack,
      MediaSessionAction::kRaise,
  });
  assert(sent.size() == 3);
  const std::string& actions_json = *sent[2].payload.FindString("json");
  assert(actions_json.find("\"actions\":[\"play\",\"pause\",\"nexttrack\"]") != std::string::npos);

  base::flat_map<MediaSessionImageType, std::vector<media_session::MediaImage>> images;
  images[MediaSessionImageType::kArtwork] = {
      {GURL("javascript:alert(1)"), {gfx::Size(1024, 1024)}},
      {GURL("https://img.ardia.test/small.png"), {gfx::Size(64, 64)}},
      {GURL("https://img.ardia.test/large.png"), {gfx::Size(512, 512)}},
  };
  obs->MediaSessionImagesChanged(images);
  assert(sent.size() == 4);
  assert(sent[3].payload.FindString("json")->find("\"artwork\":\"https://img.ardia.test/large.png\"") != std::string::npos);

  obs->MediaSessionPositionChanged(
      media_session::MediaPosition(1.0, base::Seconds(180.0), base::Seconds(10.0), base::TimeTicks{100.0}));
  assert(sent.size() == 5);
  assert(sent[4].payload.FindString("json")->find("\"duration\":180") != std::string::npos);

  base::g_test_now_ms += 2000.0;
  base::g_test_ticks_s += 2.0;
  obs->MediaSessionPositionChanged(
      media_session::MediaPosition(1.0, base::Seconds(180.0), base::Seconds(12.0), base::TimeTicks{102.0}));
  assert(sent.size() == 5);

  obs->MediaSessionPositionChanged(
      media_session::MediaPosition(1.0, base::Seconds(180.0), base::Seconds(90.0), base::TimeTicks{102.0}));
  assert(sent.size() == 6);
  assert(sent[5].payload.FindString("json")->find("\"position\":90") != std::string::npos);

  DesktopTabObserver::Attach(wc.get(), "t1-renamed", make_delegate());
  assert(sent.size() == 7);
  assert(*sent[6].payload.FindString("key") == "t1-renamed");

  obs->MediaSessionInfoChanged(MakeInfo(
      MediaSessionInfo::SessionState::kInactive,
      MediaPlaybackState::kPaused, false, {}));
  assert(!obs->media_session_active());
  assert(!obs->media_session_playing());
  assert(!obs->media_session_has_video());
  assert(sent.size() == 8);
  assert(*sent[7].payload.FindString("kind") == "nowPlaying");
  assert(*sent[7].payload.FindString("json") == "null");

  obs->MediaSessionInfoChanged(MakeInfo(
      MediaSessionInfo::SessionState::kInactive,
      MediaPlaybackState::kPaused, false, {}));
  assert(sent.size() == 8);

  wc->main_frame_.origin_ = url::Origin();
  obs->MediaSessionInfoChanged(MakeInfo(
      MediaSessionInfo::SessionState::kActive,
      MediaPlaybackState::kPlaying, true, {MediaAudioVideoState::kVideoOnly}));
  assert(sent.size() == 9);
  assert(*sent[8].payload.FindString("origin") == "");

  obs->PrimaryMainFrameRenderProcessGone(base::TERMINATION_STATUS_NORMAL_TERMINATION);
  assert(obs->media_session_active());
  assert(sent.size() == 9);

  obs->PrimaryMainFrameRenderProcessGone(base::TERMINATION_STATUS_PROCESS_CRASHED);
  assert(!obs->media_session_active());
  assert(sent.size() == 11);
  assert(sent[9].topic == "bridge" && *sent[9].payload.FindString("json") == "null");
  assert(sent[10].topic == "tab" && *sent[10].payload.FindString("name") == "crashed");
  const auto* crash = sent[10].payload.FindDict("data");
  assert(crash && crash->FindString("status") && *crash->FindString("status") == "crashed");
  assert(crash->FindInt("code") == -139);
  obs->PrimaryMainFrameRenderProcessGone(base::TERMINATION_STATUS_LAUNCH_FAILED);
  assert(*sent.back().payload.FindDict("data")->FindString("status") == "launchFailed");
  sent.pop_back();
  obs->PrimaryMainFrameRenderProcessGone(base::TERMINATION_STATUS_INTEGRITY_FAILURE);
  assert(*sent.back().payload.FindDict("data")->FindString("status") == "integrity");
  sent.pop_back();

  obs->MediaSessionInfoChanged(MakeInfo(
      MediaSessionInfo::SessionState::kActive,
      MediaPlaybackState::kPlaying, true, {MediaAudioVideoState::kAudioOnly}));
  assert(obs->media_session_active() && !obs->media_session_has_video());
  assert(sent.size() == 12);

  obs->WasDiscarded();
  assert(!obs->media_session_active());
  assert(sent.size() == 14);
  assert(sent[12].topic == "bridge" && *sent[12].payload.FindString("json") == "null");
  assert(sent[13].topic == "tab" && *sent[13].payload.FindString("name") == "discarded");

  auto pre = std::make_unique<content::WebContents>(nullptr, 2);
  content::MediaSession pre_session;
  content::MediaSession::Sessions()[pre.get()] = &pre_session;
  DesktopTabObserver* pre_obs = DesktopTabObserver::Attach(pre.get(), "t2", make_delegate());
  assert(pre_obs != nullptr);
  assert(pre_session.observers_.size() == 1);
  assert(pre_session.observers_[0] == pre_obs);

  wc.reset();
  pre.reset();
  content::MediaSession::Sessions().clear();
}

}

void TestFaviconUpdatesIncludeClears() {
  std::vector<SentEvent> sent;
  DesktopTabObserverDelegate delegate;
  delegate.send = base::BindRepeating([&](std::string_view topic, base::DictValue payload) {
    sent.push_back({std::string(topic), std::move(payload)});
  });
  auto wc = std::make_unique<content::WebContents>(nullptr, 4);
  auto* observer = DesktopTabObserver::Attach(wc.get(), "t-icon", std::move(delegate));
  base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
  for (const std::string url : {"https://chat.test/icon.png", "data:image/png;base64,AAAA",
                                "https://chat.test/icon.png", ""}) {
    sent.clear();
    observer->OnFaviconUpdated(nullptr, favicon::FaviconDriverObserver::NON_TOUCH_16_DIP,
                               GURL(url), true, gfx::Image());
    assert(sent.size() == 1);
    assert(*sent[0].payload.FindString("name") == "favicon");
    const auto* data = sent[0].payload.FindDict("data");
    assert(*data->FindString("url") == url);
    assert(data->FindList("urls")->size() == (url.empty() ? 0u : 1u));
  }
  wc.reset();
  base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
}

void TestSubframeLoadsSendNoNavigation() {
  std::vector<SentEvent> sent;
  DesktopTabObserverDelegate delegate;
  delegate.send = base::BindRepeating([&](std::string_view topic, base::DictValue payload) {
    sent.push_back({std::string(topic), std::move(payload)});
  });
  auto wc = std::make_unique<content::WebContents>(nullptr, 2);
  wc->main_frame_.url_ = GURL("https://bench.ardia.test/");
  content::WebContentsObserver* observer =
      DesktopTabObserver::Attach(wc.get(), "t-loads", std::move(delegate));
  assert(observer != nullptr);
  base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
  sent.clear();
  for (int frame = 0; frame < 200; ++frame) {
    observer->DidStartLoading();
    observer->DidStopLoading();
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
  for (const SentEvent& event : sent) {
    const std::string* name = event.payload.FindString("name");
    assert(!(event.topic == "tab" && name && *name == "navigation"));
  }
  wc.reset();
  base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
}

void TestSameUrlCrashRecovery() {
  std::vector<SentEvent> sent;
  DesktopTabObserverDelegate delegate;
  delegate.send = base::BindRepeating([&](std::string_view topic, base::DictValue payload) {
    sent.push_back({std::string(topic), std::move(payload)});
  });
  auto wc = std::make_unique<content::WebContents>(nullptr, 3);
  content::WebContentsObserver* observer =
      DesktopTabObserver::Attach(wc.get(), "t-reload", std::move(delegate));
  content::NavigationHandle navigation;
  navigation.url_ = GURL("https://reload.ardia.test/");
  wc->main_frame_.url_ = navigation.url_;
  auto finish = [&](int expected) {
    sent.clear();
    observer->DidFinishNavigation(&navigation);
    base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
    for (const auto& event : sent) {
      const auto* name = event.payload.FindString("name");
      if (name && *name == "navigation") {
        const auto* data = event.payload.FindDict("data");
        assert(*data->FindString("committedUrl") == navigation.url_.spec());
        assert(data->FindInt("documentCount") == expected);
        return;
      }
    }
    assert(false);
  };
  navigation.committed = true;
  finish(1);
  observer->PrimaryMainFrameRenderProcessGone(base::TERMINATION_STATUS_PROCESS_CRASHED);
  assert(*sent.back().payload.FindString("name") == "crashed");
  navigation.committed = false;
  finish(1);
  navigation.committed = true;
  navigation.primary = false;
  observer->DidFinishNavigation(&navigation);
  navigation.primary = true;
  navigation.same_document = true;
  finish(1);
  navigation.same_document = false;
  navigation.error_page = true;
  finish(1);
  navigation.error_page = false;
  finish(2);
  wc.reset();
  base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
}

void TestMainFrameStartWhileLoadingUpdatesVisibleUrl() {
  std::vector<SentEvent> sent;
  DesktopTabObserverDelegate delegate;
  delegate.send = base::BindRepeating([&](std::string_view topic, base::DictValue payload) {
    sent.push_back({std::string(topic), std::move(payload)});
  });
  auto wc = std::make_unique<content::WebContents>(nullptr, 3);
  content::WebContentsObserver* observer =
      DesktopTabObserver::Attach(wc.get(), "t-nav", std::move(delegate));
  assert(observer != nullptr);
  base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
  sent.clear();

  content::NavigationHandle first;
  first.url_ = GURL("https://first.ardia.test/");
  wc->main_frame_.url_ = first.url_;
  wc->shows_loading_ui_ = true;
  observer->DidStartNavigation(&first);
  assert(sent.size() == 1);
  assert(sent[0].topic == "tab");
  assert(*sent[0].payload.FindString("name") == "navigation");
  assert(*sent[0].payload.FindDict("data")->FindString("url") == "https://first.ardia.test/");
  assert(sent[0].payload.FindDict("data")->FindBool("isLoading") == true);

  sent.clear();
  content::NavigationHandle second;
  second.url_ = GURL("https://second.ardia.test/");
  wc->main_frame_.url_ = second.url_;
  observer->DidStartNavigation(&second);
  assert(sent.empty());
  base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
  assert(sent.size() == 1);
  assert(sent[0].topic == "tab");
  assert(*sent[0].payload.FindString("name") == "navigation");
  assert(*sent[0].payload.FindDict("data")->FindString("url") == "https://second.ardia.test/");
  assert(sent[0].payload.FindDict("data")->FindBool("isLoading") == true);

  wc.reset();
  base::SingleThreadTaskRunner::GetCurrentDefault()->RunAll();
}

void TestCloseAfterUnloadHandlersRunsClosePageAndEnforcesDeadline() {
  auto* runner = base::SingleThreadTaskRunner::GetCurrentDefault();
  runner->Clear();

  std::vector<content::WebContents*> deleted;
  DesktopTabObserverDelegate delegate;
  delegate.delete_closed_tab = base::BindRepeating([&](content::WebContents* contents) {
    deleted.push_back(contents);
  });
  auto wc = std::make_unique<content::WebContents>(nullptr, 4);
  DesktopTabObserver* observer = DesktopTabObserver::Attach(wc.get(), "t-close", delegate);
  assert(observer != nullptr);
  assert(!observer->closing_after_unload());

  observer->CloseAfterUnloadHandlers(false);
  assert(observer->closing_after_unload());
  assert(wc->before_unload_calls_.size() == 1);
  assert(wc->before_unload_calls_[0] == true);
  assert(wc->close_page_calls_ == 0);

  static_cast<content::WebContentsObserver*>(observer)->BeforeUnloadFired(false);
  runner->RunImmediate();
  assert(wc->close_page_calls_ == 1);
  assert(deleted.empty());

  assert(runner->RunNextDelayed());
  assert(wc->close_page_calls_ == 1);
  assert(deleted.empty());

  assert(runner->RunNextDelayed());
  assert(deleted.size() == 1);
  assert(deleted[0] == wc.get());

  wc.reset();
  runner->RunAll();

  deleted.clear();
  auto closing_wc = std::make_unique<content::WebContents>(nullptr, 5);
  DesktopTabObserver* closing_obs =
      DesktopTabObserver::Attach(closing_wc.get(), "t-window-close", delegate);
  assert(closing_obs != nullptr);
  closing_obs->CloseAfterUnloadHandlers(true);
  assert(closing_obs->closing_after_unload());
  assert(closing_wc->before_unload_calls_.empty());
  assert(closing_wc->close_page_calls_ == 1);

  closing_wc.reset();
  runner->RunAll();
  assert(deleted.empty());
}

int main() {
  TestDesktopDevToolsLifetime();
  TestDesktopTabObserverMediaSession();
  TestFaviconUpdatesIncludeClears();
  TestSubframeLoadsSendNoNavigation();
  TestMainFrameStartWhileLoadingUpdatesVisibleUrl();
  TestSameUrlCrashRecovery();
  TestCloseAfterUnloadHandlersRunsClosePageAndEnforcesDeadline();
  return 0;
}
'''


def _sanitizer_flags(compiler, scratch):
    probe_cc = pathlib.Path(scratch, 'san_probe.cc')
    probe_bin = pathlib.Path(scratch, 'san_probe')
    probe_cc.write_text('int main() { return 0; }\n')
    flags = ['-fsanitize=address,undefined', '-fno-omit-frame-pointer']
    built = subprocess.run(
        [compiler, '-std=c++20', *flags, str(probe_cc), '-o', str(probe_bin)],
        capture_output=True,
        text=True,
        timeout=60,
    )
    if built.returncode != 0:
        return []
    ran = subprocess.run([str(probe_bin)], capture_output=True, text=True, timeout=30)
    return flags if ran.returncode == 0 else []


@unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
class SharedDesktopOpsTests(unittest.TestCase):
    def test_window_tab_and_engine_ops_compile_and_pass_against_stubs(self):
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-shared-ops-') as scratch:
            stubs = pathlib.Path(scratch, 'stubs')
            for rel, content in STUB_HEADERS.items():
                path = stubs / rel
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
            main_cc = pathlib.Path(scratch, 'main.cc')
            main_cc.write_text(TEST_MAIN)
            binary = pathlib.Path(scratch, 'shared_ops_test')
            sanitizers = _sanitizer_flags(compiler, scratch)
            built = subprocess.run(
                [
                    compiler,
                    '-std=c++20',
                    '-O1',
                    *sanitizers,
                    '-Wall',
                    '-Wextra',
                    '-Werror',
                    '-Wno-unused-parameter',
                    '-I',
                    str(stubs),
                    '-I',
                    str(SOURCE),
                    str(DESKTOP / 'ac_desktop_window_ops.cc'),
                    str(DESKTOP / 'ac_desktop_engine_ops.cc'),
                    str(DESKTOP / 'ac_desktop_tab_calls.cc'),
                    str(main_cc),
                    '-o',
                    str(binary),
                ],
                capture_output=True,
                text=True,
                timeout=180,
            )
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)

    def test_desktop_tab_observer_media_session_with_sanitizers(self):
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-media-obs-') as scratch:
            stubs = pathlib.Path(scratch, 'stubs')
            combined = {
                k: v
                for k, v in STUB_HEADERS.items()
                if k != 'ardia/desktop/ac_desktop_tab_observer.h'
            }
            combined.update(OBSERVER_EXTRA_STUBS)
            for rel, content in combined.items():
                path = stubs / rel
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
            main_cc = pathlib.Path(scratch, 'observer_main.cc')
            main_cc.write_text(OBSERVER_TEST_MAIN)
            binary = pathlib.Path(scratch, 'desktop_media_observer_test')
            sanitizers = _sanitizer_flags(compiler, scratch)
            built = subprocess.run(
                [
                    compiler,
                    '-std=c++20',
                    '-O1',
                    *sanitizers,
                    '-Wall',
                    '-Wextra',
                    '-Werror',
                    '-Wno-unused-parameter',
                    '-I',
                    str(stubs),
                    '-I',
                    str(SOURCE),
                    str(DESKTOP / 'ac_desktop_tab_observer.cc'),
                    str(main_cc),
                    '-o',
                    str(binary),
                ],
                capture_output=True,
                text=True,
                timeout=180,
            )
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)


if __name__ == '__main__':
    unittest.main()
