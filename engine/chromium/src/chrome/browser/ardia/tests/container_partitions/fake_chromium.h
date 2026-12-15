#pragma once

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <functional>
#include <limits>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <span>
#include <string>
#include <string_view>
#include <utility>
#include <variant>
#include <vector>

#define FROM_HERE 0

namespace fake {

inline std::set<std::string>& ContainerFoldersOnDisk() {
  static std::set<std::string> folders;
  return folders;
}

inline bool& NetworkServiceDropsReplies() {
  static bool drops = false;
  return drops;
}

}

class GURL {
 public:
  GURL() = default;
  explicit GURL(std::string_view spec) : spec_(spec) {
    const size_t colon = spec_.find(':');
    if (colon == std::string::npos || colon == 0) {
      return;
    }
    scheme_ = spec_.substr(0, colon);
    valid_ = true;
  }
  bool is_valid() const { return valid_; }
  bool is_empty() const { return spec_.empty(); }
  const std::string& spec() const { return spec_; }
  const std::string& scheme() const { return scheme_; }
  bool SchemeIs(std::string_view scheme) const { return scheme_ == scheme; }
  bool IsAboutBlank() const {
    if (scheme_ != "about") {
      return false;
    }
    const std::string_view rest = std::string_view(spec_).substr(6);
    return rest.substr(0, rest.find_first_of("?#")) == "blank";
  }
  bool has_ref() const { return spec_.find('#') != std::string::npos; }
  bool has_query() const {
    return spec_.substr(0, spec_.find('#')).find('?') != std::string::npos;
  }
  bool operator==(const GURL& other) const { return spec_ == other.spec_; }

 private:
  std::string spec_;
  std::string scheme_;
  bool valid_ = false;
};

template <typename T>
class scoped_refptr {
 public:
  scoped_refptr() = default;
  scoped_refptr(std::nullptr_t) {}
  explicit scoped_refptr(std::shared_ptr<T> held) : held_(std::move(held)) {}
  T* get() const { return held_.get(); }
  T* operator->() const { return held_.get(); }
  explicit operator bool() const { return static_cast<bool>(held_); }

 private:
  std::shared_ptr<T> held_;
};

namespace base {

template <typename Signature>
class OnceCallback;
template <typename Signature>
class RepeatingCallback;

template <typename R, typename... Args>
class OnceCallback<R(Args...)> {
 public:
  OnceCallback() = default;
  template <typename F>
  OnceCallback(F f) : run_(std::move(f)) {}
  R Run(Args... args) && {
    auto run = std::move(run_);
    return run(std::forward<Args>(args)...);
  }
  R operator()(Args... args) { return run_(std::forward<Args>(args)...); }
  explicit operator bool() const { return static_cast<bool>(run_); }

 private:
  std::function<R(Args...)> run_;
};

template <typename R, typename... Args>
class RepeatingCallback<R(Args...)> {
 public:
  RepeatingCallback() = default;
  template <typename F>
  RepeatingCallback(F f) : run_(std::move(f)) {}
  R Run(Args... args) const { return run_(std::forward<Args>(args)...); }
  R operator()(Args... args) const { return run_(std::forward<Args>(args)...); }
  explicit operator bool() const { return static_cast<bool>(run_); }

