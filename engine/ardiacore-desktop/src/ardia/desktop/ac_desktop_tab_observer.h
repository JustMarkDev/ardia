#ifndef ARDIA_DESKTOP_AC_DESKTOP_TAB_OBSERVER_H_
#define ARDIA_DESKTOP_AC_DESKTOP_TAB_OBSERVER_H_

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "ardia/desktop/ac_desktop_media_policy.h"
#include "base/callback_list.h"
#include "base/containers/flat_map.h"
#include "base/functional/callback.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/scoped_observation.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_load_signals.h"
#include "components/blocked_content/popup_blocker_tab_helper.h"
#include "components/blocked_content/url_list_manager.h"
#include "components/favicon/core/favicon_driver_observer.h"
#include "components/find_in_page/find_result_observer.h"
#include "components/zoom/zoom_controller.h"
#include "components/zoom/zoom_observer.h"
#include "content/public/browser/web_contents_observer.h"
#include "content/public/browser/web_contents_user_data.h"
#include "content/public/browser/weak_document_ptr.h"
#include "content/public/browser/render_widget_host.h"
#include "content/public/browser/render_widget_host_observer.h"
#include "mojo/public/cpp/bindings/receiver.h"
#include "services/media_session/public/cpp/media_image.h"
#include "services/media_session/public/cpp/media_metadata.h"
#include "services/media_session/public/cpp/media_position.h"
#include "services/media_session/public/mojom/media_session.mojom.h"
#include "third_party/blink/public/common/input/web_input_event.h"
#include "third_party/blink/public/mojom/input/input_event_result.mojom-shared.h"
#include "ui/base/page_transition_types.h"
#include "ui/base/window_open_disposition.h"
#include "url/gurl.h"

namespace favicon {
class ContentFaviconDriver;
}

namespace find_in_page {
class FindTabHelper;
}

namespace zoom {
class ZoomController;
}

namespace content {
class MediaSession;
class NavigationEntry;
class NavigationHandle;
struct Referrer;
class RenderWidgetHost;
class RenderFrameHost;
class WebContents;
}

namespace gfx {
class Image;
}

namespace ardia::desktop {

class DesktopTabObserver;

struct DesktopTabObserverDelegate {
  base::RepeatingCallback<void(std::string_view, base::DictValue)> send;
  base::RepeatingCallback<void(DesktopTabObserver*)> tab_destroyed;
  base::RepeatingCallback<void(content::WebContents*)> delete_closed_tab;
  base::RepeatingCallback<void(content::NavigationHandle*)> page_links;
  base::RepeatingCallback<void(content::NavigationHandle*)>
      committed_navigation;
  base::RepeatingCallback<void(content::WebContents*)> open_request;
  base::RepeatingCallback<void(content::RenderFrameHost*)> renderer_ready;
  bool watch_escape_shortcut = false;
};

struct DesktopTabThemeSample {
  std::string color;
  std::string source;

