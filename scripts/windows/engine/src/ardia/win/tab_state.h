#ifndef ARDIA_WIN_TAB_STATE_H_
#define ARDIA_WIN_TAB_STATE_H_

#include <string>

#include "ardia/desktop/ac_desktop_tab_observer.h"

namespace content {
class WebContents;
}

namespace ardia_win {

using TabState = ardia::desktop::DesktopTabObserver;

TabState* BindTab(content::WebContents* contents, std::string key);

}

#endif
