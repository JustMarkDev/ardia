from pathlib import Path
import os
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
NAME = 'chromium-user-script-listener-per-profile.patch'
PATCH = REPO / 'engine/patches' / NAME
SERIES = REPO / 'engine/patches/series'
WINDOWS_ACCEPTED = REPO / 'scripts/windows/engine/accepted-patches.txt'
APPLY = REPO / 'engine/ardiacore/apply.sh'
ENV = REPO / 'engine/patches/build/env.sh'
FIXTURE = Path(__file__).resolve().parent / 'fixtures/user-script-listener'
LISTENER = 'chrome/browser/extensions/user_script_listener.cc'
LISTENER_HEADER = 'chrome/browser/extensions/user_script_listener.h'
MANAGER = 'extensions/browser/user_script_manager.cc'
LOADER = 'extensions/browser/user_script_loader.cc'
COMPILER = shutil.which('clang++') or shutil.which('g++')

LISTENER_FUNCTIONS = ['CreateAndAddNavigationThrottle', 'OnScriptsLoaded', 'ShouldDelayRequest', 'StartDelayedRequests',
                      'CheckIfAllUserScriptsReady', 'UserScriptsReady', 'OnUserScriptsDeadline', 'ProfileDestroyed',
                      'AppendNewURLPatterns', 'CollectURLPatterns', 'OnExtensionLoaded', 'OnShutdown']
MANAGER_FUNCTIONS = ['OnExtensionLoaded', 'OnExtensionUnloaded', 'OnInitialExtensionLoadComplete',
                     'RemovePendingExtensionLoadAndSignal', 'PostSignalIfNoPendingLoads', 'SignalIfNoPendingLoads']

