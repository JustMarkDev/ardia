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
struct SequencedTaskRunner {
  static SequencedTaskRunner* GetCurrentDefault() {
    static SequencedTaskRunner runner;
    return &runner;
  }
  void PostTask(int, std::function<void()> task) { tasks.push_back(std::move(task)); }
  std::vector<std::function<void()>> tasks;
};
auto BindOnce(auto method, auto watch, auto id) { return std::bind_front(method, watch, id); }
}

namespace ardia {
std::vector<std::string> changes;
void Emit(std::string_view topic, int profile, base::DictValue payload) {
  assert(topic == "extensions.changed" && profile == 7);
  changes.push_back(*payload.FindString("id") + ":" + *payload.FindString("event"));
}
}

struct ActionWatch {
  int profile() { return 7; }
  ActionWatch* GetWeakPtr() { return this; }
  ActionWatch& weak_factory_ = *this;
  std::map<extensions::ExtensionId, std::string> pending_changes_;
  void InvalidateInstallNotice(const std::string&, const char*) {}
#include "callbacks.h"
};

int main() {
  using Reason = extensions::UnloadedExtensionReason;
  ActionWatch watch;
  extensions::Extension first{"a"}, second{"b"};
  auto flush = [](std::vector<std::string> expected) {
    auto& tasks = base::SequencedTaskRunner::GetCurrentDefault()->tasks;
    assert(ardia::changes.empty());
    for (auto& task : std::exchange(tasks, {})) task();
    assert(std::exchange(ardia::changes, {}) == expected);
  };
  watch.OnExtensionLoaded(nullptr, &first);
  watch.OnExtensionInstalled(nullptr, &first, false);
  watch.OnExtensionInstalled(nullptr, &second, false);
  flush({"a:installed", "b:installed"});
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
  flush({});
}
