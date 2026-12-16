// Copyright 2026 Ardia. Apache-2.0.

#include <set>
#include <string>
#include <utility>

#include "base/functional/bind.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/scoped_observation.h"
#include "base/task/sequenced_task_runner.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/profiles/profile.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/browser/extension_util.h"
#include "extensions/browser/permissions_manager.h"
#include "extensions/common/extension.h"
#include "extensions/common/manifest_handlers/permissions_parser.h"
#include "extensions/common/permissions/permission_set.h"
#include "extensions/common/permissions/permissions_data.h"
#include "extensions/common/url_pattern.h"

namespace ardia {
namespace {

using extensions::Extension;
using extensions::PermissionSet;

Profile* PrimaryProfile(const Call& call) {
  return call.profile() ? call.profile()->GetOriginalProfile() : nullptr;
}

bool ForPrivateSession(const Call& call) {
  return call.Bool("incognito") ||
         (call.profile() && call.profile()->IsOffTheRecord());
}

scoped_refptr<const Extension> EnabledExtension(Profile* profile,
                                                const std::string& id) {
  if (!profile || id.empty()) {
    return nullptr;
  }
  auto* registry = extensions::ExtensionRegistry::Get(profile);
  if (!registry) {
    return nullptr;
  }
  return base::WrapRefCounted(registry->enabled_extensions().GetByID(id));
}

std::set<std::string> Strings(const base::ListValue* list) {
  std::set<std::string> out;
  if (!list) {
    return out;
  }
  for (const base::Value& value : *list) {
    if (const std::string* text = value.GetIfString()) {
      out.insert(*text);
    }
  }
  return out;
}

base::ListValue ApiNames(const PermissionSet& set) {
  base::ListValue names;
  for (const std::string& name : set.GetAPIsAsStrings()) {
    names.Append(name);
  }
  for (const extensions::ManifestPermission* permission :
       set.manifest_permissions()) {
    names.Append(permission->name());
  }
  return names;
}

base::ListValue HostNames(const PermissionSet& set) {
  std::set<std::string> hosts;
  for (const URLPattern& pattern : set.explicit_hosts()) {
    hosts.insert(pattern.GetAsString());
  }
  for (const URLPattern& pattern : set.scriptable_hosts()) {
    hosts.insert(pattern.GetAsString());
  }
  base::ListValue list;
  for (const std::string& host : hosts) {
    list.Append(host);
  }
  return list;
}

base::DictValue GrantsOf(const Extension& extension) {
  const extensions::PermissionsData* data = extension.permissions_data();
  const PermissionSet& optional =
      extensions::PermissionsParser::GetOptionalPermissions(&extension);
  return base::DictValue()
      .Set("id", extension.id())
      .Set("apis", ApiNames(data->active_permissions()))
      .Set("hosts", HostNames(data->active_permissions()))
      .Set("withheld", HostNames(data->withheld_permissions()))
      .Set("optionalApis", ApiNames(optional))
      .Set("optionalHosts", HostNames(optional));
}

class GrantsWatch : public ProfileState,
                    public extensions::PermissionsManager::Observer {
 public:
  explicit GrantsWatch(Profile* profile) : ProfileState(profile) {
    if (auto* manager = extensions::PermissionsManager::Get(profile)) {
      observation_.Observe(manager);
    }
  }

  ~GrantsWatch() override { Release(); }

 private:
  void Release() override {
    observation_.Reset();
    weak_factory_.InvalidateWeakPtrs();
  }

  void OnExtensionPermissionsUpdated(
      const Extension& extension,
      const PermissionSet& permissions,
      extensions::PermissionsManager::UpdateReason reason) override {
    base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&GrantsWatch::Changed,
                                  weak_factory_.GetWeakPtr(), extension.id()));
  }

  void Changed(const extensions::ExtensionId& id) {
    scoped_refptr<const Extension> extension =
        EnabledExtension(profile(), id);
    if (!extension) {
      return;
    }
    Emit("extensions.grants", profile(), GrantsOf(*extension));
  }

  base::ScopedObservation<extensions::PermissionsManager,
                          extensions::PermissionsManager::Observer>
      observation_{this};
  base::WeakPtrFactory<GrantsWatch> weak_factory_{this};
};

}
}

AC_PROFILE_CALL(ac_extension_grants_get, ardia::OffTheRecord::kAllow) {
  ardia::Reply reply = call.TakeReply();
  Profile* profile = ardia::PrimaryProfile(call);
  ardia::StateFor<ardia::GrantsWatch>(profile);
  const bool for_private = ardia::ForPrivateSession(call);
  base::ListValue all;
  const base::ListValue* ids = call.args().FindList("ids");
  for (const std::string& id : ardia::Strings(ids)) {
    scoped_refptr<const extensions::Extension> extension =
        ardia::EnabledExtension(profile, id);
    if (extension &&
        (!for_private ||
         extensions::util::IsIncognitoEnabled(extension->id(), profile))) {
      all.Append(ardia::GrantsOf(*extension));
    }
  }
  reply.Send(base::DictValue().Set("grants", std::move(all)));
}