HARNESS = r'''#include <cstdio>
#include <cstring>
#include <deque>
#include <functional>
#include <list>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <type_traits>
#include <utility>
#include <vector>

#define FROM_HERE 0
int g_check_failures = 0;
int g_error_logs = 0;
#define CHECK(cond, ...) ((cond) ? (void)0 : (void)++g_check_failures)
#define CHECK_EQ(a, b, ...) CHECK((a) == (b))
#define DCHECK(cond) CHECK(cond)
struct LogLine {
  ~LogLine() { ++g_error_logs; }
  template <class T>
  LogLine& operator<<(const T&) { return *this; }
};
#define LOG(severity) LogLine()

bool g_ardia_scripts_wait_at_response = false;

namespace base {
enum class NotFatalUntil { M161 };
struct TimeDelta {
  long long ms = 0;
};
constexpr TimeDelta Seconds(long long s) { return {s * 1000}; }

template <class Sig>
class OnceCallback;
template <class R, class... A>
class OnceCallback<R(A...)> {
 public:
  OnceCallback() = default;
  template <class F, class = std::enable_if_t<!std::is_same_v<std::decay_t<F>, OnceCallback>>>
  OnceCallback(F f) : f_(std::move(f)) {}
  bool is_null() const { return !f_; }
  R Run(A... a) && {
    auto f = std::move(f_);
    f_ = nullptr;
    return f(std::forward<A>(a)...);
  }

 private:
  std::function<R(A...)> f_;
};
using OnceClosure = OnceCallback<void()>;

template <class T>
class WeakPtr {
 public:
  WeakPtr() = default;
  WeakPtr(T* p, std::shared_ptr<bool> alive) : p_(p), alive_(std::move(alive)) {}
  T* get() const { return alive_ && *alive_ ? p_ : nullptr; }
  T* operator->() const { return get(); }
  explicit operator bool() const { return get() != nullptr; }

 private:
  T* p_ = nullptr;
  std::shared_ptr<bool> alive_;
};
template <class T>
class WeakPtrFactory {
 public:
  explicit WeakPtrFactory(T* p) : p_(p) {}
  ~WeakPtrFactory() { *alive_ = false; }
  WeakPtr<T> GetWeakPtr() { return WeakPtr<T>(p_, alive_); }

 private:
  T* p_;
  std::shared_ptr<bool> alive_ = std::make_shared<bool>(true);
};

template <class T>
struct UnretainedWrapper {
  T* p;
};
template <class T>
UnretainedWrapper<T> Unretained(T* p) { return {p}; }
template <class T>
T* Receiver(T* p) { return p; }
template <class T>
T* Receiver(UnretainedWrapper<T> p) { return p.p; }
template <class T>
T* Receiver(const WeakPtr<T>& p) { return p.get(); }

template <class F, class Recv, class... Bound>
auto BindOnce(F f, Recv recv, Bound... bound) {
  return [=](auto&&... rest) {
    auto* self = Receiver(recv);
    if (!self) {
      return;
    }
    (self->*f)(bound..., std::forward<decltype(rest)>(rest)...);
  };
}

template <class T>
class raw_ptr {
 public:
  raw_ptr(T* p = nullptr) : p_(p) {}
  T* get() const { return p_; }
  operator T*() const { return p_; }
  T* operator->() const { return p_; }

 private:
  T* p_;
};

template <class T>
using circular_deque = std::deque<T>;

long long g_now_ms = 0;
std::deque<OnceClosure> g_tasks;
struct SequencedTaskRunner {
  static SequencedTaskRunner* GetCurrentDefault() {
    static SequencedTaskRunner runner;
    return &runner;
  }
  void PostTask(int, OnceClosure task) { g_tasks.push_back(std::move(task)); }
};
void RunUntilIdle() {
  while (!g_tasks.empty()) {
    OnceClosure task = std::move(g_tasks.front());
    g_tasks.pop_front();
    std::move(task).Run();
  }
}

struct OneShotTimer;
std::set<OneShotTimer*> g_timers;
struct OneShotTimer {
  OneShotTimer() { g_timers.insert(this); }
  ~OneShotTimer() { g_timers.erase(this); }
  OneShotTimer(const OneShotTimer&) = delete;
  OneShotTimer& operator=(const OneShotTimer&) = delete;
  void Start(int, TimeDelta delay, OnceClosure task) {
    due = g_now_ms + delay.ms;
    task_ = std::move(task);
    running = true;
  }
  void Stop() {
    running = false;
    task_ = OnceClosure();
  }
  bool running = false;
  long long due = 0;
  OnceClosure task_;
};
void AdvanceMs(long long ms) {
  long long target = g_now_ms + ms;
  for (;;) {
    OneShotTimer* next = nullptr;
    for (OneShotTimer* timer : g_timers) {
      if (timer->running && timer->due <= target && (!next || timer->due < next->due)) {
        next = timer;
      }
    }
    if (!next) {
      break;
    }
    g_now_ms = next->due;
    next->running = false;
    OnceClosure task = std::move(next->task_);
    std::move(task).Run();
    RunUntilIdle();
  }
  g_now_ms = target;
}

template <class S, class O>
struct ScopedMultiSourceObservation {
  explicit ScopedMultiSourceObservation(O*) {}
  void AddObservation(S* s) { sources.insert(s); }
  void RemoveObservation(S* s) { sources.erase(s); }
  bool IsObservingSource(S* s) const { return sources.count(s); }
  std::set<S*> sources;
};
template <class S, class O>
struct ScopedObservation {
  explicit ScopedObservation(O*) {}
  void Observe(S*) {}
  void Reset() {}
};

struct ReadOnlySharedMemoryRegion {
  bool valid = false;
  bool IsValid() const { return valid; }
};
template <class T>
struct PassKey {};
}  // namespace base
using base::raw_ptr;

struct GURL {
  std::string spec;
};
struct URLPattern {
  std::string prefix;
  bool MatchesURL(const GURL& url) const { return url.spec.rfind(prefix, 0) == 0; }
};

namespace content {
class BrowserContext {
 public:
  explicit BrowserContext(BrowserContext* original = nullptr) : original_(original) {}
  virtual ~BrowserContext() = default;
  bool IsOffTheRecord() const { return original_ != nullptr; }
  BrowserContext* original_;
};
struct WebContents {
  BrowserContext* context;
  BrowserContext* GetBrowserContext() { return context; }
};
struct NavigationHandle {
  GURL url;
  WebContents* web_contents;
  const GURL& GetURL() { return url; }
  WebContents* GetWebContents() { return web_contents; }
};
class NavigationThrottleRegistry;
class NavigationThrottle {
 public:
  enum ThrottleCheckResult { PROCEED, DEFER, CANCEL };
  explicit NavigationThrottle(NavigationThrottleRegistry& registry) : registry_(&registry) {}
  virtual ~NavigationThrottle() = default;
  virtual ThrottleCheckResult WillStartRequest() { return PROCEED; }
  virtual ThrottleCheckResult WillProcessResponse() { return PROCEED; }
  virtual const char* GetNameForLogging() = 0;
  void Resume();

 private:
  NavigationThrottleRegistry* registry_;
};
class NavigationThrottleRegistry {
 public:
  explicit NavigationThrottleRegistry(NavigationHandle& handle) : handle_(handle) {}
  NavigationHandle& GetNavigationHandle() { return handle_; }
  void AddThrottle(std::unique_ptr<NavigationThrottle> throttle) { throttles.push_back(std::move(throttle)); }
  NavigationHandle& handle_;
  std::vector<std::unique_ptr<NavigationThrottle>> throttles;
  std::function<void()> on_resume;
};
inline void NavigationThrottle::Resume() {
  if (registry_->on_resume) {
    registry_->on_resume();
  }
}
class RenderProcessHost {
 public:
  class iterator {
   public:
    bool IsAtEnd() const { return true; }
    void Advance() {}
    RenderProcessHost* GetCurrentValue() { return nullptr; }
  };
  static iterator AllHostsIterator() { return {}; }
  static RenderProcessHost* FromID(int) { return nullptr; }
  int GetDeprecatedID() const { return 0; }
};
}  // namespace content

class Profile : public content::BrowserContext {
 public:
  using BrowserContext::BrowserContext;
  static Profile* FromBrowserContext(content::BrowserContext* context) { return static_cast<Profile*>(context); }
  Profile* GetOriginalProfile() { return original_ ? static_cast<Profile*>(original_) : this; }
};
class ProfileManager {};
class ProfileManagerObserver {
 public:
  virtual ~ProfileManagerObserver() = default;
  virtual void OnProfileAdded(Profile*) {}
};

namespace extensions {
enum class UnloadedExtensionReason { DISABLE };
struct URLPatternSet {
  std::vector<URLPattern> patterns;
  auto begin() const { return patterns.begin(); }
  auto end() const { return patterns.end(); }
  bool is_empty() const { return patterns.empty(); }
};
struct UserScript {
  URLPatternSet patterns;
  const URLPatternSet& url_patterns() const { return patterns; }
};
using UserScriptList = std::vector<std::unique_ptr<UserScript>>;
using ExtensionId = std::string;
class Extension {
 public:
  std::string id_;
  UserScriptList scripts;
  const std::string& id() const { return id_; }
};
struct ContentScriptsInfo {
  static const UserScriptList& GetContentScripts(const Extension* extension) { return extension->scripts; }
};
std::map<std::pair<content::BrowserContext*, std::string>, URLPatternSet> g_persistent_patterns;
namespace scripting {
URLPatternSet GetPersistentScriptURLPatterns(content::BrowserContext* context, const std::string& id) {
  auto found = g_persistent_patterns.find({context, id});
  return found == g_persistent_patterns.end() ? URLPatternSet() : found->second;
}
}  // namespace scripting
class ExtensionRegistry {
 public:
  explicit ExtensionRegistry(content::BrowserContext* context) : context_(context) {}
  content::BrowserContext* browser_context() const { return context_; }

 private:
  content::BrowserContext* context_;
};
class ExtensionRegistryObserver {
 public:
  virtual ~ExtensionRegistryObserver() = default;
  virtual void OnExtensionLoaded(content::BrowserContext*, const Extension*) {}
  virtual void OnExtensionUnloaded(content::BrowserContext*, const Extension*, UnloadedExtensionReason) {}
  virtual void OnShutdown(ExtensionRegistry*) {}
};
}  // namespace extensions

using content::NavigationThrottle;

namespace extensions {
LISTENER_CLASS

UserScriptListener::UserScriptListener() = default;
UserScriptListener::~UserScriptListener() = default;
void UserScriptListener::OnProfileAdded(Profile*) {}
void UserScriptListener::OnExtensionUnloaded(content::BrowserContext*, const Extension*, UnloadedExtensionReason) {}

LISTENER_SOURCE

class ExtensionsBrowserClient {
 public:
  static ExtensionsBrowserClient* Get() {
    static ExtensionsBrowserClient client;
    return &client;
  }
  void SignalContentScriptsLoaded(content::BrowserContext* context) {
    if (listener) {
      listener->OnScriptsLoaded(context);
    }
  }
  UserScriptListener* listener = nullptr;
};

namespace mojom {
struct HostID {
  std::string id;
};
}  // namespace mojom
class ScriptInjectionTracker {
 public:
  template <class... A>
  static void DidUpdateScriptsInRenderer(A&&...) {}
};
class UserScriptLoader {
 public:
  using ScriptsLoadedCallback = base::OnceCallback<void(UserScriptLoader*, const std::optional<std::string>&)>;
  enum class SendUpdateResult { kNoActionTaken, kRendererHasBeenNotified };
  class Observer {
   public:
    virtual void OnScriptsLoaded(UserScriptLoader*, content::BrowserContext*) = 0;
  };
  struct Observers {
    Observer* begin() { return nullptr; }
    Observer* end() { return nullptr; }
  };
  explicit UserScriptLoader(std::string id) : host_id_{std::move(id)} {}
  virtual ~UserScriptLoader() {
    std::list<ScriptsLoadedCallback> remaining;
    remaining.splice(remaining.end(), loading_callbacks_);
    for (auto& callback : remaining) {
      std::move(callback).Run(this, std::make_optional(std::string("destroyed")));
    }
  }
  const mojom::HostID& host_id() const { return host_id_; }
  void OnScriptsLoaded(UserScriptList user_scripts, base::ReadOnlySharedMemoryRegion shared_memory);
  void StartLoad() { ++starts; }
  SendUpdateResult SendUpdate(content::RenderProcessHost*, const base::ReadOnlySharedMemoryRegion&) {
    return SendUpdateResult::kNoActionTaken;
  }
  std::optional<UserScriptList> loaded_scripts_;
  bool queued_load_ = false;
  base::ReadOnlySharedMemoryRegion shared_memory_;
  Observers observers_;
  std::list<ScriptsLoadedCallback> loading_callbacks_;
  mojom::HostID host_id_;
  content::BrowserContext* browser_context_ = nullptr;
  int starts = 0;
};

LOADER_SOURCE

enum class LoadMode { kAsync, kSync, kNothing };
std::map<std::string, LoadMode> g_load_modes;
class ExtensionUserScriptLoader : public UserScriptLoader {
 public:
  ExtensionUserScriptLoader(std::string id, LoadMode mode) : UserScriptLoader(std::move(id)), mode_(mode) {}
  bool AddScriptsForExtensionLoad(const Extension&, ScriptsLoadedCallback callback) {
    switch (mode_) {
      case LoadMode::kNothing:
        return false;
      case LoadMode::kSync:
        std::move(callback).Run(this, std::make_optional(std::string("no changes")));
        return true;
      case LoadMode::kAsync:
        loading_callbacks_.push_back(std::move(callback));
        return true;
    }
    return false;
  }
  LoadMode mode_;
};

class UserScriptManager {
 public:
  explicit UserScriptManager(content::BrowserContext* context) : browser_context_(context) {}
  ExtensionUserScriptLoader* GetUserScriptLoaderForExtension(const ExtensionId& id) {
    auto found = extension_script_loaders_.find(id);
    if (found != extension_script_loaders_.end()) {
      return found->second.get();
    }
    return extension_script_loaders_.emplace(id, std::make_unique<ExtensionUserScriptLoader>(id, g_load_modes[id]))
        .first->second.get();
  }
  void OnExtensionLoaded(content::BrowserContext* browser_context, const Extension* extension);
  void OnExtensionUnloaded(content::BrowserContext* browser_context, const Extension* extension,
                           UnloadedExtensionReason reason);
  void OnInitialExtensionLoadComplete(UserScriptLoader* loader, const std::optional<std::string>& error);
  void RemovePendingExtensionLoadAndSignal(const ExtensionId& extension_id);
  void PostSignalIfNoPendingLoads();
  void SignalIfNoPendingLoads();
  std::map<ExtensionId, std::unique_ptr<ExtensionUserScriptLoader>> extension_script_loaders_;
  std::set<ExtensionId> pending_initial_extension_loads_;
  bool adding_scripts_for_extension_load_ = false;
  const raw_ptr<content::BrowserContext> browser_context_;
  base::WeakPtrFactory<UserScriptManager> weak_factory_{this};
};

MANAGER_SOURCE
}  // namespace extensions

using namespace extensions;

struct Nav {
  content::WebContents web_contents;
  content::NavigationHandle handle;
  content::NavigationThrottleRegistry registry{handle};
  int stage = 0;
  int deferred_at = -1;
  int resumes = 0;
  bool committed = false;
  std::function<void()> on_resumed;
  Nav(content::BrowserContext* context, const std::string& url) : web_contents{context}, handle{GURL{url}, &web_contents} {}
  bool throttled() const { return !registry.throttles.empty(); }
  void Start(UserScriptListener& listener) {
    listener.CreateAndAddNavigationThrottle(registry);
    registry.on_resume = [this] {
      ++resumes;
      if (on_resumed) {
        on_resumed();
      }
      Drive();
    };
    Drive();
  }
  void Drive() {
    while (stage < 2) {
      bool deferred = false;
      for (auto& throttle : registry.throttles) {
        auto result = stage == 0 ? throttle->WillStartRequest() : throttle->WillProcessResponse();
        deferred = deferred || result == NavigationThrottle::DEFER;
      }
      if (deferred) {
        deferred_at = stage;
      }
      ++stage;
      if (deferred) {
        return;
      }
    }
    committed = true;
  }
};

struct Rig {
  Profile profile;
  ExtensionRegistry registry{&profile};
  UserScriptManager manager{&profile};
  std::vector<std::unique_ptr<Extension>> extensions;
  explicit Rig(UserScriptListener& listener) { listener.extension_registry_observations_.AddObservation(&registry); }
  ExtensionUserScriptLoader* Load(UserScriptListener& listener, const std::string& id, LoadMode mode,
                                  const std::string& manifest_prefix, const std::string& persistent_prefix = "") {
    g_load_modes[id] = mode;
    auto extension = std::make_unique<Extension>();
    extension->id_ = id;
    if (!manifest_prefix.empty()) {
      auto script = std::make_unique<UserScript>();
      script->patterns.patterns.push_back(URLPattern{manifest_prefix});
      extension->scripts.push_back(std::move(script));
    }
    if (!persistent_prefix.empty()) {
      g_persistent_patterns[{&profile, id}].patterns.push_back(URLPattern{persistent_prefix});
    }
    manager.OnExtensionLoaded(&profile, extension.get());
    listener.OnExtensionLoaded(&profile, extension.get());
    extensions.push_back(std::move(extension));
    auto found = manager.extension_script_loaders_.find(id);
    return found == manager.extension_script_loaders_.end() ? nullptr : found->second.get();
  }
};

void Finish(ExtensionUserScriptLoader* loader, bool shared) {
  base::ReadOnlySharedMemoryRegion region;
  region.valid = shared;
  loader->OnScriptsLoaded(UserScriptList(), region);
  base::RunUntilIdle();
}

std::unique_ptr<Nav> Go(UserScriptListener& listener, content::BrowserContext* context, const std::string& url) {
  auto nav = std::make_unique<Nav>(context, url);
  nav->Start(listener);
  return nav;
}

SCENARIOS

int main(int argc, char** argv) {
  UserScriptListener listener;
  ExtensionsBrowserClient::Get()->listener = &listener;
  Run(listener, argv[1]);
  std::printf(" checks=%d\n", g_check_failures);
}
'''

