#pragma once

#include <unistd.h>

#include <algorithm>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <functional>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#define FROM_HERE 0

namespace fake {

inline std::string Setting(const char* name) {
  const char* value = std::getenv(name);
  return value ? value : "";
}

inline std::multimap<double, std::function<void()>>& Tasks() {
  static std::multimap<double, std::function<void()>> tasks;
  return tasks;
}

inline double& Now() {
  static double now = 0;
  return now;
}

inline void Post(double delay, std::function<void()> task) {
  Tasks().emplace(Now() + delay, std::move(task));
}

inline void RunUntil(double end) {
  while (!Tasks().empty() && Tasks().begin()->first <= end) {
    auto next = Tasks().extract(Tasks().begin());
    Now() = next.key();
    next.mapped()();
  }
  Now() = end;
}

inline void RunUntilIdle() {
  while (!Tasks().empty()) {
    RunUntil(Tasks().begin()->first);
  }
}

}

namespace base {

template <typename Signature>
class OnceCallback;
template <typename R, typename... Args>
class OnceCallback<R(Args...)> {
 public:
  OnceCallback() = default;
  template <typename F>
  OnceCallback(F run) : run_(std::make_shared<F>(std::move(run))) {
    call_ = [held = std::static_pointer_cast<F>(run_)](Args... args) -> R {
      return std::move (*held)(std::forward<Args>(args)...);
    };
  }
  R Run(Args... args) const { return call_(std::forward<Args>(args)...); }
  R operator()(Args... args) const { return call_(std::forward<Args>(args)...); }
  explicit operator bool() const { return static_cast<bool>(call_); }

 private:
  std::shared_ptr<void> run_;
  std::function<R(Args...)> call_;
};
template <typename Signature>
using RepeatingCallback = OnceCallback<Signature>;
using OnceClosure = OnceCallback<void()>;

template <typename F, typename... A>
auto BindOnce(F&& f, A&&... a) {
  return std::bind_front(std::forward<F>(f), std::forward<A>(a)...);
}
template <typename F, typename... A>
auto BindRepeating(F&& f, A&&... a) {
  return std::bind_front(std::forward<F>(f), std::forward<A>(a)...);
}
struct DoNothing {
  template <typename... A>
  void operator()(A&&...) const {}
};

template <typename T>
class NoDestructor {
 public:
  T& operator*() { return *held_; }

 private:
  T* held_ = new T();
};

class FilePath {
 public:
  static constexpr char kCurrentDirectory[] = ".";
  FilePath() = default;
  explicit FilePath(std::string_view value) : value_(value) {}
  const std::string& value() const { return value_; }
  bool empty() const { return value_.empty(); }
  bool IsAbsolute() const { return value_.starts_with('/'); }
  bool ReferencesParent() const {
    const std::filesystem::path path(value_);
    return std::ranges::count(path, "..") > 0;
  }
  FilePath BaseName() const {
    return FilePath(std::filesystem::path(value_).filename().string());
  }
  FilePath DirName() const {
    return FilePath(std::filesystem::path(value_).parent_path().string());
  }
  FilePath Append(const FilePath& name) const {
    return FilePath(value_ + "/" + name.value_);
  }
  auto operator<=>(const FilePath&) const = default;

 private:
  std::string value_;
};

inline bool PathExists(const FilePath& path) {
  return std::filesystem::exists(path.value());
}
inline bool IsLink(const FilePath& path) {
  return std::filesystem::is_symlink(path.value());
}
inline bool DeletePathRecursively(const FilePath& path) {
  if (path.BaseName().value() == fake::Setting("FAKE_LOCKED") &&
      fake::Now() < std::strtod(fake::Setting("FAKE_LOCKED_FOR").c_str(), nullptr)) {
    return false;
  }
  if (fake::Setting("FAKE_CRASH") == "halfway" && PathExists(path)) {
    std::filesystem::remove(path.value() + "/Cookies");
    _exit(9);
  }
  std::filesystem::remove_all(path.value());
  if (path.BaseName().value() == fake::Setting("FAKE_WRITTEN_BACK")) {
    std::filesystem::create_directories(path.value());
    std::ofstream(path.value() + "/Cookies") << "late";
  }
  return true;
}

class Value {
 public:
  explicit Value(std::string text) : text_(std::move(text)) {}
  const std::string& text() const { return text_; }
  bool operator==(const Value&) const = default;

