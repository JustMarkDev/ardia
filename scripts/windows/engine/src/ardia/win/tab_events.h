#ifndef ARDIA_WIN_TAB_EVENTS_H_
#define ARDIA_WIN_TAB_EVENTS_H_

#include "ardia/desktop/ac_desktop_tab_observer.h"
#include "content/public/browser/web_contents_user_data.h"

namespace content {
class WebContents;
}

namespace ardia_win {

class TabEvents : public content::WebContentsUserData<TabEvents> {
 public:
  TabEvents(const TabEvents&) = delete;
  TabEvents& operator=(const TabEvents&) = delete;
  ~TabEvents() override;

  static void Attach(content::WebContents* contents);
  static double ZoomFactor(content::WebContents* contents);

  bool frozen();
  void set_frozen(bool frozen);
  void SendZoom(bool user);
  void TargetURLChanged(const GURL& url);
  void RendererUnresponsive(content::RenderWidgetHost* host,
                            base::RepeatingClosure restarter);
  void RendererResponsive(content::RenderWidgetHost* host);
  void ResolveUnresponsive(bool terminate);

 private:
  friend class content::WebContentsUserData<TabEvents>;
  explicit TabEvents(content::WebContents* contents);
  ardia::desktop::DesktopTabObserver* observer();

  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

}

#endif
