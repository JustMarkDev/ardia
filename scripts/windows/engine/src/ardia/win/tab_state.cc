#include "ardia/win/tab_state.h"

#include <utility>

#include "ardia/win/autoplay.h"
#include "ardia/win/host.h"
#include "ardia/win/page_links.h"
#include "base/functional/bind.h"
#include "components/tabs/public/tab_interface.h"
#include "content/public/browser/navigation_handle.h"

namespace ardia_win {

TabState* BindTab(content::WebContents* contents, std::string key) {
  if (!contents) return nullptr;
  WatchAutoplay(contents);
  ardia::desktop::DesktopTabObserverDelegate delegate;
  delegate.send = base::BindRepeating(&Emit);
  delegate.tab_destroyed = base::BindRepeating(&Host::TabDestroyed,
                                               base::Unretained(Host::Get()));
  delegate.delete_closed_tab = base::BindRepeating(&Host::DeleteClosedTab,
                                                    base::Unretained(Host::Get()));
  delegate.committed_navigation = base::BindRepeating(
      [](content::WebContents* owner, content::NavigationHandle* handle) {
        if (handle->IsInPrimaryMainFrame() || handle->IsSameDocument()) return;
        if (PageLinks* links = PageLinks::FromWebContents(owner)) {
          links->FrameCommitted(handle->GetRenderFrameHost(),
                                handle->IsServedFromBackForwardCache());
        }
      },
      base::Unretained(contents));
  delegate.page_links = base::BindRepeating(
      [](content::WebContents* owner, content::NavigationHandle* handle) {
        PageLinks* links = PageLinks::FromWebContents(owner);
        if (!links) return;
        if (!handle->IsSameDocument())
          links->FrameCommitted(handle->GetRenderFrameHost(),
                                handle->IsServedFromBackForwardCache() ||
                                    handle->IsPrerenderedPageActivation());
        else
          links->ResampleTheme();
      },
      base::Unretained(contents));
  delegate.open_request = base::BindRepeating(
      [](content::WebContents* opened) {
        if (!tabs::TabInterface::MaybeGetFromContents(opened)) OpenRequest::Note(opened);
      });
  delegate.renderer_ready = base::BindRepeating(
      [](content::WebContents* owner, content::RenderFrameHost*) {
        if (PageLinks* links = PageLinks::FromWebContents(owner)) links->RendererReady();
      },
      base::Unretained(contents));
  delegate.watch_escape_shortcut = true;
  TabState* state = TabState::Attach(contents, std::move(key), std::move(delegate));
  PageLinks::Watch(contents);
  return state;
}

}