 private:
  std::string text_;
};
class ListValue {
 public:
  void Append(Value value) { values_.push_back(std::move(value)); }
  size_t EraseValue(const Value& value) { return std::erase(values_, value); }
  auto begin() const { return values_.begin(); }
  auto end() const { return values_.end(); }

 private:
  std::vector<Value> values_;
};
class DictValue {
 public:
  DictValue Set(std::string_view, bool value) && {
    deleted = value;
    return *this;
  }
  bool deleted = false;
};
inline Value FilePathToValue(const FilePath& path) {
  return Value(path.value());
}
inline std::optional<FilePath> ValueToFilePath(const Value& value) {
  return FilePath(value.text());
}

struct MayBlock {};
enum class TaskPriority { USER_VISIBLE };
enum class TaskShutdownBehavior { SKIP_ON_SHUTDOWN };
struct TaskTraits {
  constexpr TaskTraits(MayBlock, TaskPriority, TaskShutdownBehavior) {}
};
struct Seconds {
  explicit Seconds(int value) : value(value) {}
  int value;
};
class SequencedTaskRunner {
 public:
  static SequencedTaskRunner* GetCurrentDefault() {
    static SequencedTaskRunner runner;
    return &runner;
  }
  void PostTask(int, OnceClosure task) {
    PostDelayedTask(0, task, Seconds(0));
  }
  void PostDelayedTask(int, OnceClosure task, Seconds delay) {
    fake::Post(delay.value, [task]() mutable { task.Run(); });
  }
};
struct ThreadPool {
  template <typename Task, typename Reply>
  static void PostTaskAndReplyWithResult(int, TaskTraits, Task task, Reply reply) {
    OnceClosure run([task, reply]() mutable {
      auto result = std::move(task)();
      OnceClosure answer([reply, result]() mutable { std::move(reply)(result); });
      fake::Post(0, [answer]() mutable { answer.Run(); });
    });
    fake::Post(0, [run]() mutable { run.Run(); });
  }
};

}

namespace prefs {
inline constexpr char kProfilesDeleted[] = "deleted";
inline constexpr char kProfileLastUsed[] = "last_used";
}

class PrefService {
 public:
  explicit PrefService(std::string file) : file_(std::move(file)) {
    std::ifstream saved(file_);
    for (std::string key, value; std::getline(saved, key, '=') && std::getline(saved, value);) {
      if (key == prefs::kProfilesDeleted) {
        deleted.Append(base::Value(value));
      } else if (key == prefs::kProfileLastUsed) {
        last_used = base::FilePath(value);
      } else {
        recorded.insert(base::FilePath(value));
      }
    }
  }
  const base::ListValue& GetList(const char*) const { return deleted; }
  base::FilePath GetFilePath(const char*) const { return last_used; }
  void Write() const {
    std::ofstream saved(file_);
    for (const base::Value& value : deleted) {
      saved << prefs::kProfilesDeleted << "=" << value.text() << "\n";
    }
    for (const base::FilePath& path : recorded) {
      saved << "recorded=" << path.value() << "\n";
    }
    saved << prefs::kProfileLastUsed << "=" << last_used.value() << "\n";
  }
  void CommitPendingWrite(base::OnceClosure done) {
    Write();
    if (fake::Setting("FAKE_CRASH") == "saved") {
      _exit(9);
    }
    fake::Post(2, [done]() mutable { done.Run(); });
  }

