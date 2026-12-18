#ifndef CHROME_BROWSER_ARDIA_AC_PAGE_COMMANDS_H_
#define CHROME_BROWSER_ARDIA_AC_PAGE_COMMANDS_H_

#include <optional>
#include <string_view>

#include "base/functional/callback.h"

class BrowserWindowInterface;

namespace content {
class WebContents;
}

namespace ardia {

void RefreshWebModalDialogs(content::WebContents* contents);
std::optional<bool> RunPageCommand(content::WebContents* contents,
                                   int command_id);
bool ExecuteChromeCommand(BrowserWindowInterface* browser, int command_id);
bool ExecuteChromeCommand(content::WebContents* contents, int command_id);
void ShowDevTools(content::WebContents* contents, std::string_view panel);
void CloseDevTools(content::WebContents* contents);
void FindInPage(content::WebContents* contents,
                std::string_view text,
                bool forward);
void StopFindingInPage(content::WebContents* contents, bool clear_selection);
void ZoomStepInPage(content::WebContents* contents, int direction);
void SetZoomInPage(content::WebContents* contents, double level);
using PopupOpenHook = base::OnceCallback<void(base::OnceClosure)>;
bool OpenBlockedPopup(content::WebContents* contents,
                      int index,
                      bool always,
                      PopupOpenHook before_show = {});

}

#endif