 private:
  std::function<R(Args...)> run_;
};

using OnceClosure = OnceCallback<void()>;
using RepeatingClosure = RepeatingCallback<void()>;

template <typename F, typename... A>
auto BindOnce(F&& f, A&&... a) {
  return std::bind_front(std::forward<F>(f), std::forward<A>(a)...);
}

template <typename F, typename... A>
auto BindRepeating(F&& f, A&&... a) {
  return std::bind_front(std::forward<F>(f), std::forward<A>(a)...);
}

struct DoNothingCall {
  template <typename... A>
  void operator()(A&&...) const {}
};

inline DoNothingCall DoNothing() {
  return {};
}

inline RepeatingClosure BarrierClosure(size_t count, OnceClosure done) {
  if (count == 0) {
    std::move(done).Run();
    return RepeatingClosure(DoNothingCall());
  }
  auto left = std::make_shared<size_t>(count);
  auto finish = std::make_shared<OnceClosure>(std::move(done));
  return RepeatingClosure([left, finish] {
    if (*left > 0 && --*left == 0) {
      std::move(*finish).Run();
    }
  });
}

template <typename T>
RepeatingCallback<void(T)> BarrierCallback(
    size_t count,
    OnceCallback<void(std::vector<T>)> done) {
  if (count == 0) {
    std::move(done).Run({});
    return RepeatingCallback<void(T)>(DoNothingCall());
  }
  auto left = std::make_shared<size_t>(count);
  auto collected = std::make_shared<std::vector<T>>();
  auto finish =
      std::make_shared<OnceCallback<void(std::vector<T>)>>(std::move(done));
  return RepeatingCallback<void(T)>([left, collected, finish](T outcome) {
    if (*left == 0) {
      return;
    }
    collected->push_back(outcome);
    if (--*left == 0) {
      std::move(*finish).Run(std::move(*collected));
    }
  });
}

template <typename T, size_t N = std::dynamic_extent>
struct span : std::span<T, N> {
  using std::span<T, N>::span;
};
template <typename T, size_t N>
span(const std::array<T, N>&) -> span<const T, N>;
template <typename T, size_t N>
span(std::array<T, N>&) -> span<T, N>;

inline std::string HexEncode(std::span<const uint8_t> bytes) {
  static constexpr char kDigits[] = "0123456789ABCDEF";
  std::string text;
  for (uint8_t byte : bytes) {
    text.push_back(kDigits[byte >> 4]);
    text.push_back(kDigits[byte & 15]);
  }
  return text;
}

inline bool IsHexDigit(char c) {
  return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') ||
         (c >= 'A' && c <= 'F');
}

class Time {
 public:
  static Time Max() { return Time(std::numeric_limits<int64_t>::max()); }
  static Time FromMillisecondsSinceUnixEpoch(double ms) {
    return Time(static_cast<int64_t>(ms));
  }
  Time() = default;
  bool operator>(const Time& other) const { return ms_ > other.ms_; }

 private:
  explicit Time(int64_t ms) : ms_(ms) {}
  int64_t ms_ = 0;
};

class Value {
 public:
  Value() = default;
  explicit Value(std::string text) : held_(std::move(text)) {}
  explicit Value(double number) : held_(number) {}
  bool is_string() const { return std::holds_alternative<std::string>(held_); }
  const std::string& GetString() const { return std::get<std::string>(held_); }

 private:
  std::variant<std::monostate, std::string, double> held_;
};

class ListValue : public std::vector<Value> {
 public:
  ListValue& Append(std::string text) {
    emplace_back(std::move(text));
    return *this;
  }
};

class FilePath {
 public:
  FilePath() = default;
  explicit FilePath(std::string path) : path_(std::move(path)) {}
  FilePath AppendASCII(std::string_view part) const {
    return FilePath(path_ + "/" + std::string(part));
  }
  FilePath BaseName() const {
    return FilePath(path_.substr(path_.find_last_of('/') + 1));
  }
  std::string MaybeAsASCII() const { return path_; }
  bool empty() const { return path_.empty(); }
  bool operator<(const FilePath& other) const { return path_ < other.path_; }

 private:
  std::string path_;
};

class FileEnumerator {
 public:
  static constexpr int DIRECTORIES = 1;
  FileEnumerator(const FilePath& root, bool, int) {
    for (const std::string& folder : fake::ContainerFoldersOnDisk()) {
      listed_.push_back(root.AppendASCII(folder));
    }
  }
  FilePath Next() {
    return next_ < listed_.size() ? listed_[next_++] : FilePath();
  }

 private:
  std::vector<FilePath> listed_;
  size_t next_ = 0;
};

template <typename T>
class NoDestructor {
 public:
  T& operator*() { return held_; }
  T* operator->() { return &held_; }

 private:
  T held_;
};

template <typename T>
class WeakPtr {
 public:
  WeakPtr() = default;
  explicit WeakPtr(T* held) : held_(held) {}
  T* get() const { return held_; }
  T* operator->() const { return held_; }
  explicit operator bool() const { return held_ != nullptr; }