SCENARIOS = r'''
void Run(UserScriptListener& listener, const std::string& name) {
  if (name == "ready_resumes") {
    Rig a(listener);
    auto* loader = a.Load(listener, "ublock", LoadMode::kAsync, "https://");
    auto nav = Go(listener, &a.profile, "https://example.com/");
    auto file = Go(listener, &a.profile, "file:///etc/hosts");
    bool before = nav->committed;
    Finish(loader, true);
    std::printf("throttled=%d before=%d after=%d file=%d", nav->throttled(), before, nav->committed,
                file->throttled());
  } else if (name == "other_profile_never_waits") {
    Rig a(listener);
    Rig b(listener);
    auto* slow = a.Load(listener, "ublock", LoadMode::kAsync, "https://");
    Finish(b.Load(listener, "ublock", LoadMode::kAsync, "https://"), true);
    auto nav = Go(listener, &b.profile, "https://example.com/");
    bool now = nav->committed;
    Finish(slow, true);
    std::printf("b_now=%d b_after_a=%d", now, nav->committed);
  } else if (name == "ready_profile_resumes_only_its_own") {
    Rig a(listener);
    Rig c(listener);
    auto* loader_a = a.Load(listener, "ublock", LoadMode::kAsync, "https://");
    auto* loader_c = c.Load(listener, "ublock", LoadMode::kAsync, "https://");
    auto nav_a = Go(listener, &a.profile, "https://example.com/");
    auto nav_c = Go(listener, &c.profile, "https://example.com/");
    Finish(loader_a, true);
    bool c_early = nav_c->committed;
    Finish(loader_c, true);
    std::printf("a=%d c_early=%d c=%d", nav_a->committed, c_early, nav_c->committed);
  } else if (name == "incognito_waits_for_its_original") {
    Rig a(listener);
    Profile incognito(&a.profile);
    auto* loader = a.Load(listener, "ublock", LoadMode::kAsync, "https://");
    auto nav = Go(listener, &incognito, "https://example.com/");
    bool before = nav->committed;
    Finish(loader, true);
    std::printf("throttled=%d before=%d after=%d", nav->throttled(), before, nav->committed);
  } else if (name == "unloaded_profile_releases_everyone") {
    auto a = std::make_unique<Rig>(listener);
    Rig b(listener);
    a->Load(listener, "ublock", LoadMode::kAsync, "https://");
    Finish(b.Load(listener, "ublock", LoadMode::kAsync, "https://"), true);
    auto own = Go(listener, &a->profile, "https://example.com/");
    auto early = Go(listener, &b.profile, "https://example.com/");
    content::BrowserContext* gone = &a->profile;
    listener.OnShutdown(&a->registry);
    a.reset();
    base::RunUntilIdle();
    auto late = Go(listener, &b.profile, "https://example.com/");
    base::AdvanceMs(60000);
    std::printf("own=%d early=%d late=%d left=%zu", own->committed, early->committed, late->committed,
                listener.profile_data_.count(gone));
  } else if (name == "sync_load_never_traps") {
    Rig a(listener);
    a.Load(listener, "quick", LoadMode::kSync, "https://");
    auto* loader = a.Load(listener, "ublock", LoadMode::kAsync, "https://");
    auto nav = Go(listener, &a.profile, "https://example.com/");
    Finish(loader, true);
    std::printf("committed=%d pending=%zu", nav->committed, a.manager.pending_initial_extension_loads_.size());
  } else if (name == "sync_load_alone_signals_after_the_listener") {
    Rig a(listener);
    a.Load(listener, "quick", LoadMode::kSync, "https://");
    auto nav = Go(listener, &a.profile, "https://example.com/");
    bool before = nav->committed;
    base::RunUntilIdle();
    std::printf("throttled=%d before=%d after=%d pending=%zu", nav->throttled(), before, nav->committed,
                a.manager.pending_initial_extension_loads_.size());
  } else if (name == "no_load_still_signals") {
    Rig a(listener);
    a.Load(listener, "scripter", LoadMode::kNothing, "", "https://");
    auto nav = Go(listener, &a.profile, "https://example.com/");
    bool before = nav->committed;
    base::RunUntilIdle();
    std::printf("throttled=%d before=%d after=%d", nav->throttled(), before, nav->committed);
  } else if (name == "unshared_scripts_still_answer") {
    Rig a(listener);
    auto* loader = a.Load(listener, "ublock", LoadMode::kAsync, "https://");
    auto nav = Go(listener, &a.profile, "https://example.com/");
    Finish(loader, false);
    std::printf("committed=%d waiting=%zu", nav->committed, loader->loading_callbacks_.size());
  } else if (name == "deadline_bounds_any_wait") {
    Rig a(listener);
    auto* loader = a.Load(listener, "ublock", LoadMode::kAsync, "https://");
    auto nav = Go(listener, &a.profile, "https://example.com/");
    base::AdvanceMs(9999);
    bool before = nav->committed;
    int logs_before = g_error_logs;
    base::AdvanceMs(1);
    bool at = nav->committed;
    int logs_at = g_error_logs;
    auto next = Go(listener, &a.profile, "https://example.com/next");
    Finish(loader, true);
    base::AdvanceMs(60000);
    std::printf("before=%d logs_before=%d at=%d logs_at=%d next_throttled=%d logs_end=%d", before, logs_before, at,
                logs_at, next->throttled(), g_error_logs);
  } else if (name == "waits_at_the_response") {
    g_ardia_scripts_wait_at_response = true;
    Rig a(listener);
    auto* loader = a.Load(listener, "ublock", LoadMode::kAsync, "https://");
    auto nav = Go(listener, &a.profile, "https://example.com/");
    int deferred_at = nav->deferred_at;
    Finish(loader, true);
    a.Load(listener, "ublock2", LoadMode::kAsync, "https://");
    Nav early(&a.profile, "https://example.com/early");
    listener.CreateAndAddNavigationThrottle(early.registry);
    early.registry.on_resume = [&early] { ++early.resumes; };
    auto& throttle = *early.registry.throttles.back();
    int start = throttle.WillStartRequest();
    Finish(a.manager.GetUserScriptLoaderForExtension("ublock2"), true);
    int response = throttle.WillProcessResponse();
    std::printf("deferred_at=%d committed=%d start=%d response=%d resumes=%d", deferred_at, nav->committed, start,
                response, early.resumes);
  } else if (name == "abandoned_navigation") {
    Rig a(listener);
    auto* loader = a.Load(listener, "ublock", LoadMode::kAsync, "https://");
    auto nav = Go(listener, &a.profile, "https://example.com/");
    nav.reset();
    Finish(loader, true);
    auto next = Go(listener, &a.profile, "https://example.com/");
    std::printf("next_throttled=%d next=%d", next->throttled(), next->committed);
  } else if (name == "resume_starts_another_navigation") {
    Rig a(listener);
    Rig c(listener);
    auto* loader_a = a.Load(listener, "ublock", LoadMode::kAsync, "https://");
    auto* loader_c = c.Load(listener, "ublock", LoadMode::kAsync, "https://");
    std::unique_ptr<Nav> spawned;
    auto nav = Go(listener, &a.profile, "https://example.com/");
    nav->on_resumed = [&] { spawned = Go(listener, &c.profile, "https://example.com/popup"); };
    Finish(loader_a, true);
    bool spawned_before = spawned && spawned->committed;
    Finish(loader_c, true);
    std::printf("first=%d spawned_throttled=%d spawned_before=%d spawned_after=%d", nav->committed,
                spawned && spawned->throttled(), spawned_before, spawned && spawned->committed);
  }
}
'''