  base::ListValue deleted;
  base::FilePath last_used{"Default"};
  std::set<base::FilePath> recorded;
  base::OnceClosure changed;

 private:
  std::string file_;
};
class ScopedListPrefUpdate {
 public:
  ScopedListPrefUpdate(PrefService* service, const char*) : service_(service) {}
  ~ScopedListPrefUpdate() {
    if (service_->changed) {
      service_->changed.Run();
    }
  }
  base::ListValue* operator->() { return &service_->deleted; }

 private:
  PrefService* service_;
};
class PrefChangeRegistrar {
 public:
  void Init(PrefService* service) { service_ = service; }
  void Add(const char*, base::OnceClosure changed) { service_->changed = changed; }
  void Reset() { service_->changed = {}; }

 private:
  PrefService* service_ = nullptr;
};

class Profile {};
class ProfileAttributesEntry {
 public:
  explicit ProfileAttributesEntry(base::FilePath path) : path_(std::move(path)) {}
  base::FilePath GetPath() const { return path_; }

 private:
  base::FilePath path_;
};
class ProfileAttributesStorage {
 public:
  explicit ProfileAttributesStorage(PrefService* service) : service_(service) {}
  std::vector<ProfileAttributesEntry*> GetAllProfilesAttributes() {
    entries_.clear();
    std::vector<ProfileAttributesEntry*> all;
    for (const base::FilePath& path : service_->recorded) {
      all.push_back(entries_.emplace_back(std::make_unique<ProfileAttributesEntry>(path)).get());
    }
    return all;
  }
  bool GetProfileAttributesWithPath(const base::FilePath& path) const {
    return service_->recorded.contains(path);
  }
  void RemoveProfile(const base::FilePath& path) {
    if (service_->recorded.erase(path) != 1) {
      std::abort();
    }
  }

 private:
  PrefService* service_;
  std::vector<std::unique_ptr<ProfileAttributesEntry>> entries_;
};

struct ProfileMetrics {
  enum ProfileDelete { DELETE_PROFILE_SETTINGS };
};
class DeleteProfileHelper {
 public:
  void MaybeScheduleProfileForDeletion(const base::FilePath& path, base::DoNothing, ProfileMetrics::ProfileDelete);
  void CleanUpDeletedProfiles();
};
class ProfileManager {
 public:
  ProfileManager(base::FilePath folder, PrefService* service) : folder_(std::move(folder)), storage_(service) {}
  static base::FilePath GetInitialProfileDir() { return base::FilePath("Default"); }
  const base::FilePath& user_data_dir() const { return folder_; }
  bool IsAllowedProfilePath(const base::FilePath& path) const { return path.DirName() == folder_; }
  ProfileAttributesStorage& GetProfileAttributesStorage() { return storage_; }
  DeleteProfileHelper& GetDeleteProfileHelper() { return helper_; }
  Profile* GetProfileByPath(const base::FilePath& path) { return loaded.contains(path) ? &profile_ : nullptr; }
  void CreateProfileAsync(const base::FilePath& path, base::OnceCallback<void(Profile*)> done);

  std::set<base::FilePath> loaded;

 private:
  base::FilePath folder_;
  ProfileAttributesStorage storage_;
  DeleteProfileHelper helper_;
  Profile profile_;
};
struct BrowserProcess {
  PrefService* local_state() { return state; }
  ProfileManager* profile_manager() { return manager; }
  PrefService* state;
  ProfileManager* manager;
};
inline BrowserProcess* g_browser_process = nullptr;