 private:
  T* held_ = nullptr;
};

enum class TaskPriority { USER_VISIBLE };
struct MayBlock {};
struct TaskTraits {
  TaskTraits(MayBlock, TaskPriority) {}
};

struct ThreadPool {
  template <typename Task, typename Reply>
  static void PostTaskAndReplyWithResult(int,
                                         TaskTraits,
                                         Task task,
                                         Reply reply) {
    reply(task());
  }
};

}

namespace crypto::hash {

inline std::array<uint8_t, 32> Sha256(std::string_view text) {
  std::array<uint8_t, 32> digest{};
  uint64_t state = 1469598103934665603ull;
  for (size_t round = 0; round < digest.size(); ++round) {
    for (char c : text) {
      state = (state ^ static_cast<uint8_t>(c)) * 1099511628211ull;
    }
    state = (state ^ round) * 1099511628211ull;
    digest[round] = static_cast<uint8_t>(state >> 24);
  }
  return digest;
}

}

namespace ui {
enum PageTransition { PAGE_TRANSITION_TYPED = 1 };
}

namespace network::mojom {

struct CookieDeletionFilter {
  static std::unique_ptr<CookieDeletionFilter> New() {
    return std::make_unique<CookieDeletionFilter>();
  }
};
using CookieDeletionFilterPtr = std::unique_ptr<CookieDeletionFilter>;
struct ClearDataFilter {};
using ClearDataFilterPtr = std::unique_ptr<ClearDataFilter>;

class NetworkContext {
 public:
  void ClearHttpCache(base::Time,
                      base::Time,
                      ClearDataFilterPtr,
                      base::OnceClosure done) {
    if (fake::NetworkServiceDropsReplies()) {
      return;
    }
    std::move(done).Run();
  }
};

}

namespace mojo {

inline base::OnceClosure WrapCallbackWithDropHandler(
    base::OnceClosure callback,
    base::OnceClosure drop_handler) {
  struct DropGuard {
    DropGuard(base::OnceClosure wrapped, base::OnceClosure dropped)
        : held(std::move(wrapped)), on_drop(std::move(dropped)) {}
    ~DropGuard() {
      if (!ran) {
        std::move(on_drop).Run();
      }
    }
    void Run() {
      ran = true;
      std::move(held).Run();
    }
    base::OnceClosure held;
    base::OnceClosure on_drop;
    bool ran = false;
  };
  auto guard =
      std::make_shared<DropGuard>(std::move(callback), std::move(drop_handler));
  return base::OnceClosure([guard] { guard->Run(); });
}

}

namespace content {

class StoragePartitionConfig;

class BrowserContext {
 public:
  virtual ~BrowserContext() = default;
  virtual void LoadStoragePartition(const StoragePartitionConfig& config) = 0;
};

class StoragePartitionConfig {
 public:
  static StoragePartitionConfig Create(BrowserContext* context,
                                       const std::string& domain,
                                       const std::string& name,
                                       bool in_memory) {
    return StoragePartitionConfig(context, domain, name, in_memory);
  }
  static StoragePartitionConfig CreateDefault(BrowserContext* context) {
    return StoragePartitionConfig(context, std::string(), std::string(), false);
  }
  const std::string& partition_domain() const { return domain_; }
  bool is_default() const { return domain_.empty(); }
  bool operator==(const StoragePartitionConfig& other) const {
    return context_ == other.context_ && domain_ == other.domain_ &&
           name_ == other.name_ && in_memory_ == other.in_memory_;
  }

 private:
  StoragePartitionConfig(BrowserContext* context,
                         std::string domain,
                         std::string name,
                         bool in_memory)
      : context_(context),
        domain_(std::move(domain)),
        name_(std::move(name)),
        in_memory_(in_memory) {}
  BrowserContext* context_ = nullptr;
  std::string domain_;
  std::string name_;
  bool in_memory_ = false;
};

class SiteInstance : public std::enable_shared_from_this<SiteInstance> {
 public:
  static bool ShouldAssignSiteForURL(const GURL& url) {
    return !url.SchemeIs("about") || !url.IsAboutBlank();
  }
  static scoped_refptr<SiteInstance> CreateForFixedStoragePartition(
      BrowserContext* context,
      const GURL& url,
      const StoragePartitionConfig& config) {
    auto made = std::make_shared<SiteInstance>();
    made->context_ = context;
    made->created_for_ = url;
    made->partition_ = std::make_unique<StoragePartitionConfig>(
        ShouldAssignSiteForURL(url)
            ? config
            : StoragePartitionConfig::CreateDefault(context));
    return scoped_refptr<SiteInstance>(std::move(made));
  }
  BrowserContext* GetBrowserContext() const { return context_; }
  const StoragePartitionConfig& GetStoragePartitionConfig() const {
    return *partition_;
  }
  const GURL& created_for() const { return created_for_; }