def function(text, owner, name):
    found = re.search(rf'^(?:[\w:<>*&]+\s+)?{re.escape(owner)}::{re.escape(name)}\(', text, re.M)
    if not found:
        return None
    return text[found.start():closing(text, found.end())]


def closing(text, start):
    depth = 0
    for index in range(text.index('{', start), len(text)):
        if text[index] == '{':
            depth += 1
        elif text[index] == '}':
            depth -= 1
            if depth == 0:
                return index + 1
    raise AssertionError(f'unbalanced braces after {start}')


def declaration(text, head):
    start = text.index(head)
    return text[start:closing(text, start)] + ';'


def prepare(root, patched):
    shutil.copytree(FIXTURE, root, ignore=shutil.ignore_patterns('CHROMIUM_VERSION'))
    if patched:
        env = dict(os.environ, GIT_CEILING_DIRECTORIES=str(root.parent))
        subprocess.run(['git', 'apply', str(PATCH)], cwd=root, check=True, capture_output=True, env=env)
    script = APPLY.read_text()
    hooklib = script.split("read -r -d '' hooklib <<'PY' || true\n", 1)[1].split('\nPY\n', 1)[0]
    after = script.split(f'hook "$src/{LISTENER}" "', 1)[1]
    name = after.split('"', 1)[0]
    block = after.split("<<'PY'\n", 1)[1].split('\nPY\n', 1)[0]
    subprocess.run(['python3', '-c', hooklib + '\n' + block, 'apply', str(root / LISTENER), name], check=True,
                   capture_output=True)


