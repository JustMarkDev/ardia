#ifndef ARDIA_SPELLCHECK_DICTIONARY_PRELUDE_H_
#define ARDIA_SPELLCHECK_DICTIONARY_PRELUDE_H_

#include <cstdlib>
#include <functional>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <type_traits>
#include <unordered_set>
#include <utility>
#include <variant>
#include <vector>

#define BUILDFLAG(flag) 0
#define CHECK(cond, ...) \
  do {                   \
    if (!(cond)) {       \
      std::abort();      \
    }                    \
  } while (0)

namespace absl {
template <typename T>
using flat_hash_set = std::unordered_set<T>;
}

template <typename T>
class raw_ptr {
 public:
  raw_ptr() = default;
  raw_ptr(T* ptr) : ptr_(ptr) {}
  T* get() const { return ptr_; }
  operator T*() const { return ptr_; }
  T* operator->() const { return ptr_; }
  raw_ptr& operator=(T* ptr) {
    ptr_ = ptr;
    return *this;
  }

 private:
  T* ptr_ = nullptr;
};

namespace base {

enum class NotFatalUntil { M163 };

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

class Value {
 public:
  Value() = default;
  explicit Value(bool v) : data_(v) {}
  explicit Value(int v) : data_(v) {}
  explicit Value(std::string v) : data_(std::move(v)) {}

  std::optional<bool> GetIfBool() const {
    if (const bool* v = std::get_if<bool>(&data_)) {
      return *v;
    }
    return std::nullopt;
  }

  bool GetBool() const {
    if (const bool* v = std::get_if<bool>(&data_)) {
      return *v;
    }
    std::abort();
  }

  const std::string& GetString() const {
    if (const std::string* v = std::get_if<std::string>(&data_)) {
      return *v;
    }
    std::abort();
  }

 private:
  std::variant<std::monostate, bool, int, std::string> data_;
};

using ListValue = std::vector<Value>;

template <typename T>
class WeakPtr {
 public:
  WeakPtr() = default;
  WeakPtr(T* ptr, std::shared_ptr<bool> alive)
      : ptr_(ptr), alive_(std::move(alive)) {}

  T* get() const { return alive_ && *alive_ ? ptr_ : nullptr; }
  explicit operator bool() const { return get() != nullptr; }
  T* operator->() const {
    T* ptr = get();
    CHECK(ptr != nullptr);
    return ptr;
  }

 private:
  T* ptr_ = nullptr;
  std::shared_ptr<bool> alive_;
};

template <typename T>
T* Unretained(T* ptr) {
  return ptr;
}

template <typename F, typename T>
std::function<void()> BindRepeating(F fn, T* obj) {
  return [fn, obj]() { std::invoke(fn, obj); };
}

}

class GURL {
 public:
  GURL() = default;
  explicit GURL(std::string spec) : spec_(std::move(spec)) {}
  explicit GURL(std::string_view spec) : spec_(spec) {}
  explicit GURL(const char* spec) : spec_(spec) {}

  const std::string& spec() const { return spec_; }

  GURL Resolve(std::string_view relative) const {
    if (relative.empty()) {
      return *this;
    }
    if (relative.front() == '/') {
      const std::size_t scheme = spec_.find("://");
      if (scheme == std::string::npos) {
        return GURL(std::string(relative));
      }
      const std::size_t path = spec_.find('/', scheme + 3);
      const std::string origin =
          path == std::string::npos ? spec_ : spec_.substr(0, path);
      return GURL(origin + std::string(relative));
    }
    const std::size_t slash = spec_.rfind('/');
    const std::size_t scheme = spec_.find("://");
    if (slash == std::string::npos ||
        (scheme != std::string::npos && slash < scheme + 3)) {
      return GURL(spec_ + "/" + std::string(relative));
    }
    return GURL(spec_.substr(0, slash + 1) + std::string(relative));
  }

  bool operator==(const GURL& other) const = default;

 private:
  std::string spec_;
};

class PrefService {
 public:
  class Preference {
   public:
    explicit Preference(base::Value value) : value_(std::move(value)) {}
    const base::Value* GetValue() const { return &value_; }

   private:
    base::Value value_;
  };

  void SetBoolean(std::string path, bool value) {
    const auto existing = prefs_.find(path);
    const bool changed = existing == prefs_.end() ||
                         existing->second.GetValue()->GetIfBool() != value;
    prefs_.insert_or_assign(path, Preference(base::Value(value)));
    if (changed) {
      Notify(path);
    }
  }

  void SetInt(std::string path, int value) {
    prefs_.insert_or_assign(std::move(path), Preference(base::Value(value)));
  }

  void SetString(std::string path, std::string value) {
    prefs_.insert_or_assign(std::move(path),
                            Preference(base::Value(std::move(value))));
  }

  void SetList(std::string path, std::vector<std::string> items) {
    base::ListValue list;
    list.reserve(items.size());
    for (std::string& item : items) {
      list.emplace_back(std::move(item));
    }
    lists_.insert_or_assign(path, std::move(list));
    Notify(path);
  }

  const Preference* FindPreference(std::string_view path) const {
    const auto it = prefs_.find(std::string(path));
    return it == prefs_.end() ? nullptr : &it->second;
  }

