#include "chrome/browser/ardia/ac_page_commands.h"

#include <string>
#include <utility>

#include "ardia/core/ac_host_visibility.h"
#include "base/functional/bind.h"
#include "base/location.h"
#include "base/memory/weak_ptr.h"
#include "base/task/sequenced_task_runner.h"
#include "chrome/app/chrome_command_ids.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/content_settings/host_content_settings_map_factory.h"
#include "chrome/browser/devtools/devtools_toggle_action.h"
#include "chrome/browser/devtools/devtools_window.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser_commands.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/tab_contents/core_tab_helper.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/common/content_restriction.h"
#include "chrome/common/pref_names.h"
#include "base/metrics/user_metrics.h"
#include "base/strings/utf_string_conversions.h"
#include "components/blocked_content/popup_blocker_tab_helper.h"
#include "components/content_settings/core/browser/host_content_settings_map.h"
#include "components/content_settings/core/common/content_settings.h"
#include "components/content_settings/core/common/content_settings_types.h"
#include "components/find_in_page/find_tab_helper.h"
#include "components/find_in_page/find_types.h"
#include "components/policy/core/common/policy_pref_names.h"
#include "components/prefs/pref_service.h"
#include "components/web_modal/web_contents_modal_dialog_manager.h"
#include "components/zoom/page_zoom.h"
#include "components/zoom/zoom_controller.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/visibility.h"
#include "content/public/browser/web_contents.h"
#include "content/public/common/page_zoom.h"
#include "content/public/common/url_utils.h"
#include "pdf/buildflags.h"
#include "printing/buildflags/buildflags.h"
#include "ui/base/window_open_disposition.h"
#include "url/gurl.h"
#if BUILDFLAG(ENABLE_PRINTING)
#include "chrome/browser/printing/print_view_manager_common.h"
#endif
#if BUILDFLAG(ENABLE_PDF)
#include "chrome/browser/pdf/pdf_extension_util.h"
#include "pdf/pdf_features.h"
#endif
#if BUILDFLAG(ENABLE_PRINT_PREVIEW)
#include "chrome/browser/printing/print_preview_dialog_controller.h"
#endif

