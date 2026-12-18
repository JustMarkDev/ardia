#ifndef ARDIA_WIN_PAGE_LINKS_H_
#define ARDIA_WIN_PAGE_LINKS_H_

#include <memory>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <vector>

#include "ardia/win/mojom/page_links.mojom.h"
#include "base/memory/weak_ptr.h"
#include "base/time/time.h"
#include "base/values.h"
#include "content/public/browser/global_routing_id.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_frame_host_receiver_set.h"
#include "content/public/browser/web_contents_observer.h"
#include "content/public/browser/web_contents_user_data.h"
#include "ui/gfx/geometry/point_f.h"
#include "url/gurl.h"

namespace blink {
class AssociatedInterfaceRegistry;
}

namespace ui {
class MouseEvent;
}

namespace ardia_win {

class PageLinks : public content::WebContentsObserver,
                  public content::WebContentsUserData<PageLinks>,
                  public mojom::PageLinksHost {
 public:
  PageLinks(const PageLinks&) = delete;
  PageLinks& operator=(const PageLinks&) = delete;
  ~PageLinks() override;

  static void Watch(content::WebContents* contents);
  static void RegisterHostBinder(content::RenderFrameHost& frame,
                                 blink::AssociatedInterfaceRegistry& registry);
  static void Configure(const base::DictValue& args);
  static base::DictValue Config();
  static void NoteMouse(const ui::MouseEvent& event, const std::string& page);
  static std::optional<gfx::PointF> RecentClickPoint(const std::string& page);

  void FrameCommitted(content::RenderFrameHost* frame, bool restored);
  void ReattachForTest();
  void RendererReady();
  void ResampleTheme();
  bool TakeNewTabLink(
      const std::vector<GURL>& urls,
      const std::optional<content::GlobalRenderFrameHostToken>& initiator_frame);
  int ScriptFrames() const;
  base::ListValue ReportsForTest() const;

  void Ready(bool need_config) override;
  void Send(const std::string& payload) override;
  void RenderFrameDeleted(content::RenderFrameHost* frame) override;
  void PrimaryMainFrameRenderProcessGone(
      base::TerminationStatus status) override;
  void RenderFrameHostStateChanged(
      content::RenderFrameHost* frame,
      content::RenderFrameHost::LifecycleState old_state,
      content::RenderFrameHost::LifecycleState new_state) override;

 private:
  friend class content::WebContentsUserData<PageLinks>;
  struct NewTabLink {
    GURL url;
    content::GlobalRenderFrameHostToken frame;
    base::TimeTicks at;
  };

  explicit PageLinks(content::WebContents* contents);

  static void BindWinPageHost(
      content::RenderFrameHost* frame,
      mojo::PendingAssociatedReceiver<mojom::PageLinksHost> receiver);
  void Note(std::string_view what);
  void NoteReportForTest(const std::string& kind,
                         const std::string& url,
                         const std::string& outcome);
  void PushConfig();
  void SyncAllFrames(bool rebind = false);
  std::string SnapshotConfig();
  bool ConfigCurrent();
  std::string ConfigJson();
  std::string PageKey();
  bool PeeksOtherSites();
  void Heard(content::RenderFrameHost* frame, const std::string& payload);
  void ResampleThemeNow();
  void PeekLink(const base::DictValue& data,
                content::GlobalRenderFrameHostId frame_id,
                bool main);
  void NoteNewTabLink(const base::DictValue& data,
                      content::GlobalRenderFrameHostToken frame);
  void DropStaleNewTabLinks();
  void FallBack(const base::DictValue& data,
                const GURL& url,
                content::GlobalRenderFrameHostId frame_id,
                const std::string& reason);
  void Refuse(content::GlobalRenderFrameHostId frame_id, base::DictValue refusal);
  void OpenWindow(base::DictValue payload);
  gfx::PointF ClampedToPage(gfx::PointF point);

  std::unique_ptr<content::RenderFrameHostReceiverSet<mojom::PageLinksHost>> receivers_;
  std::set<content::GlobalRenderFrameHostId> frames_;
  int last_pushed_config_ = -1;
  std::string last_pushed_key_;
  bool awaiting_reattach_ = false;
  bool theme_resample_pending_ = false;
  std::vector<NewTabLink> new_tab_links_;
  std::vector<base::DictValue> reports_for_test_;
  int report_seq_ = 0;
  base::WeakPtrFactory<PageLinks> weak_factory_{this};
  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

class OpenRequest : public content::WebContentsObserver,
                    public content::WebContentsUserData<OpenRequest> {
 public:
  OpenRequest(const OpenRequest&) = delete;
  OpenRequest& operator=(const OpenRequest&) = delete;
  ~OpenRequest() override;

  static void Note(content::WebContents* opened);

  bool started() const { return started_; }
  bool clicked() const { return started_ && gesture_ && !form_; }
  const GURL& url() const { return url_; }
  const std::optional<content::GlobalRenderFrameHostToken>& initiator_frame()
      const {
    return initiator_frame_;
  }

  void DidStartNavigation(content::NavigationHandle* handle) override;

 private:
  friend class content::WebContentsUserData<OpenRequest>;
  explicit OpenRequest(content::WebContents* contents);

  bool started_ = false;
  bool gesture_ = false;
  bool form_ = false;
  GURL url_;
  std::optional<content::GlobalRenderFrameHostToken> initiator_frame_;
  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

}

#endif
