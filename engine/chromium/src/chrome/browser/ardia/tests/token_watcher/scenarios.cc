#include <algorithm>
#include <atomic>
#include <cassert>
#include <cstdio>
#include <functional>
#include <mutex>
#include <semaphore>
#include <string>
#include <thread>
#include <vector>

const std::string kSecureEnclave = "com.apple.setoken";

struct Watcher {
  std::mutex lock;
  std::vector<std::string> tokens{kSecureEnclave};

  std::vector<std::string> TokenIDs() {
    std::lock_guard<std::mutex> guard(lock);
    return tokens;
  }

  void Insert(const std::string& token) {
    std::lock_guard<std::mutex> guard(lock);
    tokens.push_back(token);
  }
};

std::atomic<int> created{0};
std::atomic<bool> creating_on_ui{false};
std::thread::id ui_thread;
std::binary_semaphore creation_may_finish{1};
std::vector<std::thread> utility_threads;

Watcher* NewWatcher() {
  if (std::this_thread::get_id() == ui_thread) {
    creating_on_ui = true;
  }
  creation_may_finish.acquire();
  creation_may_finish.release();
  ++created;
  return new Watcher();
}

void Utility(std::function<void()> work) {
  utility_threads.emplace_back(std::move(work));
}

void JoinUtility() {
  for (auto& thread : utility_threads) {
    thread.join();
  }
  utility_threads.clear();
}

namespace crypto::apple {

class KeychainV2 {
 public:
  static void WarmTokenWatcher();
  std::vector<std::string> GetTokenIDs();
};

#include "watcher.inc"

}

using crypto::apple::KeychainV2;

bool HasSecureEnclave(const std::vector<std::string>& tokens) {
  return std::find(tokens.begin(), tokens.end(), kSecureEnclave) != tokens.end();
}

void WarmIsAsynchronousAndEveryReaderSharesItsWatcher() {
  ui_thread = std::this_thread::get_id();
  creation_may_finish.acquire();
  KeychainV2::WarmTokenWatcher();
  KeychainV2 keychain;
  std::vector<std::thread> readers;
  std::atomic<int> answered{0};
  for (int reader = 0; reader < 8; ++reader) {
    readers.emplace_back([&] {
      for (int call = 0; call < 200; ++call) {
        if (HasSecureEnclave(keychain.GetTokenIDs())) {
          ++answered;
        }
      }
    });
  }
  assert(created == 0);
  creation_may_finish.release();
  for (auto& reader : readers) {
    reader.join();
  }
  JoinUtility();
  assert(answered == 8 * 200);
  assert(created == 1);
}

void ColdProfilesNeverMakeAnotherWatcherOnTheUiThread() {
  KeychainV2 keychain;
  for (int profile = 0; profile < 125; ++profile) {
    assert(HasSecureEnclave(keychain.GetTokenIDs()));
  }
  assert(created == 1);
  assert(!creating_on_ui);
}

void TheSharedWatcherStillSeesTokensComeAndGo() {
  KeychainV2 keychain;
  crypto::apple::SharedTokenWatcher()->Insert("com.example.smartcard");
  const auto tokens = keychain.GetTokenIDs();
  assert(std::find(tokens.begin(), tokens.end(), "com.example.smartcard") != tokens.end());
  assert(created == 1);
}

int main() {
  WarmIsAsynchronousAndEveryReaderSharesItsWatcher();
  ColdProfilesNeverMakeAnotherWatcherOnTheUiThread();
  TheSharedWatcherStillSeesTokensComeAndGo();
  std::puts("token watcher passed");
  return 0;
}
