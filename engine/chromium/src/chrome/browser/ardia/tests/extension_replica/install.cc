// Copyright 2026 Ardia. Apache-2.0.

#include <cassert>
#include <cstdio>
#include <map>
#include <optional>
#include <set>
#include <string>
#include <vector>

#include "base/values.h"

namespace base {
struct Version {};
}

enum Pref { kSyncDesired, kSyncApproval };

struct Profile;

namespace extensions {
struct ExtensionUpdater {
  static ExtensionUpdater* Get(Profile* p);
  bool enabled() const { return active; }
  bool HasFullCheckInProgress() const { return !scans.empty(); }
  void CheckSoon() {
    assert(active);
    if (!posted) {
      posted = true;
      ++posts;
    }
  }
  void RunPostedCheck(const Profile& p);

  bool active = true;
  bool posted = false;
  int posts = 0;
  std::vector<std::set<std::string>> scans;
};

struct ExtensionService {
  ExtensionUpdater* updater = nullptr;
  void CheckForUpdatesSoon() {
    if (updater && updater->enabled() && !updater->HasFullCheckInProgress()) {
      updater->CheckSoon();
    }
  }
};
}

struct Profile {
  static Profile* Get(Profile* p) { return p; }
  extensions::ExtensionService service;
  extensions::ExtensionService* extension_service() { return &service; }
  std::set<std::string> pending;
  std::set<std::string> disabled;
  std::set<std::string> incognito;
  std::map<std::string, base::Value> desired;
  bool blocked = false;

  bool BlocklistedByDefault() const { return blocked; }
  bool IsIdPending(const std::string& id) const { return pending.contains(id); }
  bool AddFromSync(const std::string& id, int, base::Version, bool (*)(), bool) {
    assert(!IsIdPending(id));
    return id != "refused" && pending.insert(id).second;
  }
  void AddDisableReason(const std::string& id, int) { disabled.insert(id); }
  void RemoveDisableReason(const std::string& id, int) { disabled.erase(id); }
  const base::DictValue* ReadPrefAsDict(const std::string& id, Pref key) {
    return key == kSyncDesired && desired.contains(id)
               ? desired.at(id).GetIfDict()
               : nullptr;
  }
  void UpdateExtensionPref(const std::string& id, Pref key,
                           std::optional<base::Value> value) {
    assert(key == kSyncDesired);
    if (value) {
      desired[id] = std::move(*value);
    } else {
      desired.erase(id);
    }
  }
};

namespace extensions {
struct ExtensionManagementFactory {
  static Profile* GetForBrowserContext(Profile* p) { return p; }
};

using PendingExtensionManager = Profile;
using ExtensionSystem = Profile;

ExtensionUpdater* ExtensionUpdater::Get(Profile* p) {
  return p->service.updater;
}

void ExtensionUpdater::RunPostedCheck(const Profile& p) {
  assert(posted);
  posted = false;
  scans.push_back(p.pending);
}

namespace util {
void SetIsIncognitoEnabled(const std::string& id, Profile* p, bool enabled) {
  if (enabled) {
    p->incognito.insert(id);
  } else {
    p->incognito.erase(id);
  }
}
}
}

namespace extension_urls {
int GetWebstoreUpdateUrl() { return 0; }
}
namespace reason {
constexpr int DISABLE_USER_ACTION = 1;
}

bool AllowSyncInstall() { return true; }
void SetPinned(Profile*, const std::string&, bool) {}
bool PendingFromSync(Profile* p, const std::string& id) {
  return id != "external" && p->IsIdPending(id);
}

struct ExtensionSync {
  Profile p;
  Profile* profile() { return &p; }
  Profile* Prefs() { return &p; }
  void PresetPrefs(const std::string& id, const base::DictValue& record);
  base::DictValue Install(const std::string& id, const base::DictValue& record);
};

#include "install.inc"

int main() {
  ExtensionSync sync;
  Profile& p = sync.p;
  extensions::ExtensionUpdater updater;
  p.service.updater = &updater;
  auto install = [&](const std::string& id, const std::string& expected) {
    p.incognito.insert(id);
    auto result =
        sync.Install(id, base::DictValue().Set("on", true).Set("inc", true));
    assert(*result.FindString("state") == expected);
    if (PendingFromSync(&p, id)) {
      assert(p.disabled.contains(id) && !p.incognito.contains(id));
      const auto* record = p.desired.at(id).GetDict().FindDict("record");
      assert(record && record->FindBool("on") == false &&
             record->FindBool("inc") == false);
    }
  };

  updater.scans.push_back(p.pending);
  install("first", "queued");
  install("second", "queued");
  assert(updater.scans.front().empty() && updater.posts == 1);
  updater.RunPostedCheck(p);
  assert(updater.scans.size() == 2 && updater.scans.back() == p.pending);
  assert(p.pending.contains("first") && p.pending.contains("second"));
  p.disabled.erase("first");
  install("first", "pending");
  assert(updater.posts == 2);
  updater.RunPostedCheck(p);

  p.pending.insert("external");
  install("external", "pending");
  install("refused", "refused");
  p.blocked = true;
  install("blocked", "blocked");
  assert(updater.posts == 2 && p.desired.size() == 2);
  p.blocked = false;
  updater.active = false;
  install("disabled", "queued");
  install("disabled", "pending");
  p.service.updater = nullptr;
  install("missing", "queued");
  install("missing", "pending");
  assert(updater.posts == 2);
  std::puts("extension sync installs passed");
}
