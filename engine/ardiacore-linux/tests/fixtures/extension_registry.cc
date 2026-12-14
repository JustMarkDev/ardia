#include <cassert>
#include <functional>

#include "base/values.h"

namespace content {
struct BrowserContext {};
}

namespace extensions {
using ExtensionId = std::string;
struct Extension {
  ExtensionId key;
  const ExtensionId& id() const { return key; }
};
enum class UnloadedExtensionReason { DISABLE, UPDATE, PROFILE_SHUTDOWN };
enum class UninstallReason { USER };
}

constexpr int FROM_HERE = 0;
namespace base {
int Milliseconds(int ms) { return ms; }
struct OneShotTimer {
  bool IsRunning() const { return !!task; }
  void Start(int, int ms, std::function<void()> callback) {
    assert(!IsRunning() && ms == 50);
    task = std::move(callback);
  }
  void Fire() { std::exchange(task, {})(); }
  std::function<void()> task;
};
auto BindOnce(auto method, auto watch) { return std::bind_front(method, watch); }
}

namespace ardia {
std::map<int, std::vector<std::string>> batches;
void Emit(std::string_view topic, int profile, base::DictValue payload) {
  assert(topic == "extensions.changed" && !batches.contains(profile));
  const auto& changes = payload.Find("changes")->GetList();
  if (changes.size() == 1) {
    assert(*payload.FindString("id") == *changes[0].GetDict().FindString("id"));
    assert(*payload.FindString("event") == *changes[0].GetDict().FindString("event"));
  }
  for (const auto& change : changes) {
    const auto& row = change.GetDict();
    batches[profile].push_back(*row.FindString("id") + ":" + *row.FindString("event"));
  }
}
}

struct ActionWatch {
  explicit ActionWatch(int key) : key(key) {}
  int key;
  int profile() { return key; }
  ActionWatch* GetWeakPtr() { return this; }
  ActionWatch& weak_factory_ = *this;
  base::OneShotTimer registry_timer_;
  std::map<extensions::ExtensionId, std::string> pending_changes_;
  void InvalidateInstallNotice(const std::string&, const char*) {}
#include "callbacks.h"
};

int main() {
  using Reason = extensions::UnloadedExtensionReason;
  ActionWatch watch(7), other(8);
  extensions::Extension first{"a"}, second{"b"};
  auto flush = [&](std::vector<std::string> expected) {
    assert(ardia::batches.empty());
    watch.registry_timer_.Fire();
    assert(ardia::batches.extract(7).mapped() == expected);
  };
  watch.OnExtensionLoaded(nullptr, &first);
  watch.OnExtensionInstalled(nullptr, &first, false);
  watch.OnExtensionInstalled(nullptr, &second, false);
  watch.OnExtensionLoaded(nullptr, &second);
  other.OnExtensionLoaded(nullptr, &first);
  flush({"a:installed", "b:installed"});
  other.registry_timer_.Fire();
  assert(ardia::batches.extract(8).mapped() == std::vector<std::string>{"a:loaded"});
  watch.OnExtensionUnloaded(nullptr, &first, Reason::DISABLE);
  flush({"a:unloaded"});
  watch.OnExtensionLoaded(nullptr, &first);
  flush({"a:loaded"});
  watch.OnExtensionUnloaded(nullptr, &first, Reason::UPDATE);
  watch.OnExtensionLoaded(nullptr, &first);
  watch.OnExtensionInstalled(nullptr, &first, true);
  flush({"a:updated"});
  watch.OnExtensionUninstalled(nullptr, &second, extensions::UninstallReason::USER);
  flush({"b:uninstalled"});
  watch.OnExtensionUnloaded(nullptr, &first, Reason::PROFILE_SHUTDOWN);
  assert(!watch.registry_timer_.IsRunning());
}
