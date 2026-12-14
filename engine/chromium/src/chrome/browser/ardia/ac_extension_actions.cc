// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_engine.h"

#include <map>
#include <string>
#include <string_view>
#include <utility>

#include "base/functional/bind.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/scoped_observation.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "chrome/browser/extensions/api/side_panel/side_panel_service.h"
#include "chrome/browser/extensions/extension_action_dispatcher.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/toolbar/toolbar_actions_model.h"
#include "extensions/browser/extension_action.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/browser/extension_registry_observer.h"
#include "extensions/browser/unloaded_extension_reason.h"
#include "extensions/common/extension.h"

namespace ardia {
namespace {

class ActionWatch : public ProfileState,
                    public extensions::ExtensionActionDispatcher::Observer,
                    public extensions::SidePanelService::Observer,
                    public extensions::ExtensionRegistryObserver,
                    public ToolbarActionsModel::Observer {
 public:
  explicit ActionWatch(Profile* profile)
      : ProfileState(profile),
        dispatcher_(extensions::ExtensionActionDispatcher::Get(profile)),
        side_panels_(extensions::SidePanelService::Get(profile)) {
    if (dispatcher_) {
      dispatcher_->AddObserver(this);
    }
    if (side_panels_) {
      side_panels_->AddObserver(this);
    }
    if (auto* registry = extensions::ExtensionRegistry::Get(profile)) {
      registry_observation_.Observe(registry);
    }
    if (auto* toolbar = ToolbarActionsModel::Get(profile)) {
      toolbar_observation_.Observe(toolbar);
    }
  }

  ~ActionWatch() override { Release(); }

 private:
  void Release() override {
    if (dispatcher_) {
      dispatcher_->RemoveObserver(this);
      dispatcher_ = nullptr;
    }
    if (side_panels_) {
      side_panels_->RemoveObserver(this);
      side_panels_ = nullptr;
    }
    registry_observation_.Reset();
    toolbar_observation_.Reset();
    registry_timer_.Stop();
    pending_changes_.clear();
    weak_factory_.InvalidateWeakPtrs();
  }

  void OnExtensionActionUpdated(
      extensions::ExtensionAction* extension_action,
      content::WebContents* web_contents,
      content::BrowserContext* browser_context) override {
    if (!extension_action) {
      return;
    }
    Changed(extension_action->extension_id(), "action");
  }

  void OnShuttingDown() override {
    if (dispatcher_) {
      dispatcher_->RemoveObserver(this);
      dispatcher_ = nullptr;
    }
  }

  void OnPanelOptionsChanged(
      const extensions::ExtensionId& extension_id,
      const extensions::api::side_panel::PanelOptions& updated_options)
      override {
    Changed(extension_id, "sidePanel");
  }

  void OnSidePanelServiceShutdown() override {
    if (side_panels_) {
      side_panels_->RemoveObserver(this);
      side_panels_ = nullptr;
    }
  }

  void OnExtensionInstalled(content::BrowserContext*,
                            const extensions::Extension* extension,
                            bool is_update) override {
    RegistryChanged(extension->id(), is_update ? "updated" : "installed");
  }

  void OnExtensionLoaded(content::BrowserContext*,
                         const extensions::Extension* extension) override {
    RegistryChanged(extension->id(), "loaded");
  }

  void OnExtensionUnloaded(content::BrowserContext*,
                           const extensions::Extension* extension,
                           extensions::UnloadedExtensionReason reason) override {
    if (reason != extensions::UnloadedExtensionReason::PROFILE_SHUTDOWN) {
      const bool updating =
          reason == extensions::UnloadedExtensionReason::UPDATE;
      InvalidateInstallNotice(extension->id(), updating ? "update" : "unload");
      RegistryChanged(extension->id(), "unloaded");
    }
  }

  void OnExtensionUninstalled(content::BrowserContext*,
                              const extensions::Extension* extension,
                              extensions::UninstallReason) override {
    InvalidateInstallNotice(extension->id(), "uninstall");
    RegistryChanged(extension->id(), "uninstalled");
  }

  void OnShutdown(extensions::ExtensionRegistry* registry) override {
    registry_observation_.Reset();
  }

  void OnToolbarModelInitialized() override { Changed({}, "registry"); }

  void OnToolbarPinnedActionsChanged() override { Changed({}, "registry"); }

  void OnToolbarActionAdded(const ToolbarActionsModel::ActionId&) override {}
  void OnToolbarActionRemoved(const ToolbarActionsModel::ActionId&) override {}
  void OnToolbarActionUpdated(const ToolbarActionsModel::ActionId&) override {}

  void OnToolbarActionsModelShutdown() override {
    toolbar_observation_.Reset();
  }

  void InvalidateInstallNotice(const extensions::ExtensionId& extension_id,
                               const char* reason) {
    ardia::Emit("extensionInstallInvalidated", profile(),
                base::DictValue().Set("id", extension_id).Set("reason", reason));
  }

  void RegistryChanged(const extensions::ExtensionId& id, const char* event) {
    auto [change, inserted] = pending_changes_.try_emplace(id, event);
    if (!inserted && !(std::string_view(event) == "loaded" &&
                       (change->second == "installed" || change->second == "updated"))) {
      change->second = event;
    }
    if (!registry_timer_.IsRunning()) {
      registry_timer_.Start(FROM_HERE, base::Milliseconds(50),
                            base::BindOnce(&ActionWatch::EmitRegistryChange,
                                           weak_factory_.GetWeakPtr()));
    }
  }

  void EmitRegistryChange() {
    base::DictValue payload;
    base::ListValue changes;
    if (pending_changes_.size() == 1) {
      const auto& [id, event] = *pending_changes_.begin();
      payload.Set("id", id);
      payload.Set("event", event);
    }
    for (const auto& [id, event] : pending_changes_) {
      changes.Append(base::Value(base::DictValue().Set("id", id).Set("event", event)));
    }
    pending_changes_.clear();
    payload.Set("changes", base::Value(std::move(changes)));
    ardia::Emit("extensions.changed", profile(), std::move(payload));
  }

  void Changed(const extensions::ExtensionId& extension_id, const char* kind) {
    base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&ActionWatch::Emit, weak_factory_.GetWeakPtr(),
                                  extension_id, std::string(kind)));
  }

  void Emit(const extensions::ExtensionId& extension_id,
            const std::string& kind) {
    ardia::Emit("extensions.action", profile(),
                base::DictValue().Set("id", extension_id).Set("kind", kind));
  }

  base::OneShotTimer registry_timer_;
  std::map<extensions::ExtensionId, std::string> pending_changes_;
  raw_ptr<extensions::ExtensionActionDispatcher> dispatcher_;
  raw_ptr<extensions::SidePanelService> side_panels_;
  base::ScopedObservation<extensions::ExtensionRegistry,
                          extensions::ExtensionRegistryObserver>
      registry_observation_{this};
  base::ScopedObservation<ToolbarActionsModel, ToolbarActionsModel::Observer>
      toolbar_observation_{this};
  base::WeakPtrFactory<ActionWatch> weak_factory_{this};
};

}

void WatchExtensionActions(Profile* profile) {
  StateFor<ActionWatch>(profile);
}

}

AC_PROFILE_CALL(ac_extensions_watch_actions) {
  ardia::WatchExtensionActions(call.profile());
  call.TakeReply().Ok();
}