def program(root):
    listener = (root / LISTENER).read_text()
    header = (root / LISTENER_HEADER).read_text()
    manager = (root / MANAGER).read_text()
    loader = (root / LOADER).read_text()
    listener_parts = re.findall(r'^constexpr base::TimeDelta \w+ = [^;]+;', listener, re.M)
    listener_parts.append(declaration(listener, 'class UserScriptListener::Throttle'))
    listener_parts.append(declaration(listener, 'struct UserScriptListener::ProfileData'))
    listener_parts += [part for part in (function(listener, 'UserScriptListener', name) for name in LISTENER_FUNCTIONS)
                       if part]
    loader_parts = re.findall(r'^const char k\w+\[\] =\s*"[^"]*";', loader, re.M)
    loader_parts.append(function(loader, 'UserScriptLoader', 'OnScriptsLoaded'))
    manager_parts = [part for part in (function(manager, 'UserScriptManager', name) for name in MANAGER_FUNCTIONS)
                     if part]
    listener_class = declaration(header, 'class UserScriptListener : public').replace(' private:', ' public:')
    return (HARNESS.replace('LISTENER_CLASS', listener_class)
            .replace('LISTENER_SOURCE', '\n\n'.join(listener_parts))
            .replace('LOADER_SOURCE', '\n\n'.join(loader_parts))
            .replace('MANAGER_SOURCE', '\n\n'.join(manager_parts))
            .replace('SCENARIOS', SCENARIOS))