 private:
  BrowserContext* context_ = nullptr;
  GURL created_for_;
  std::unique_ptr<StoragePartitionConfig> partition_;
};

class BrowsingDataFilterBuilder {
 public:
  enum class Mode { kDelete };
  static std::unique_ptr<BrowsingDataFilterBuilder> Create(Mode) {
    return std::make_unique<BrowsingDataFilterBuilder>();
  }
  void AddRegisterableDomain(const std::string&) {}
  network::mojom::CookieDeletionFilterPtr BuildCookieDeletionFilter() {
    return network::mojom::CookieDeletionFilter::New();
  }
  network::mojom::ClearDataFilterPtr BuildNetworkServiceFilter() {
    return std::make_unique<network::mojom::ClearDataFilter>();
  }
  base::RepeatingCallback<bool(const GURL&)> BuildUrlFilter() {
    return base::RepeatingCallback<bool(const GURL&)>(
        [](const GURL&) { return true; });
  }
};

struct StorageKeyPolicyMatcher {};

class StoragePartition {
 public:
  enum : uint32_t {
    REMOVE_DATA_MASK_COOKIES = 1u << 0,
    REMOVE_DATA_MASK_LOCAL_STORAGE = 1u << 1,
    REMOVE_DATA_MASK_INDEXEDDB = 1u << 2,
    REMOVE_DATA_MASK_FILE_SYSTEMS = 1u << 3,
    REMOVE_DATA_MASK_SERVICE_WORKERS = 1u << 4,
    REMOVE_DATA_MASK_CACHE_STORAGE = 1u << 5,
    REMOVE_DATA_MASK_BACKGROUND_FETCH = 1u << 6,
    REMOVE_DATA_MASK_MEDIA_LICENSES = 1u << 7,
    REMOVE_DATA_MASK_INTEREST_GROUPS = 1u << 8,
    REMOVE_DATA_MASK_DEVICE_BOUND_SESSIONS = 1u << 9,
  };
  explicit StoragePartition(StoragePartitionConfig config)
      : config_(std::move(config)) {}
  const StoragePartitionConfig& GetConfig() const { return config_; }
  void ClearData(uint32_t,
                 BrowsingDataFilterBuilder*,
                 StorageKeyPolicyMatcher,
                 network::mojom::CookieDeletionFilterPtr,
                 bool,
                 base::Time,
                 base::Time,
                 base::OnceClosure done) {
    std::move(done).Run();
  }
  network::mojom::NetworkContext* GetNetworkContext() { return &network_; }
  void ClearCodeCaches(base::Time,
                       base::Time,
                       base::RepeatingCallback<bool(const GURL&)>,
                       base::OnceClosure done) {
    std::move(done).Run();
  }