  bool GetBoolean(std::string_view path) const {
    const Preference* pref = FindPreference(path);
    return pref ? pref->GetValue()->GetBool() : false;
  }

  std::string GetString(std::string_view path) const {
    const Preference* pref = FindPreference(path);
    return pref ? pref->GetValue()->GetString() : std::string();
  }

  const base::ListValue& GetList(std::string_view path) const {
    static const base::ListValue empty;
    const auto it = lists_.find(std::string(path));
    return it == lists_.end() ? empty : it->second;
  }

  void AddObserver(const std::string& path,
                   const void* owner,
                   std::function<void()> callback) {
    observers_[path].push_back({owner, std::move(callback)});
  }

  void RemoveObserver(const std::string& path, const void* owner) {
    const auto it = observers_.find(path);
    if (it == observers_.end()) {
      return;
    }
    std::erase_if(it->second,
                  [owner](const ObserverEntry& entry) {
                    return entry.owner == owner;
                  });
  }

  std::size_t ObserverCount(std::string_view path, const void* owner) const {
    const auto it = observers_.find(std::string(path));
    if (it == observers_.end()) {
      return 0;
    }
    std::size_t count = 0;
    for (const ObserverEntry& entry : it->second) {
      if (entry.owner == owner) {
        ++count;
      }
    }
    return count;
  }

  void RemoveObserversFor(const void* owner) {
    for (auto& [path, entries] : observers_) {
      std::erase_if(entries,
                    [owner](const ObserverEntry& entry) {
                      return entry.owner == owner;
                    });
    }
  }

 private:
  struct ObserverEntry {
    const void* owner;
    std::function<void()> callback;
  };

  void Notify(const std::string& path) {
    const auto it = observers_.find(path);
    if (it == observers_.end()) {
      return;
    }
    std::vector<std::function<void()>> callbacks;
    callbacks.reserve(it->second.size());
    for (const ObserverEntry& entry : it->second) {
      callbacks.push_back(entry.callback);
    }
    for (const auto& callback : callbacks) {
      callback();
    }
  }

  std::map<std::string, Preference> prefs_;
  std::map<std::string, base::ListValue> lists_;
  std::map<std::string, std::vector<ObserverEntry>> observers_;
};

class PrefChangeRegistrar {
 public:
  void Init(PrefService* prefs) { prefs_ = prefs; }

  void Add(std::string_view path, std::function<void()> callback) {
    CHECK(prefs_ != nullptr);
    CHECK(!IsObserved(path));
    prefs_->AddObserver(std::string(path), this, std::move(callback));
  }

  void Remove(std::string_view path) {
    CHECK(prefs_ != nullptr);
    CHECK(IsObserved(path));
    prefs_->RemoveObserver(std::string(path), this);
  }

  bool IsObserved(std::string_view path) const {
    return prefs_ && prefs_->ObserverCount(path, this) > 0;
  }

  void RemoveAll() {
    if (prefs_) {
      prefs_->RemoveObserversFor(this);
    }
  }

  PrefService* prefs() const { return prefs_; }

 private:
  PrefService* prefs_ = nullptr;
};

namespace content {

struct BrowserContext {
  PrefService* prefs = nullptr;
  void* spellcheck_service = nullptr;
  void* event_router = nullptr;
  bool online = true;
  bool defer_disk_check = false;
  bool defer_downloads = false;
  std::set<std::string> disk_files;
  std::vector<std::string> downloads;
  std::vector<std::function<void()>> pending_disk_checks;
  std::vector<std::function<void()>> pending_downloads;

  void RunPendingDiskChecks() {
    auto callbacks = std::move(pending_disk_checks);
    pending_disk_checks.clear();
    for (auto& callback : callbacks) {
      callback();
    }
  }

  void RunPendingDownloads() {
    auto callbacks = std::move(pending_downloads);
    pending_downloads.clear();
    for (auto& callback : callbacks) {
      callback();
    }
  }
};

}

namespace user_prefs {

struct UserPrefs {
  static PrefService* Get(content::BrowserContext* context) {
    return context ? context->prefs : nullptr;
  }
};

}

namespace spellcheck::prefs {
inline constexpr char kSpellCheckEnable[] = "browser.enable_spellchecking";
inline constexpr char kSpellCheckDictionaries[] = "spellcheck.dictionaries";
inline constexpr char kSpellCheckForcedDictionaries[] =
    "spellcheck.forced_dictionaries";
inline constexpr char kSpellCheckBlocklistedDictionaries[] =
    "spellcheck.blocklisted_dictionaries";
}

namespace prefs {
inline constexpr char kHeliumServicesEnabled[] = "helium.services.enabled";
inline constexpr char kHeliumServicesConsented[] = "helium.services.consented";
inline constexpr char kHeliumSpellcheckEnabled[] =
    "helium.services.spellcheck_files";
inline constexpr char kHeliumServicesOrigin[] = "helium.services.origin";
}

inline constexpr char kHeliumDefaultOrigin[] =
    "https://services-disabled.qjz9zk";
inline constexpr char kHeliumDummyOrigin[] =
    "https://services-disabled.qjz9zk";

inline GURL GetServicesBaseURL(const PrefService& prefs) {
  const std::string origin = prefs.GetString(prefs::kHeliumServicesOrigin);
  return origin.empty() ? GURL(kHeliumDefaultOrigin) : GURL(origin);
}

#endif