def build(scratch, patched):
    root = scratch / ('patched' if patched else 'upstream') / 'src'
    prepare(root, patched)
    source = root.parent / 'harness.cc'
    source.write_text(program(root))
    binary = root.parent / 'harness'
    compiled = subprocess.run([COMPILER, '-std=c++20', '-w', '-o', str(binary), str(source)], capture_output=True,
                              text=True)
    if compiled.returncode:
        raise AssertionError(compiled.stderr)
    return binary


def outcome(binary, scenario):
    ran = subprocess.run([str(binary), scenario], capture_output=True, text=True, timeout=60)
    if ran.returncode:
        raise AssertionError(f'{scenario} exited {ran.returncode}: {ran.stderr}')
    return dict(field.split('=') for field in ran.stdout.split())


def added_lines(text):
    return [line[1:] for line in text.splitlines() if line.startswith('+') and not line.startswith('+++')]


class Structure(unittest.TestCase):
    def test_series_applies_it_on_every_platform_before_the_layers(self):
        lines = [raw.split() for raw in SERIES.read_text().splitlines()]
        names = [fields[1] for fields in lines if len(fields) >= 2]
        self.assertIn(['chromium', NAME], lines)
        self.assertLess(names.index(NAME), names.index('engine/chromium'))

    def test_windows_accepts_it(self):
        self.assertIn(NAME, WINDOWS_ACCEPTED.read_text().split())

    def test_its_additions_carry_no_comments(self):
        self.assertEqual([line for line in added_lines(PATCH.read_text()) if '//' in line or '/*' in line], [])

    def test_the_fixture_is_the_pinned_chromium(self):
        pinned = re.search(r'CHROMIUM_VERSION=(\S+)', ENV.read_text()).group(1)
        self.assertEqual((FIXTURE / 'CHROMIUM_VERSION').read_text().strip(), pinned,
                         'refresh engine/patches/build/tests/fixtures/user-script-listener from the pinned tag')