namespace profiles {
inline void SetLastUsedProfile(const base::FilePath& folder) {
  g_browser_process->state->last_used = folder;
}
}
namespace web_app::internals {
inline base::SequencedTaskRunner* GetShortcutIOTaskRunner() {
  return base::SequencedTaskRunner::GetCurrentDefault();
}
inline void DeleteAllShortcutsForProfile(const base::FilePath& path) {
  std::filesystem::remove(path.DirName().DirName().value() + "/apps/" + path.BaseName().value());
}
}
namespace chrome {
inline void GetUserCacheDirectory(const base::FilePath& path, base::FilePath* cache) {
  *cache = path.DirName().DirName().Append(base::FilePath("cache")).Append(path.BaseName());
}
}

inline std::set<base::FilePath>& Marked() {
  static std::set<base::FilePath> marked;
  return marked;
}
inline bool IsProfileDirectoryMarkedForDeletion(const base::FilePath& path) {
  return Marked().contains(path);
}
inline bool ScheduleProfileDirectoryForDeletion(const base::FilePath& path) {
  return !Marked().contains(path);
}
inline void MarkProfileDirectoryForDeletion(const base::FilePath& path) {
  if (!g_browser_process->state->recorded.contains(path)) {
    std::abort();
  }
  Marked().insert(path);
  ScopedListPrefUpdate(g_browser_process->state, prefs::kProfilesDeleted)->Append(base::FilePathToValue(path.BaseName()));
}
inline void NukeProfileFromDisk(const base::FilePath& path, base::OnceClosure done, int tries = 3) {
  base::FilePath cache;
  chrome::GetUserCacheDirectory(path, &cache);
  const bool removed = base::DeletePathRecursively(path) && base::DeletePathRecursively(cache);
  if (!removed && tries > 1) {
    fake::Post(1, [path, done, tries] { NukeProfileFromDisk(path, done, tries - 1); });
  } else if (done) {
    done.Run();
  }
}
inline void DeleteProfileHelper::MaybeScheduleProfileForDeletion(const base::FilePath& path, base::DoNothing, ProfileMetrics::ProfileDelete) {
  if (fake::Setting("FAKE_PAGE_STAYS") == "1") {
    return;
  }
  fake::Post(0.5, [path] {
    MarkProfileDirectoryForDeletion(path);
    g_browser_process->manager->GetProfileAttributesStorage().RemoveProfile(path);
    g_browser_process->manager->loaded.erase(path);
    NukeProfileFromDisk(path, {});
  });
}
inline void DeleteProfileHelper::CleanUpDeletedProfiles() {
  const base::ListValue listed = g_browser_process->state->deleted;
  for (const base::Value& value : listed) {
    const base::FilePath path = g_browser_process->manager->user_data_dir().Append(base::FilePath(value.text()));
    fake::Post(0, [path, value] {
      NukeProfileFromDisk(path, base::OnceClosure([value] {
        ScopedListPrefUpdate(g_browser_process->state, prefs::kProfilesDeleted)->EraseValue(value);
      }));
    });
  }
}
inline void ProfileManager::CreateProfileAsync(const base::FilePath& path, base::OnceCallback<void(Profile*)> done) {
  fake::Post(0.2, [this, path, done]() mutable {
    std::filesystem::create_directories(path.value());
    std::ofstream(path.value() + "/Preferences") << "{}";
    g_browser_process->state->recorded.insert(path);
    loaded.insert(path);
    done.Run(&profile_);
  });
}

class ChromeBrowserMainExtraParts {
 public:
  virtual ~ChromeBrowserMainExtraParts() = default;
  virtual void PreProfileInit() {}
  virtual void PostMainMessageLoopRun() {}
};

namespace ardia {
inline base::FilePath PathFromUTF8(std::string_view text) { return base::FilePath(text); }
struct Reply {
  void Send(base::DictValue answer) { std::puts(answer.deleted ? "gone" : "left"); }
  void Error(std::string_view) { std::puts("refused"); }
};
struct ArgsCall {
  std::string String(std::string_view) const { return folder; }
  Reply TakeReply() { return {}; }
  std::string folder;
};
}
#define AC_ARGS_CALL(name) void name(ardia::ArgsCall& call)