namespace ardia {

void RefreshWebModalDialogs(content::WebContents* contents) {
  using web_modal::WebContentsModalDialogManager;
  auto* dialogs = WebContentsModalDialogManager::FromWebContents(contents);
  if (!dialogs || !dialogs->IsDialogActive()) {
    return;
  }
  base::SequencedTaskRunner::GetCurrentDefault()->PostNonNestableTask(
      FROM_HERE, base::BindOnce(
          [](base::WeakPtr<content::WebContents> page) {
            if (!page || ardiacore::ShownByHost(page.get()) == false) {
              return;
            }
            auto* manager =
                WebContentsModalDialogManager::FromWebContents(page.get());
            if (!manager || !manager->delegate() || !manager->IsDialogActive()) {
              return;
            }
            manager->UpdateDialogHost();
            if (page && ardiacore::ShownByHost(page.get()) == true &&
                page->GetVisibility() == content::Visibility::HIDDEN) {
              page->UpdateWebContentsVisibility(content::Visibility::VISIBLE);
            }
          },
          contents->GetWeakPtr()));
}

std::optional<bool> RunPageCommand(content::WebContents* contents,
                                   int command_id) {
  if (!contents) {
    return false;
  }
  Profile* profile = Profile::FromBrowserContext(contents->GetBrowserContext());
  PrefService* prefs = profile->GetPrefs();
  CoreTabHelper* core = CoreTabHelper::FromWebContents(contents);
  const int restrictions = core ? core->content_restrictions() : 0;
  switch (command_id) {
    case IDC_VIEW_SOURCE:
      if (!contents->GetController().CanViewSource() ||
          !DevToolsWindow::AllowDevToolsFor(profile, contents)) {
        return false;
      }
      contents->GetPrimaryMainFrame()->ViewSource();
      return true;
#if BUILDFLAG(ENABLE_PRINTING)
    case IDC_PRINT:
    case IDC_BASIC_PRINT: {
      auto* dialogs =
          web_modal::WebContentsModalDialogManager::FromWebContents(contents);
      const bool can_print = prefs->GetBoolean(prefs::kPrintingEnabled) &&
                             !contents->IsCrashed() &&
                             !(dialogs && dialogs->IsDialogActive()) &&
                             !(restrictions & CONTENT_RESTRICTION_PRINT);
      bool preview = false;
#if BUILDFLAG(ENABLE_PRINT_PREVIEW)
      auto* previews = printing::PrintPreviewDialogController::GetInstance();
      preview = previews &&
                (previews->GetPrintPreviewForContents(contents) ||
                 previews->is_creating_print_preview_dialog());
#endif
      if (!can_print && !(command_id == IDC_BASIC_PRINT && preview &&
                          prefs->GetBoolean(prefs::kPrintingEnabled))) {
        return false;
      }
      if (command_id == IDC_PRINT) {
        printing::StartPrint(contents,
                             prefs->GetBoolean(prefs::kPrintPreviewDisabled),
                             false);
      } else {
        printing::StartBasicPrint(contents);
      }
      return true;
    }
#endif
    case IDC_SAVE_PAGE: {
      PrefService* local_state = g_browser_process->local_state();
      content::NavigationEntry* entry =
          contents->GetController().GetLastCommittedEntry();
      if ((local_state &&
           !local_state->GetBoolean(prefs::kAllowFileSelectionDialogs)) ||
          static_cast<policy::DownloadRestriction>(
              prefs->GetInteger(policy::policy_prefs::kDownloadRestrictions)) ==
              policy::DownloadRestriction::ALL_FILES ||
          (restrictions & CONTENT_RESTRICTION_SAVE) ||
          (entry && !content::IsSavableURL(entry->GetURL()))) {
        return false;
      }
      base::RecordAction(base::UserMetricsAction("SavePage"));
#if BUILDFLAG(ENABLE_PDF)
      if (contents->GetContentsMimeType() == "application/pdf" &&
          chrome_pdf::features::IsOopifPdfEnabled() &&
          pdf_extension_util::MaybeDispatchSaveEvent(
              contents->GetPrimaryMainFrame())) {
        return true;
      }
#endif
      contents->OnSavePage();
      return true;
    }
    case IDC_DEV_TOOLS_CONSOLE:
    case IDC_DEV_TOOLS_INSPECT:
      DevToolsWindow::OpenDevToolsWindow(
          contents,
          command_id == IDC_DEV_TOOLS_CONSOLE
              ? DevToolsToggleAction::ShowConsolePanel()
              : DevToolsToggleAction::Inspect(),
          DevToolsOpenedByAction::kMainMenuOrMainShortcut);
      return true;
    case IDC_DEV_TOOLS_TOGGLE: {
      DevToolsWindow* tools =
          DevToolsWindow::GetInstanceForInspectedWebContents(contents);
      if (tools && tools->IsDocked()) {
        if (content::WebContents* docked =
                DevToolsWindow::GetInTabWebContents(contents, nullptr)) {
          docked->DispatchBeforeUnload(false);
        }
      } else {
        DevToolsWindow::OpenDevToolsWindow(
            contents, DevToolsToggleAction::Show(),
            DevToolsOpenedByAction::kMainMenuOrMainShortcut);
      }
      return true;
    }
    default:
      return std::nullopt;
  }
}

bool ExecuteChromeCommand(content::WebContents* contents, int command_id) {
  BrowserWindowInterface* browser =
      GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(contents);
  if (!browser) {
    return false;
  }
  TabStripModel* model = browser->GetTabStripModel();
  const int index = model->GetIndexOfWebContents(contents);
  const int active = model->active_index();
  if (index == TabStripModel::kNoTab) {
    return false;
  }
  if (index == active) {
    return chrome::ExecuteCommand(browser, command_id);
  }
  if (std::optional<bool> ran = RunPageCommand(contents, command_id)) {
    return *ran;
  }
  if (command_id == IDC_CARET_BROWSING_TOGGLE) {
    return chrome::ExecuteCommand(browser, command_id);
  }
  return false;
}

bool ExecuteChromeCommand(BrowserWindowInterface* browser, int command_id) {
  return browser && chrome::ExecuteCommand(browser, command_id);
}

void ShowDevTools(content::WebContents* contents, std::string_view panel) {
  if (!contents) {
    return;
  }
  const int command_id = panel == "console"   ? IDC_DEV_TOOLS_CONSOLE
                        : panel == "inspect" ? IDC_DEV_TOOLS_INSPECT
                        : panel == "toggle"  ? IDC_DEV_TOOLS_TOGGLE
                                              : 0;
  if (command_id && ExecuteChromeCommand(contents, command_id)) {
    return;
  }
  DevToolsWindow::OpenDevToolsWindow(contents, DevToolsToggleAction::Show(),
                                     DevToolsOpenedByAction::kUnknown);
}

void CloseDevTools(content::WebContents* contents) {
  if (!contents) {
    return;
  }
  if (content::WebContents* devtools =
          DevToolsWindow::GetInTabWebContents(contents, nullptr)) {
    devtools->ClosePage();
  }
}

void FindInPage(content::WebContents* contents,
                std::string_view text,
                bool forward) {
  if (!contents) {
    return;
  }
  if (auto* helper = find_in_page::FindTabHelper::FromWebContents(contents)) {
    helper->StartFinding(base::UTF8ToUTF16(text), forward, false, true);
  }
}

void StopFindingInPage(content::WebContents* contents, bool clear_selection) {
  if (!contents) {
    return;
  }
  if (auto* helper = find_in_page::FindTabHelper::FromWebContents(contents)) {
    helper->StopFinding(clear_selection ? find_in_page::SelectionAction::kClear
                                        : find_in_page::SelectionAction::kKeep);
  }
}

void ZoomStepInPage(content::WebContents* contents, int direction) {
  if (!contents) {
    return;
  }
  zoom::PageZoom::Zoom(contents, direction > 0   ? content::PAGE_ZOOM_IN
                                 : direction < 0 ? content::PAGE_ZOOM_OUT
                                                 : content::PAGE_ZOOM_RESET);
}

void SetZoomInPage(content::WebContents* contents, double level) {
  if (!contents) {
    return;
  }
  if (auto* zoom = zoom::ZoomController::FromWebContents(contents)) {
    zoom->SetZoomLevel(level);
  }
}

bool OpenBlockedPopup(content::WebContents* contents,
                      int index,
                      bool always,
                      PopupOpenHook before_show) {
  if (!contents) {
    return false;
  }
  auto* popups =
      blocked_content::PopupBlockerTabHelper::FromWebContents(contents);
  if (!popups || !popups->GetBlockedPopupRequests().contains(index)) {
    return false;
  }
  if (always) {
    HostContentSettingsMapFactory::GetForProfile(contents->GetBrowserContext())
        ->SetContentSettingDefaultScope(contents->GetLastCommittedURL(), GURL(),
                                        ContentSettingsType::POPUPS,
                                        CONTENT_SETTING_ALLOW);
  }
  base::OnceClosure show = base::BindOnce(
      [](blocked_content::PopupBlockerTabHelper* helper, int popup_id) {
        helper->ShowBlockedPopup(popup_id,
                                 WindowOpenDisposition::kNewForegroundTab);
      },
      base::Unretained(popups), index);
  if (before_show) {
    std::move(before_show).Run(std::move(show));
  } else {
    std::move(show).Run();
  }
  return true;
}

}