@unittest.skipUnless(COMPILER, 'requires a C++ compiler')
class Scenarios(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.scratch = tempfile.TemporaryDirectory()
        cls.patched = build(Path(cls.scratch.name), True)
        cls.upstream = build(Path(cls.scratch.name), False)

    @classmethod
    def tearDownClass(cls):
        cls.scratch.cleanup()

    def patched_run(self, scenario):
        result = outcome(self.patched, scenario)
        self.assertEqual(result.pop('checks'), '0')
        return result

    def test_a_ready_profile_resumes_its_navigation_and_ignores_other_schemes(self):
        self.assertEqual(self.patched_run('ready_resumes'), {'throttled': '1', 'before': '0', 'after': '1', 'file': '0'})

    def test_a_profile_never_waits_for_another_profiles_scripts(self):
        self.assertEqual(self.patched_run('other_profile_never_waits'), {'b_now': '1', 'b_after_a': '1'})
        self.assertEqual(outcome(self.upstream, 'other_profile_never_waits')['b_now'], '0')

    def test_a_ready_profile_resumes_only_its_own_navigations(self):
        self.assertEqual(self.patched_run('ready_profile_resumes_only_its_own'), {'a': '1', 'c_early': '0', 'c': '1'})

    def test_an_incognito_navigation_waits_for_its_original_profile(self):
        self.assertEqual(self.patched_run('incognito_waits_for_its_original'),
                         {'throttled': '1', 'before': '0', 'after': '1'})

    def test_a_profile_unloaded_mid_load_releases_every_navigation(self):
        self.assertEqual(self.patched_run('unloaded_profile_releases_everyone'),
                         {'own': '1', 'early': '1', 'late': '1', 'left': '0'})
        wedged = outcome(self.upstream, 'unloaded_profile_releases_everyone')
        self.assertEqual((wedged['early'], wedged['late'], wedged['left']), ('0', '0', '1'))

    def test_a_load_that_finishes_synchronously_never_traps_the_profile(self):
        self.assertEqual(self.patched_run('sync_load_never_traps'), {'committed': '1', 'pending': '0'})
        self.assertEqual(outcome(self.upstream, 'sync_load_never_traps')['pending'], '1')

    def test_a_lone_synchronous_load_signals_after_the_listener_sees_its_patterns(self):
        self.assertEqual(self.patched_run('sync_load_alone_signals_after_the_listener'),
                         {'throttled': '1', 'before': '0', 'after': '1', 'pending': '0'})
        self.assertEqual(outcome(self.upstream, 'sync_load_alone_signals_after_the_listener')['after'], '0')

    def test_an_extension_that_adds_no_scripts_still_signals(self):
        self.assertEqual(self.patched_run('no_load_still_signals'), {'throttled': '1', 'before': '0', 'after': '1'})
        self.assertEqual(outcome(self.upstream, 'no_load_still_signals')['after'], '0')

    def test_scripts_that_cannot_be_shared_still_answer_their_callbacks(self):
        self.assertEqual(self.patched_run('unshared_scripts_still_answer'), {'committed': '1', 'waiting': '0'})
        self.assertEqual(outcome(self.upstream, 'unshared_scripts_still_answer'),
                         {'committed': '0', 'waiting': '1', 'checks': '0'})

    def test_a_wait_that_never_ends_stops_after_ten_seconds_with_one_error(self):
        self.assertEqual(self.patched_run('deadline_bounds_any_wait'),
                         {'before': '0', 'logs_before': '0', 'at': '1', 'logs_at': '1', 'next_throttled': '0',
                          'logs_end': '1'})
        self.assertEqual(outcome(self.upstream, 'deadline_bounds_any_wait')['at'], '0')

    def test_the_mac_response_hook_still_waits_at_the_response_only(self):
        self.assertEqual(self.patched_run('waits_at_the_response'),
                         {'deferred_at': '1', 'committed': '1', 'start': '0', 'response': '0', 'resumes': '0'})

    def test_an_abandoned_navigation_leaves_nothing_behind(self):
        self.assertEqual(self.patched_run('abandoned_navigation'), {'next_throttled': '0', 'next': '1'})

    def test_a_navigation_started_while_resuming_waits_for_its_own_profile(self):
        self.assertEqual(self.patched_run('resume_starts_another_navigation'),
                         {'first': '1', 'spawned_throttled': '1', 'spawned_before': '0', 'spawned_after': '1'})


if __name__ == '__main__':
    unittest.main()
