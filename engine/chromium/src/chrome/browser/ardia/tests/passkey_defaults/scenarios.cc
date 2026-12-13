#include <atomic>
#include <cassert>
#include <cstdio>
#include <semaphore>
#include <thread>

bool feature_enabled = true;
bool drive_available = false;
bool device_answer = true;
int live_queries = 0;
int dispatched = 0;
std::thread worker;
std::binary_semaphore started{0};
std::binary_semaphore respond{0};

namespace base {
struct FeatureList {
  static bool IsEnabled(int) { return feature_enabled; }
};

using Closure = void (*)();
Closure BindOnce(Closure closure) {
  return closure;
}

struct ScopedClosureRunner {
  Closure done;
  ~ScopedClosureRunner() { done(); }
};
}

namespace device {
constexpr int kWebAuthnICloudKeychainUseDeviceConfiguredForPasskeys = 1;
namespace fido::icloud_keychain {
bool IsConfiguredForPasskeys() {
  ++live_queries;
  return device_answer;
}
}
}

void dispatch_async(base::Closure query) {
  assert(!worker.joinable());
  ++dispatched;
  worker = std::thread(query);
}

bool BackgroundAnswer() {
  started.release();
  respond.acquire();
  return device_answer;
}

void CompleteQuery() {
  respond.release();
  worker.join();
}

#include "delegate.inc"

struct Override : ScopedICloudKeychainOverride {
  explicit Override(bool answer) {
    g_override = true;
    g_override_value = answer;
  }
  ~Override() override { g_override = false; }
};

bool PrefDefault() {
  ScopedICloudKeychainAnswerForPrefDefaults scope;
  return IsICloudKeychainConfiguredForPasskeys();
}

int main() {
  {
    Override override(true);
    WarmICloudKeychainAnswerForPrefDefaults();
    assert(PrefDefault());
    assert(dispatched == 0);
  }
  WarmICloudKeychainAnswerForPrefDefaults();
  assert(dispatched == 1);
  started.acquire();
  {
    ScopedICloudKeychainAnswerForPrefDefaults outer;
    assert(!PrefDefault());
    drive_available = true;
    WarmICloudKeychainAnswerForPrefDefaults();
    assert(IsICloudKeychainConfiguredForPasskeys());
    assert(dispatched == 1 && live_queries == 0);
  }
  CompleteQuery();

  drive_available = false;
  device_answer = false;
  assert(PrefDefault());
  assert(dispatched == 2);
  started.acquire();
  assert(PrefDefault());
  CompleteQuery();

  drive_available = true;
  assert(!PrefDefault());
  assert(dispatched == 3);
  started.acquire();
  CompleteQuery();

  device_answer = true;
  assert(IsICloudKeychainConfiguredForPasskeys());
  assert(live_queries == 1 && dispatched == 3);
  drive_available = false;
  feature_enabled = false;
  assert(!PrefDefault());
  assert(!IsICloudKeychainConfiguredForPasskeys());
  {
    Override override(true);
    assert(PrefDefault());
    assert(IsICloudKeychainConfiguredForPasskeys());
  }
  assert(dispatched == 3 && live_queries == 1);

  feature_enabled = true;
  device_answer = false;
  assert(PrefDefault());
  assert(dispatched == 4 && live_queries == 1);
  started.acquire();
  CompleteQuery();
  std::puts("passkey defaults passed");
}