  bool operator==(const DesktopTabThemeSample&) const = default;
};

class DesktopTabObserver : public content::WebContentsObserver,
                           public content::WebContentsUserData<DesktopTabObserver>,
                           public favicon::FaviconDriverObserver,
                           public find_in_page::FindResultObserver,
                           public zoom::ZoomObserver,
                           public blocked_content::UrlListManager::Observer,
                           public content::RenderWidgetHost::InputEventObserver,
                           public content::RenderWidgetHostObserver,
                           public media_session::mojom::MediaSessionObserver {
 public:
  DesktopTabObserver(const DesktopTabObserver&) = delete;
  DesktopTabObserver& operator=(const DesktopTabObserver&) = delete;
  ~DesktopTabObserver() override;

  static DesktopTabObserver* Attach(content::WebContents* contents,
                                    std::string key,
                                    DesktopTabObserverDelegate delegate);
  static int TabIdOf(content::WebContents* contents);
  static GURL CommittedPageURL(content::WebContents* contents);
  static double ZoomFactor(content::WebContents* contents);

  const std::string& key() const { return key_; }
  void ReleaseKey(bool notify_close = false);
  const std::string& profile_name() const { return profile_name_; }
  void set_profile_name(std::string profile_name) {
    profile_name_ = std::move(profile_name);
  }
  bool closed_by_host() const { return closed_by_host_; }
  void set_closed_by_host() { closed_by_host_ = true; }
  bool frozen() const { return frozen_; }
  void set_frozen(bool frozen) { frozen_ = frozen; }
  bool media_session_active() const { return media_session_sample_.active; }
  bool media_session_playing() const {
    return media_session_sample_.active && media_session_sample_.playing;
  }
  bool media_session_has_video() const {
    return media_session_sample_.active && media_session_sample_.has_video;
  }
  bool media_session_controllable() const {
    return media_session_sample_.active && media_session_sample_.controllable;
  }
  void WatchOpeningBlank(int64_t navigation_id);
  bool IsOpeningBlank(const content::NavigationEntry* entry) const;
  bool OnlyShowedOpeningBlank() const;
  void SetSampledTheme(std::optional<DesktopTabThemeSample> sample,
                       content::WeakDocumentPtr document);
  void CloseAfterUnloadHandlers(bool window_closing);
  bool closing_after_unload() const;
  void NoteNavigation();
  void NoteLoadingChange();
  void NoteHistoryChange();
  void NotifyDiscardedIfNeeded();
  void Send(std::string_view name, base::DictValue data);
  void SendZoom(bool user);
  void TargetURLChanged(const GURL& url);
  void RendererUnresponsive(content::RenderWidgetHost* host,
                            base::RepeatingClosure restarter);
  void RendererResponsive(content::RenderWidgetHost* host);
  void ResolveUnresponsive(bool terminate);

  void OnVisibilityChanged(content::Visibility visibility) override;
  void DidStartNavigation(content::NavigationHandle* handle) override;
  void DidFinishNavigation(content::NavigationHandle* handle) override;
  void DidOpenRequestedURL(
      content::WebContents* new_contents,
      content::RenderFrameHost* source_render_frame_host,
      const GURL& url,
      const content::Referrer& referrer,
      WindowOpenDisposition disposition,
      ui::PageTransition transition,
      bool started_from_context_menu,
      bool renderer_initiated) override;
  void DidStartLoading() override;
  void DidStopLoading() override;
  void LoadProgressChanged(double progress) override;
  void TitleWasSet(content::NavigationEntry* entry) override;
  void DidChangeThemeColor() override;
  void DidChangeVisibleSecurityState() override;
  void NavigationListPruned(const content::PrunedDetails& details) override;
  void NavigationEntriesDeleted() override;
  void OnAudioStateChanged(bool audible) override;
  void DidUpdateAudioMutingState(bool muted) override;
  void MediaPictureInPictureChanged(bool active) override;
  void MediaSessionCreated(content::MediaSession* session) override;
  void MediaSessionInfoChanged(
      media_session::mojom::MediaSessionInfoPtr info) override;
  void MediaSessionMetadataChanged(
      const std::optional<media_session::MediaMetadata>& metadata) override;
  void MediaSessionActionsChanged(
      const std::vector<media_session::mojom::MediaSessionAction>& actions)
      override;
  void MediaSessionImagesChanged(
      const base::flat_map<media_session::mojom::MediaSessionImageType,
                           std::vector<media_session::MediaImage>>& images)
      override;
  void MediaSessionPositionChanged(
      const std::optional<media_session::MediaPosition>& position) override;
  void OnWebContentsFocused(content::RenderWidgetHost* host) override;
  void PrimaryMainFrameRenderProcessGone(base::TerminationStatus status) override;
  void WasDiscarded() override;
  void OnPageScaleFactorChanged(float page_scale_factor) override;
  void DidToggleFullscreenModeForTab(bool entered_fullscreen,
                                     bool will_cause_resize) override;
  void WebContentsDestroyed() override;
  void BeforeUnloadFired(bool proceed) override;
  void RenderFrameCreated(content::RenderFrameHost* frame) override;
  void RenderFrameHostChanged(content::RenderFrameHost* old_host,
                              content::RenderFrameHost* new_host) override;
  void OnInputEventAck(const content::RenderWidgetHost& widget,
                       blink::mojom::InputEventResultSource source,
                       blink::mojom::InputEventResultState state,
                       const blink::WebInputEvent& event) override;
  void RenderWidgetHostDestroyed(
      content::RenderWidgetHost* widget_host) override;
  void OnFaviconUpdated(favicon::FaviconDriver* favicon_driver,
                        NotificationIconType notification_icon_type,
                        const GURL& icon_url,
                        bool icon_url_changed,
                        const gfx::Image& image) override;
  void OnFindResultAvailable(content::WebContents* contents) override;
  void OnFindTabHelperDestroyed(find_in_page::FindTabHelper* helper) override;
  void OnZoomChanged(
      const zoom::ZoomController::ZoomChangedEventData& data) override;
  void OnZoomControllerDestroyed(zoom::ZoomController* controller) override;
  void BlockedUrlAdded(int32_t popup_id, const GURL& url) override;

 private:
  friend class content::WebContentsUserData<DesktopTabObserver>;

  DesktopTabObserver(content::WebContents* contents,
                     std::string key,
                     DesktopTabObserverDelegate delegate);
  void SetDevToolsOpen(bool open);
  void ObserveHelpers();
  void ObserveMediaSession(content::MediaSession* session);
  void UpdateNowPlaying();
  void EmitNowPlaying(
      const std::optional<desktop_media::DesktopNowPlaying>& state);
  void ClearMediaSession();
  blocked_content::PopupBlockerTabHelper* LivePopups();
  void SendNavigation();
  void SendPendingNavigation();
  void SendProgress(double progress);
  void CheckSecurity();
  void OnRecentlyAudibleChanged(bool was_recently_audible);
  void SendBlockedPopup(int32_t popup_id, base::DictValue popup);
  void WatchKeys();
  void WatchKeysOf(content::RenderFrameHost* frame);
  void StopWatchingKeys();
  void StartUnload();
  void EnforceCloseDeadline(bool unload_given);

  enum class CloseStep { kOpen, kAwaitingBeforeUnload, kUnloading };

  std::string key_;
  std::string profile_name_;
  bool closed_by_host_ = false;
  DesktopTabObserverDelegate delegate_;
  bool navigation_pending_ = false;
  bool left_by_download_ = false;
  bool discarded_ = false;
  bool devtools_open_ = false;
  bool fullscreen_ = false;
  bool frozen_ = false;
  int document_count_ = 0;
  int http_status_ = 0;
  ardia::LoadSignals load_signals_;
  int64_t opening_navigation_id_ = 0;
  int opening_entry_id_ = 0;
  CloseStep close_step_ = CloseStep::kOpen;
  std::optional<DesktopTabThemeSample> sampled_theme_;
  content::WeakDocumentPtr sampled_theme_document_;
  std::vector<raw_ptr<content::RenderWidgetHost>> key_widgets_;
  base::ScopedObservation<favicon::FaviconDriver,
                          favicon::FaviconDriverObserver>
      favicon_observation_{this};
  raw_ptr<find_in_page::FindTabHelper> find_helper_ = nullptr;
  raw_ptr<zoom::ZoomController> zoom_ = nullptr;
  raw_ptr<blocked_content::PopupBlockerTabHelper,
          DisableDanglingPtrDetection>
      popups_ = nullptr;
  base::CallbackListSubscription audible_subscription_;
  mojo::Receiver<media_session::mojom::MediaSessionObserver>
      media_session_receiver_{this};
  desktop_media::DesktopMediaSessionSample media_session_sample_;
  std::optional<media_session::MediaPosition> media_position_;
  std::optional<desktop_media::DesktopNowPlaying> last_now_playing_;
  std::string last_visible_url_;
  std::string last_security_json_;
  std::optional<std::pair<int, int>> unresponsive_;
  base::RepeatingClosure hang_monitor_restarter_;
  float pinch_scale_ = 1.0;
  base::WeakPtrFactory<DesktopTabObserver> weak_factory_{this};
  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

}

#endif