 private:
  StoragePartitionConfig config_;
  network::mojom::NetworkContext network_;
};

class BrowsingDataRemover {
 public:
  enum : uint64_t {
    DATA_TYPE_COOKIES = 1ull << 0,
    DATA_TYPE_LOCAL_STORAGE = 1ull << 1,
    DATA_TYPE_INDEXED_DB = 1ull << 2,
    DATA_TYPE_FILE_SYSTEMS = 1ull << 3,
    DATA_TYPE_SERVICE_WORKERS = 1ull << 4,
    DATA_TYPE_CACHE_STORAGE = 1ull << 5,
    DATA_TYPE_BACKGROUND_FETCH = 1ull << 6,
    DATA_TYPE_MEDIA_LICENSES = 1ull << 7,
    DATA_TYPE_INTEREST_GROUPS = 1ull << 8,
    DATA_TYPE_DEVICE_BOUND_SESSIONS = 1ull << 9,
    DATA_TYPE_CACHE = 1ull << 10,
  };
};

class NavigationController {
 public:
  struct LoadURLParams {
    explicit LoadURLParams(const GURL& target) : url(target) {}
    GURL url;
    ui::PageTransition transition_type = ui::PAGE_TRANSITION_TYPED;
  };
  void LoadURLWithParams(const LoadURLParams& params) {
    loaded.push_back(params.url);
  }
  std::vector<GURL> loaded;
};

class WebContents {
 public:
  struct CreateParams {
    CreateParams(BrowserContext* context, SiteInstance* site)
        : browser_context(context), site_instance(site) {}
    BrowserContext* browser_context;
    SiteInstance* site_instance;
    bool initially_hidden = false;
  };
  static std::unique_ptr<WebContents> Create(const CreateParams& params) {
    auto made = std::make_unique<WebContents>();
    made->context_ = params.browser_context;
    made->site_ = params.site_instance
                      ? params.site_instance->shared_from_this()
                      : nullptr;
    if (made->site_) {
      params.browser_context->LoadStoragePartition(
          made->site_->GetStoragePartitionConfig());
    }
    return made;
  }
  BrowserContext* GetBrowserContext() const { return context_; }
  SiteInstance* GetSiteInstance() const { return site_.get(); }
  NavigationController& GetController() { return controller_; }

 private:
  BrowserContext* context_ = nullptr;
  std::shared_ptr<SiteInstance> site_;
  NavigationController controller_;
};

}

class Profile : public content::BrowserContext {
 public:
  bool IsOffTheRecord() const { return off_the_record; }
  void LoadStoragePartition(
      const content::StoragePartitionConfig& config) override {
    GetStoragePartition(config, true);
  }
  content::StoragePartition* GetStoragePartition(
      const content::StoragePartitionConfig& config,
      bool can_create = true) {
    auto found = partitions_.find(config.partition_domain());
    if (found != partitions_.end()) {
      return found->second.get();
    }
    if (!can_create) {
      return nullptr;
    }
    auto made = std::make_unique<content::StoragePartition>(config);
    content::StoragePartition* raw = made.get();
    partitions_[config.partition_domain()] = std::move(made);
    if (!config.is_default()) {
      fake::ContainerFoldersOnDisk().insert(config.partition_domain());
    }
    return raw;
  }
  content::StoragePartition* GetStoragePartition(content::SiteInstance* site,
                                                 bool can_create = true) {
    return site ? GetStoragePartition(site->GetStoragePartitionConfig(),
                                      can_create)
                : nullptr;
  }
  template <typename F>
  void ForEachLoadedStoragePartition(F&& visit) {
    for (auto& [domain, partition] : partitions_) {
      visit(partition.get());
    }
  }
  base::FilePath GetPath() const { return base::FilePath("/profile"); }
  base::WeakPtr<Profile> GetWeakPtr() { return base::WeakPtr<Profile>(this); }
  void AsyncObliterateStoragePartition(const std::string& domain,
                                       base::OnceClosure,
                                       base::OnceClosure done) {
    const bool kept_because_loaded = partitions_.contains(domain);
    queued_folder_deletes_.push_back(
        [this, domain, kept_because_loaded, done]() mutable {
          if (!kept_because_loaded) {
            if (partitions_.contains(domain)) {
              folders_deleted_under_a_live_partition.push_back(domain);
            }
            fake::ContainerFoldersOnDisk().erase(domain);
          }
          std::move(done).Run();
        });
  }
  void RunQueuedFolderDeletes() {
    std::vector<base::OnceClosure> queued = std::move(queued_folder_deletes_);
    queued_folder_deletes_.clear();
    for (base::OnceClosure& delete_folder : queued) {
      std::move(delete_folder).Run();
    }
  }

  bool off_the_record = false;
  std::vector<std::string> folders_deleted_under_a_live_partition;

 private:
  std::map<std::string, std::unique_ptr<content::StoragePartition>> partitions_;
  std::vector<base::OnceClosure> queued_folder_deletes_;
};

namespace ardia {

inline GURL SiteOf(std::string_view spec) {
  return GURL(spec);
}

inline std::string RegistrableDomainOf(const GURL& site) {
  return site.spec();
}

}
