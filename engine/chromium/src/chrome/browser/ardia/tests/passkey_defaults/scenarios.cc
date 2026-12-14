#include <cassert>
#include <cstdio>
#include <mutex>
#include <semaphore>
#include <thread>

#include "base/functional/callback.h"

using Reply = base::OnceCallback<void(bool)>;
using IsUVPlatformAuthenticatorAvailableCallback = Reply;

bool feature_enabled = true;
bool drive_available = false;
bool device_answer = true;
bool touch_id = false;
int dispatched = 0;
int now = 0;
std::thread worker;
std::binary_semaphore started{0};
std::binary_semaphore respond{0};
const auto ui = std::this_thread::get_id();
std::vector<base::OnceClosure> posted;

namespace base {
struct FeatureList {
  static bool IsEnabled(int) { return feature_enabled; }
};

using Lock = std::mutex;
using AutoLock = std::lock_guard<Lock>;

struct TimeTicks {
  static TimeTicks Now() { return {now}; }
  int operator-(TimeTicks other) const { return seconds - other.seconds; }
  int seconds = 0;
};

int Seconds(int seconds) {
  return seconds;
}

Reply BindPostTaskToCurrentDefault(Reply reply) {
  assert(std::this_thread::get_id() == ui);
  return [reply = std::move(reply)](bool answer) mutable {
    posted.push_back(BindOnce(std::move(reply), answer));
  };
}
}

struct BrowserContext {
  base::WeakPtrFactory<BrowserContext> factory{this};
  auto GetWeakPtr() { return factory.GetWeakPtr(); }
};

namespace device {
constexpr int kWebAuthnICloudKeychainUseDeviceConfiguredForPasskeys = 1;

namespace fido::icloud_keychain {
bool IsSupported() {
  return true;
}
struct Fake {
  bool IsConfiguredForPasskeys() { return false; }
};
Fake* fake = nullptr;
Fake*& GetTestInterface() {
  return fake;
}
}

namespace fido::mac {
struct AuthenticatorConfig {};
struct TouchIdAuthenticator {
  static void IsAvailable(AuthenticatorConfig, Reply reply) {
    std::move(reply).Run(touch_id);
  }
};
}
}

struct Client {
  Client* browser() { return this; }
  Client* GetWebAuthenticationDelegate() { return this; }
  std::optional<device::fido::mac::AuthenticatorConfig>
  GetTouchIdAuthenticatorConfig(BrowserContext* context) {
    assert(context && std::this_thread::get_id() == ui);
    return device::fido::mac::AuthenticatorConfig{};
  }
};

Client* GetContentClient() {
  static Client client;
  return &client;
}

void dispatch_async(void (*query)()) {
  assert(!worker.joinable());
  ++dispatched;
  worker = std::thread(query);
}

bool BackgroundAnswer() {
  assert(std::this_thread::get_id() != ui);
  started.release();
  respond.acquire();
  return device_answer;
}

void CompleteQuery() {
  respond.release();
  worker.join();
  for (auto& task : posted) {
    std::move(task).Run();
  }
  posted.clear();
}

#include "delegate.inc"

struct Host {
  bool restorable = true;
  Host& ns_window() { return *this; }
};

int main() {
  constexpr bool NO = false;
  Host window;
  Host* _host = &window;
#include "window.inc"
  assert(window.restorable == NO);
  void (*guards[])(Host&, bool&) = {
#include "guards.inc"
  };
  for (auto guard : guards) {
    bool pending = true;
    guard(window, pending);
    assert(!pending);
    Host restorable;
    pending = true;
    guard(restorable, pending);
    assert(pending);
  }

  BrowserContext context;
  std::vector<bool> replies;
  auto check = [&] {
    IsUVPlatformAuthenticatorAvailable(&context, [&](bool answer) {
      assert(std::this_thread::get_id() == ui);
      replies.push_back(answer);
    });
  };

  g_override = true;
  g_override_value = true;
  WarmICloudKeychainAnswerForPrefDefaults();
  assert(IsICloudKeychainConfiguredForPasskeys() && dispatched == 0);
  g_override = false;
  WarmICloudKeychainAnswerForPrefDefaults();
  started.acquire();
  assert(!IsICloudKeychainConfiguredForPasskeys());
  drive_available = true;
  assert(IsICloudKeychainConfiguredForPasskeys());
  check();
  check();
  assert(replies.empty() && dispatched == 1);
  CompleteQuery();
  assert((replies == std::vector<bool>{true, true}));

  now = 29;
  device_answer = false;
  drive_available = false;
  check();
  started.acquire();
  assert(replies.size() == 3 && replies.back());
  assert(IsICloudKeychainConfiguredForPasskeys() && dispatched == 2);
  now = 30;
  check();
  assert(replies.size() == 3 && dispatched == 2);
  CompleteQuery();
  assert(replies.size() == 4 && !replies.back());

  touch_id = true;
  check();
  started.acquire();
  assert(replies.size() == 5 && replies.back());
  drive_available = true;
  assert(!IsICloudKeychainConfiguredForPasskeys());
  CompleteQuery();

  now = 60;
  check();
  started.acquire();
  assert(replies.size() == 5 && dispatched == 4);
  context.factory.InvalidateWeakPtrs();
  CompleteQuery();
  assert(replies.size() == 6 && !replies.back());

  feature_enabled = false;
  check();
  assert(replies.size() == 7 && replies.back());
  assert(IsICloudKeychainConfiguredForPasskeys() && dispatched == 4);
  std::puts("passkey defaults passed");
}
