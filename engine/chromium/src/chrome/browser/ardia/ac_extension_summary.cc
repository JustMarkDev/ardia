#include "chrome/browser/ardia/ac_extension_summary.h"

#include <algorithm>
#include <optional>
#include <utility>

#include "base/functional/bind.h"
#include "base/functional/concurrent_callbacks.h"
#include "chrome/browser/extensions/api/side_panel/side_panel_service.h"
#include "chrome/browser/extensions/extension_management.h"
#include "chrome/browser/ui/toolbar/toolbar_actions_model.h"
#include "chrome/common/extensions/api/developer_private.h"
#include "extensions/browser/extension_action.h"
#include "extensions/browser/extension_action_manager.h"
#include "extensions/browser/extension_prefs.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/browser/extension_system.h"
#include "extensions/browser/extension_util.h"
#include "extensions/browser/icon_util.h"
#include "extensions/browser/image_loader.h"
#include "extensions/browser/management_policy.h"
#include "extensions/browser/ui_util.h"
#include "extensions/common/extension.h"
#include "extensions/common/manifest.h"
#include "extensions/common/manifest_handlers/icons_handler.h"
#include "extensions/common/manifest_handlers/options_page_info.h"
#include "ui/gfx/image/image.h"

namespace ardia {

ToolbarOrder PinnedActions(Profile* profile) {
  auto* toolbar = ToolbarActionsModel::Get(profile);
  if (toolbar && toolbar->actions_initialized()) {
    return toolbar->pinned_action_ids();
  }
  const auto& enabled =
      extensions::ExtensionRegistry::Get(profile)->enabled_extensions();
  ToolbarOrder order;
  for (const auto& id :
       extensions::ExtensionPrefs::Get(profile)->GetPinnedExtensions()) {
    if (enabled.Contains(id)) {
      order.push_back(id);
    }
  }
  return order;
}

void SetPin(base::DictValue& entry,
            const ToolbarOrder& order,
            const std::string& id) {
  auto pin = std::ranges::find(order, id);
  entry.Set("pinned", pin != order.end());
  if (pin != order.end()) {
    entry.Set("pinnedIndex", static_cast<int>(pin - order.begin()));
  }
}

namespace {

namespace developer = extensions::api::developer_private;
using extensions::Extension;

developer::Location Location(const Extension& extension,
                             extensions::ExtensionManagement* management) {
  using extensions::Manifest;
  if (Manifest::IsUBlockComponent(extension.id())) {
    return developer::Location::kHeliumComponent;
  }
  if (Manifest::IsUnpackedLocation(extension.location())) {
    return developer::Location::kUnpacked;
  }
  if (management->UpdatesFromWebstore(extension)) {
    if (extension.location() ==
        extensions::mojom::ManifestLocation::kInternal) {
      return developer::Location::kFromStore;
    }
    if (extension.was_installed_by_default() &&
        !extension.was_installed_by_oem()) {
      return developer::Location::kInstalledByDefault;
    }
    if (Manifest::IsExternalLocation(extension.location())) {
      return developer::Location::kThirdParty;
    }
  }
  return developer::Location::kUnknown;
}

void FinishIcon(base::OnceCallback<void(base::DictValue)> done,
                base::DictValue entry,
                const gfx::Image& icon) {
  entry.Set("icon",
            icon.IsEmpty() ? "" : extensions::GetIconUrlFromImage(icon).spec());
  std::move(done).Run(std::move(entry));
}

}

void ListExtensionSummary(Profile* profile, Reply reply) {
  auto* registry = extensions::ExtensionRegistry::Get(profile);
  auto* actions = extensions::ExtensionActionManager::Get(profile);
  auto* panels = extensions::SidePanelService::Get(profile);
  auto* policy = extensions::ExtensionSystem::Get(profile)->management_policy();
  auto* management =
      extensions::ExtensionManagementFactory::GetForBrowserContext(profile);
  const auto order = PinnedActions(profile);
  base::ConcurrentCallbacks<base::DictValue> rows;
  for (const auto& extension : registry->GenerateInstalledExtensionsSet()) {
    if (!extension->is_extension() ||
        !extensions::ui_util::ShouldDisplayInExtensionSettings(*extension)) {
      continue;
    }
    const auto& id = extension->id();
    const bool enabled = registry->enabled_extensions().Contains(id);
    auto* action = enabled ? actions->GetExtensionAction(*extension) : nullptr;
    const auto location = Location(*extension, management);
    base::DictValue entry;
    entry.Set("id", id);
    entry.Set("name", extension->name());
    entry.Set("version", extension->version().GetString());
    if (location == developer::Location::kUnpacked) {
      entry.Set("path", PathToUTF8(extension->path()));
    }
    entry.Set("location", developer::ToString(location));
    entry.Set("enabled", enabled);
    entry.Set("incognito", extensions::util::IsIncognitoEnabled(id, profile));
    entry.Set("mayModify",
              policy->UserMayModifySettings(extension.get(), nullptr));
    entry.Set(
        "optionsUrl",
        extensions::OptionsPageInfo::GetOptionsPage(extension.get()).spec());
    SetPin(entry, order, id);
    std::string panel;
    if (enabled && panels) {
      const auto options = panels->GetOptions(*extension, std::nullopt);
      if (options.path && options.enabled.value_or(false)) {
        panel = extension->GetResourceURL(*options.path).spec();
      }
    }
    entry.Set("sidePanel", std::move(panel));
    const int tab = extensions::ExtensionAction::kDefaultTabId;
    entry.Set("hasAction", action != nullptr);
    entry.Set("actionTitle", action ? action->GetTitle(tab) : "");
    gfx::Image icon = action ? action->GetExplicitlySetIcon(tab) : gfx::Image();
    entry.Set("actionIcon", icon.IsEmpty()
                                ? ""
                                : extensions::GetIconUrlFromImage(icon).spec());
    auto done = rows.CreateCallback();
    if (!icon.IsEmpty()) {
      FinishIcon(std::move(done), std::move(entry), gfx::Image());
      continue;
    }
    const auto* icons = action ? action->default_icon() : nullptr;
    if (!icons) {
      icons = &extensions::IconsInfo::GetIcons(extension.get());
    }
    constexpr int size = 40;
    std::string path = icons->Get(size, ExtensionIconSet::Match::kBigger);
    if (path.empty()) {
      path = icons->Get(size, ExtensionIconSet::Match::kSmaller);
    }
    if (path.empty()) {
      FinishIcon(std::move(done), std::move(entry),
                 action ? action->GetPlaceholderIconImage() : gfx::Image());
      continue;
    }
    extensions::ImageLoader::Get(profile)->LoadImageAsync(
        extension.get(), extension->GetResource(path), gfx::Size(size, size),
        base::BindOnce(&FinishIcon, std::move(done), std::move(entry)));
  }
  std::move(rows).Done(base::BindOnce(
      [](Reply reply, std::vector<base::DictValue> entries) {
        base::ListValue list;
        for (auto& entry : entries) {
          list.Append(std::move(entry));
        }
        reply.Send(base::DictValue().Set("extensions", std::move(list)));
      },
      std::move(reply)));
}

}
