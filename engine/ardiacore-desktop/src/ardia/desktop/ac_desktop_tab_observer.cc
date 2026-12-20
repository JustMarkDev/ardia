#include "ardia/desktop/ac_desktop_tab_observer.h"

#include <algorithm>
#include <cmath>
#include <limits>
#include <utility>

#include "ardia/core/ac_host_visibility.h"
#include "ardia/desktop/ac_desktop_crash.h"
#include "ardia/desktop/ac_desktop_engine_api.h"
#include "ardia/desktop/ac_desktop_tab_calls.h"
#include "base/functional/bind.h"
#include "base/location.h"
#include "base/process/kill.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/stringprintf.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "base/time/time.h"
#include "chrome/browser/ardia/ac_tab_info_shared.h"
#include "chrome/browser/devtools/devtools_window.h"
#include "chrome/browser/ui/recently_audible_helper.h"
#include "components/favicon/content/content_favicon_driver.h"
#include "components/find_in_page/find_notification_details.h"
#include "components/find_in_page/find_tab_helper.h"
#include "components/sessions/content/session_tab_helper.h"
#include "components/zoom/zoom_controller.h"
#include "content/public/browser/media_session.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_process_host.h"
#include "content/public/browser/render_widget_host.h"
#include "content/public/browser/web_contents.h"
#include "content/public/common/result_codes.h"
#include "net/base/net_errors.h"
#include "net/http/http_response_headers.h"
#include "third_party/blink/public/common/input/web_keyboard_event.h"
#include "third_party/blink/public/common/page/page_zoom.h"
#include "third_party/blink/public/mojom/input/input_event_result.mojom-shared.h"
#include "third_party/skia/include/core/SkColor.h"
#include "ui/events/keycodes/keyboard_codes.h"
#include "ui/gfx/geometry/size.h"
#include "url/origin.h"

namespace ardia::desktop {

namespace {

bool HasMediaSessionVideo(const media_session::mojom::MediaSessionInfo& info) {
  if (!info.audio_video_states) {
    return false;
  }
  return std::ranges::any_of(*info.audio_video_states, [](auto state) {
    return state == media_session::mojom::MediaAudioVideoState::kAudioVideo ||
           state == media_session::mojom::MediaAudioVideoState::kVideoOnly;
  });
}

std::optional<desktop_media::DesktopMediaSessionAction> MapMediaSessionAction(
    media_session::mojom::MediaSessionAction action) {
  using Source = media_session::mojom::MediaSessionAction;
  using Target = desktop_media::DesktopMediaSessionAction;
  switch (action) {
    case Source::kPlay:
      return Target::kPlay;
    case Source::kPause:
      return Target::kPause;
    case Source::kPreviousTrack:
      return Target::kPreviousTrack;
    case Source::kNextTrack:
      return Target::kNextTrack;
    case Source::kSeekBackward:
      return Target::kSeekBackward;
    case Source::kSeekForward:
      return Target::kSeekForward;
    case Source::kSkipAd:
      return Target::kSkipAd;
    case Source::kStop:
      return Target::kStop;
    case Source::kSeekTo:
      return Target::kSeekTo;
    case Source::kEnterPictureInPicture:
      return Target::kEnterPictureInPicture;
    case Source::kExitPictureInPicture:
      return Target::kExitPictureInPicture;
    case Source::kToggleMicrophone:
      return Target::kToggleMicrophone;
    case Source::kToggleCamera:
      return Target::kToggleCamera;
    case Source::kHangUp:
      return Target::kHangUp;
    case Source::kPreviousSlide:
      return Target::kPreviousSlide;
    case Source::kNextSlide:
      return Target::kNextSlide;
    case Source::kEnterAutoPictureInPicture:
      return Target::kEnterAutoPictureInPicture;
    default:
      return std::nullopt;
  }
}

std::string PrimaryFrameOrigin(content::WebContents* contents) {
  content::RenderFrameHost* frame =
      contents ? contents->GetPrimaryMainFrame() : nullptr;
  if (!frame) {
    return std::string();
  }
  const url::Origin origin = frame->GetLastCommittedOrigin();
  return origin.opaque() ? std::string() : origin.Serialize();
}

}

WEB_CONTENTS_USER_DATA_KEY_IMPL(DesktopTabObserver);

DesktopTabObserver::DesktopTabObserver(
    content::WebContents* contents,
    std::string key,
    DesktopTabObserverDelegate delegate)
    : content::WebContentsObserver(contents),
      content::WebContentsUserData<DesktopTabObserver>(*contents),
      key_(std::move(key)),
      delegate_(std::move(delegate)),
      discarded_(contents->WasDiscarded()),
      document_count_(contents->GetController().GetLastCommittedEntry() ? 1 : 0),
      last_visible_url_(contents->GetVisibleURL().spec()) {}

DesktopTabObserver::~DesktopTabObserver() {
  media_session_receiver_.reset();
  StopWatchingKeys();
  if (auto* popups = LivePopups()) {
    popups->manager()->RemoveObserver(this);
  }
  popups_ = nullptr;
  if (zoom_) {
    zoom_->RemoveObserver(this);
  }
  if (find_helper_) {
    find_helper_->RemoveObserver(this);
  }
}

DesktopTabObserver* DesktopTabObserver::Attach(
    content::WebContents* contents,
    std::string key,
    DesktopTabObserverDelegate delegate) {
  if (!contents) {
    return nullptr;
  }
  DesktopTabObserver* observer = FromWebContents(contents);
  if (!observer) {
    CreateForWebContents(contents, std::move(key), std::move(delegate));
    observer = FromWebContents(contents);
  } else {
    if (observer->key_ != key) {
      observer->ReleaseKey();
      observer->last_now_playing_.reset();
    }
    observer->key_ = std::move(key);
    observer->delegate_ = std::move(delegate);
  }
  if (observer) {
    DevToolsWindow::ardia_devtools_changed = [](content::WebContents* tab) {
      if (auto* bound = DesktopTabObserver::FromWebContents(tab)) {
        bound->SetDevToolsOpen(
            DevToolsWindow::GetInstanceForInspectedWebContents(tab) != nullptr);
      }
    };
    DevToolsWindow::ardia_devtools_changed(contents);
    observer->ObserveHelpers();
    if (observer->media_session_sample_.active) {
      observer->UpdateNowPlaying();
    }
    TrackDesktopAutofillFocus(contents);
    if (observer->delegate_.watch_escape_shortcut) {
      observer->WatchKeys();
    } else {
      observer->StopWatchingKeys();
    }
  }
  return observer;
}

int DesktopTabObserver::TabIdOf(content::WebContents* contents) {
  return sessions::SessionTabHelper::IdForTab(contents).id();
}

void DesktopTabObserver::WatchOpeningBlank(int64_t navigation_id) {
  opening_navigation_id_ = navigation_id;
  content::NavigationController& controller = web_contents()->GetController();
  content::NavigationEntry* committed = controller.GetLastCommittedEntry();
  if (!navigation_id && controller.GetEntryCount() == 1 && committed &&
      !committed->IsInitialEntry() && committed->GetURL().IsAboutBlank()) {
    opening_entry_id_ = committed->GetUniqueID();
  }
}

bool DesktopTabObserver::IsOpeningBlank(
    const content::NavigationEntry* entry) const {
  return entry && opening_entry_id_ &&
         entry->GetUniqueID() == opening_entry_id_;
}

bool DesktopTabObserver::OnlyShowedOpeningBlank() const {
  content::NavigationController& controller = web_contents()->GetController();
  return controller.GetEntryCount() == 1 &&
         IsOpeningBlank(controller.GetLastCommittedEntry());
}

void DesktopTabObserver::SetSampledTheme(
    std::optional<DesktopTabThemeSample> sample,
    content::WeakDocumentPtr document) {
  content::WebContents* contents = web_contents();
  content::RenderFrameHost* frame =
      contents ? contents->GetPrimaryMainFrame() : nullptr;
  const std::optional<DesktopTabThemeSample> current =
      sampled_theme_ &&
              sampled_theme_document_.AsRenderFrameHostIfValid() == frame
          ? sampled_theme_
          : std::nullopt;
  if (!frame || document.AsRenderFrameHostIfValid() != frame ||
      sample == current) {
    return;
  }
  sampled_theme_ = std::move(sample);
  sampled_theme_document_ = std::move(document);
  NoteNavigation();
}

void DesktopTabObserver::CloseAfterUnloadHandlers(bool window_closing) {
  if (close_step_ == CloseStep::kOpen) {
    close_step_ = CloseStep::kAwaitingBeforeUnload;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE,
      base::BindOnce(&DesktopTabObserver::EnforceCloseDeadline,
                     weak_factory_.GetWeakPtr(), false),
      base::Seconds(2));
  if (window_closing) {
    StartUnload();
    return;
  }
  web_contents()->DispatchBeforeUnload(true);
}

bool DesktopTabObserver::closing_after_unload() const {
  return close_step_ != CloseStep::kOpen;
}

void DesktopTabObserver::Send(std::string_view name, base::DictValue data) {
  if (key_.empty() || !delegate_.send) {
    return;
  }
  base::DictValue payload;
  payload.Set("key", key_);
  payload.Set("name", name);
  payload.Set("data", std::move(data));
  delegate_.send.Run("tab", std::move(payload));
}

void DesktopTabObserver::SetDevToolsOpen(bool open) {
  if (key_.empty() || !delegate_.send || open == devtools_open_) {
    return;
  }
  devtools_open_ = open;
  base::DictValue event;
  event.Set("event", "devToolsChanged");
  event.Set("key", key_);
  event.Set("open", open);
  delegate_.send.Run("bridge", std::move(event));
}

void DesktopTabObserver::ReleaseKey(bool notify_close) {
  SetDevToolsOpen(false);
  if (notify_close) {
    Send("windowClose", base::DictValue());
  }
  key_.clear();
}

void DesktopTabObserver::NoteNavigation() {
  if (navigation_pending_) {
    return;
  }
  navigation_pending_ = true;
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&DesktopTabObserver::SendPendingNavigation,
                                weak_factory_.GetWeakPtr()));
}

void DesktopTabObserver::SendPendingNavigation() {
  if (navigation_pending_) {
    SendNavigation();
  }
}

void DesktopTabObserver::NoteLoadingChange() {
  content::WebContents* contents = web_contents();
  const bool no_page = left_by_download_ && !contents->IsLoading();
  const std::string visible_url =
      no_page ? std::string() : contents->GetVisibleURL().spec();
  if (load_signals_.shows_loading_ui() != contents->ShouldShowLoadingUI() ||
      no_page) {
    SendNavigation();
  } else if (visible_url != last_visible_url_) {
    NoteNavigation();
  }
}

void DesktopTabObserver::NotifyDiscardedIfNeeded() {
  if (!web_contents() || !web_contents()->WasDiscarded()) {
    return;
  }
  discarded_ = true;
  base::DictValue data;
  data.Set("url", web_contents()->GetVisibleURL().spec());
  Send("discarded", std::move(data));
}

void DesktopTabObserver::SendNavigation() {
  navigation_pending_ = false;
  content::WebContents* contents = web_contents();
  if (!contents) {
    return;
  }
  content::NavigationController& controller = contents->GetController();
  const bool no_page = left_by_download_ && !contents->IsLoading();
  const std::string visible_url =
      no_page ? std::string() : contents->GetVisibleURL().spec();
  last_visible_url_ = visible_url;
  base::DictValue data;
  data.Set("url", visible_url);
  data.Set("title",
           no_page ? std::string() : base::UTF16ToUTF8(contents->GetTitle()));
  const bool shows_loading_ui = contents->ShouldShowLoadingUI();
  load_signals_.NoteLoadingUi(shows_loading_ui);
  load_signals_.NoteHistory(controller.CanGoBack(), controller.CanGoForward());
  data.Set("canGoBack", controller.CanGoBack());
  data.Set("canGoForward", controller.CanGoForward());
  data.Set("isLoading", shows_loading_ui);
  data.Set("committedUrl", contents->GetLastCommittedURL().spec());
  data.Set("documentCount", document_count_);
  if (http_status_) {
    data.Set("httpStatus", http_status_);
  }
  if (std::optional<SkColor> color = contents->GetThemeColor()) {
    data.Set("themeColor",
             base::StringPrintf("#%02x%02x%02x", SkColorGetR(*color),
                                SkColorGetG(*color), SkColorGetB(*color)));
    data.Set("themeColorSource", "meta");
  } else {
    data.Set("themeColor", base::Value());
    data.Set("themeColorSource", base::Value());
  }
  if (sampled_theme_ &&
      sampled_theme_document_.AsRenderFrameHostIfValid() ==
          contents->GetPrimaryMainFrame()) {
    data.Set("themeColor", sampled_theme_->color);
    data.Set("themeColorSource", sampled_theme_->source);
  }
  Send("navigation", std::move(data));
}

void DesktopTabObserver::SendZoom(bool user) {
  if (!web_contents()) {
    return;
  }
  const double zoom_factor = blink::ZoomLevelToZoomFactor(
      zoom::ZoomController::GetZoomLevelForWebContents(web_contents()));
  base::DictValue data;
  data.Set("zoom", std::round(zoom_factor * 100.0) / 100.0);
  data.Set("host", std::string(web_contents()->GetVisibleURL().host()));
  data.Set("isDefault", std::fabs(zoom_factor - 1.0) < 0.001);
  data.Set("pinchScale",
           pinch_scale_ > 0.0 ? std::min<double>(pinch_scale_, 100.0) : 1.0);
  data.Set("user", user);
  Send("zoom", std::move(data));
}

void DesktopTabObserver::ObserveHelpers() {
  content::WebContents* contents = web_contents();
  if (!contents) {
    return;
  }
  if (!favicon_observation_.IsObserving()) {
    if (auto* driver = favicon::ContentFaviconDriver::FromWebContents(contents)) {
      favicon_observation_.Observe(driver);
    }
  }
  if (!find_helper_) {
    find_helper_ = find_in_page::FindTabHelper::FromWebContents(contents);
    if (find_helper_) {
      find_helper_->AddObserver(this);
    }
  }
  if (!zoom_) {
    zoom_ = zoom::ZoomController::FromWebContents(contents);
    if (zoom_) {
      zoom_->AddObserver(this);
    }
  }
  if (!LivePopups()) {
    if (auto* popups =
            blocked_content::PopupBlockerTabHelper::FromWebContents(contents)) {
      popups->manager()->AddObserver(this);
      popups_ = popups;
    }
  }
  if (!audible_subscription_) {
    if (auto* helper = RecentlyAudibleHelper::FromWebContents(contents)) {
      audible_subscription_ = helper->RegisterRecentlyAudibleChangedCallback(
          base::BindRepeating(&DesktopTabObserver::OnRecentlyAudibleChanged,
                              base::Unretained(this)));
    }
  }
  ObserveMediaSession(content::MediaSession::GetIfExists(contents));
}

void DesktopTabObserver::ObserveMediaSession(content::MediaSession* session) {
  if (!session || media_session_receiver_.is_bound()) {
    return;
  }
  session->AddObserver(media_session_receiver_.BindNewPipeAndPassRemote());
}

void DesktopTabObserver::MediaSessionCreated(content::MediaSession* session) {
  ObserveMediaSession(session);
}

void DesktopTabObserver::MediaSessionInfoChanged(
    media_session::mojom::MediaSessionInfoPtr info) {
  if (!info) {
    return;
  }
  media_session_sample_.active =
      info->state !=
      media_session::mojom::MediaSessionInfo::SessionState::kInactive;
  media_session_sample_.playing =
      info->playback_state ==
      media_session::mojom::MediaPlaybackState::kPlaying;
  media_session_sample_.controllable = info->is_controllable;
  media_session_sample_.has_video = HasMediaSessionVideo(*info);
  UpdateNowPlaying();
}

void DesktopTabObserver::MediaSessionMetadataChanged(
    const std::optional<media_session::MediaMetadata>& metadata) {
  media_session_sample_.title =
      metadata ? base::UTF16ToUTF8(metadata->title) : std::string();
  media_session_sample_.artist =
      metadata ? base::UTF16ToUTF8(metadata->artist) : std::string();
  media_session_sample_.album =
      metadata ? base::UTF16ToUTF8(metadata->album) : std::string();
  UpdateNowPlaying();
}

void DesktopTabObserver::MediaSessionActionsChanged(
    const std::vector<media_session::mojom::MediaSessionAction>& actions) {
  media_session_sample_.actions.clear();
  media_session_sample_.actions.reserve(actions.size());
  for (const media_session::mojom::MediaSessionAction action : actions) {
    if (const std::optional<desktop_media::DesktopMediaSessionAction> mapped =
            MapMediaSessionAction(action)) {
      media_session_sample_.actions.push_back(*mapped);
    }
  }
  UpdateNowPlaying();
}

void DesktopTabObserver::MediaSessionImagesChanged(
    const base::flat_map<media_session::mojom::MediaSessionImageType,
                         std::vector<media_session::MediaImage>>& images) {
  media_session_sample_.artwork.reset();
  const auto artwork =
      images.find(media_session::mojom::MediaSessionImageType::kArtwork);
  if (artwork != images.end()) {
    std::vector<desktop_media::DesktopArtworkCandidate> candidates;
    candidates.reserve(artwork->second.size());
    for (const media_session::MediaImage& image : artwork->second) {
      if (!image.src.is_valid()) {
        continue;
      }
      int64_t best_area = 0;
      for (const gfx::Size& size : image.sizes) {
        if (size.width() > 0 && size.height() > 0) {
          const int64_t area =
              static_cast<int64_t>(size.width()) * size.height();
          if (area > best_area) {
            best_area = area;
          }
        }
      }
      candidates.push_back({image.src.spec(), best_area});
    }
    media_session_sample_.artwork =
        desktop_media::PickBestArtworkUrl(candidates);
  }
  UpdateNowPlaying();
}

void DesktopTabObserver::MediaSessionPositionChanged(
    const std::optional<media_session::MediaPosition>& position) {
  media_position_ = position;
  UpdateNowPlaying();
}

void DesktopTabObserver::UpdateNowPlaying() {
  if (media_position_) {
    media_session_sample_.position =
        media_position_->GetPositionAtTime(base::TimeTicks::Now())
            .InSecondsF();
    const base::TimeDelta duration = media_position_->duration();
    media_session_sample_.duration =
        duration.is_max() || duration.is_zero()
            ? std::nullopt
            : std::optional<double>(duration.InSecondsF());
    media_session_sample_.playback_rate = media_position_->playback_rate();
  } else {
    media_session_sample_.position.reset();
    media_session_sample_.duration.reset();
    media_session_sample_.playback_rate = 1.0;
  }
  media_session_sample_.now_ms =
      base::Time::Now().InMillisecondsFSinceUnixEpoch();
  const std::optional<desktop_media::DesktopNowPlaying> next =
      desktop_media::BuildDesktopNowPlaying(media_session_sample_);
  if (desktop_media::SameDesktopNowPlaying(last_now_playing_, next)) {
    return;
  }
  if (key_.empty() || !delegate_.send) {
    return;
  }
  last_now_playing_ = next;
  EmitNowPlaying(next);
}

void DesktopTabObserver::EmitNowPlaying(
    const std::optional<desktop_media::DesktopNowPlaying>& state) {
  if (key_.empty() || !delegate_.send) {
    return;
  }
  std::string json;
  if (!state) {
    json = "null";
  } else {
    base::ListValue actions;
    for (const std::string& action : state->actions) {
      actions.Append(action);
    }
    base::DictValue payload;
    payload.Set("title", state->title);
    payload.Set("artist", state->artist);
    payload.Set("album", state->album);
    payload.Set("artwork", state->artwork ? base::Value(*state->artwork)
                                          : base::Value());
    payload.Set("playbackState", state->playback_state);
    payload.Set("position", state->position);
    payload.Set("duration", state->duration ? base::Value(*state->duration)
                                            : base::Value());
    payload.Set("playbackRate", state->playback_rate);
    payload.Set("timestamp", state->timestamp);
    payload.Set("hasVideo", state->has_video);
    payload.Set("actions", std::move(actions));
    payload.Set("controllable", state->controllable);
    json = SerializeJson(payload);
  }
  base::DictValue event;
  event.Set("event", "pageMessage");
  event.Set("key", key_);
  event.Set("kind", "nowPlaying");
  event.Set("json", std::move(json));
  event.Set("frame", "");
  event.Set("main", true);
  event.Set("origin", PrimaryFrameOrigin(web_contents()));
  delegate_.send.Run("bridge", std::move(event));
}

void DesktopTabObserver::ClearMediaSession() {
  media_session_sample_ = {};
  media_position_.reset();
  if (!last_now_playing_) {
    return;
  }
  last_now_playing_.reset();
  EmitNowPlaying(std::nullopt);
}

blocked_content::PopupBlockerTabHelper* DesktopTabObserver::LivePopups() {
  if (popups_ && (!web_contents() ||
                  popups_ != blocked_content::PopupBlockerTabHelper::FromWebContents(
                                 web_contents()))) {
    popups_ = nullptr;
  }
  return popups_;
}

void DesktopTabObserver::CheckSecurity() {
  if (key_.empty() || !web_contents()) {
    return;
  }
  base::DictValue info = ardia::SecurityInfoFor(web_contents());
  std::string json = SerializeJson(info);
  if (json == last_security_json_) {
    return;
  }
  last_security_json_ = std::move(json);
  Send("security", std::move(info));
}

void DesktopTabObserver::OnVisibilityChanged(content::Visibility visibility) {
  if (visibility == content::Visibility::VISIBLE) {
    frozen_ = false;
  }
  if (visibility == content::Visibility::HIDDEN ||
      ardiacore::ShownByHost(web_contents()) != false) {
    return;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE,
      base::BindOnce(
          [](base::WeakPtr<content::WebContents> contents) {
            if (contents && ardiacore::ShownByHost(contents.get()) == false &&
                contents->GetVisibility() != content::Visibility::HIDDEN) {
              contents->UpdateWebContentsVisibility(
                  content::Visibility::HIDDEN);
            }
          },
          web_contents()->GetWeakPtr()));
}

void DesktopTabObserver::OnRecentlyAudibleChanged(bool) {
  Send("media", ardia::MediaStateFor(web_contents()));
}

void DesktopTabObserver::SendBlockedPopup(int32_t popup_id, base::DictValue popup) {
  auto* popups = LivePopups();
  if (!popups || !popups->GetBlockedPopupRequests().contains(popup_id)) {
    return;
  }
  Send("popupBlocked", std::move(popup));
}

void DesktopTabObserver::DidStartNavigation(content::NavigationHandle* handle) {
  if (!handle->IsInPrimaryMainFrame()) {
    return;
  }
  if (discarded_ && !web_contents()->WasDiscarded()) {
    discarded_ = false;
    Send("ready", base::DictValue());
  }
  left_by_download_ = false;
  NoteLoadingChange();
}

void DesktopTabObserver::DidFinishNavigation(content::NavigationHandle* handle) {
  ObserveHelpers();
  if (handle->HasCommitted() && delegate_.committed_navigation) {
    delegate_.committed_navigation.Run(handle);
  }
  if (!handle->IsInPrimaryMainFrame()) {
    if (handle->HasCommitted()) {
      NoteHistoryChange();
    }
    return;
  }
  if (handle->HasCommitted() && delegate_.page_links) {
    delegate_.page_links.Run(handle);
  }
  if (handle->IsDownload()) {
    base::WeakPtr<DesktopTabObserver> alive = weak_factory_.GetWeakPtr();
    base::DictValue data;
    data.Set("url", handle->GetURL().spec());
    data.Set("committedUrl", CommittedPageURL(web_contents()).spec());
    data.Set("skipped", false);
    Send("downloadNavigation", std::move(data));
    if (!alive) {
      return;
    }
  }
  if (handle->HasCommitted() && !handle->IsSameDocument()) {
    if (!handle->IsErrorPage()) {
      document_count_ = document_count_ == std::numeric_limits<int>::max()
                            ? 1
                            : document_count_ + 1;
    }
    const net::HttpResponseHeaders* headers = handle->GetResponseHeaders();
    http_status_ = headers ? headers->response_code() : 0;
  }
  if (opening_navigation_id_ &&
      handle->GetNavigationId() == opening_navigation_id_) {
    content::NavigationEntry* entry = handle->GetNavigationEntry();
    if (handle->HasCommitted() && entry && entry->GetURL().IsAboutBlank()) {
      opening_entry_id_ = entry->GetUniqueID();
    }
    opening_navigation_id_ = 0;
  }
  if (handle->HasCommitted() && handle->IsErrorPage()) {
    base::DictValue data;
    data.Set("url", handle->GetURL().spec());
    data.Set("code", static_cast<int>(handle->GetNetErrorCode()));
    data.Set("text", net::ErrorToShortString(handle->GetNetErrorCode()));
    Send("loadError", std::move(data));
  }
  left_by_download_ =
      handle->IsDownload() && CommittedPageURL(web_contents()).is_empty();
  if (handle->HasCommitted()) {
    CheckSecurity();
  }
  NoteNavigation();
}

void DesktopTabObserver::DidOpenRequestedURL(
    content::WebContents* new_contents,
    content::RenderFrameHost*,
    const GURL&,
    const content::Referrer&,
    WindowOpenDisposition,
    ui::PageTransition,
    bool,
    bool renderer_initiated) {
  if (new_contents && new_contents != web_contents() && renderer_initiated &&
      delegate_.open_request) {
    delegate_.open_request.Run(new_contents);
  }
}

void DesktopTabObserver::DidStartLoading() {
  ObserveHelpers();
  NoteLoadingChange();
}

void DesktopTabObserver::DidStopLoading() {
  CheckSecurity();
  NoteLoadingChange();
}

void DesktopTabObserver::LoadProgressChanged(double progress) {
  const ardia::LoadSignals::ProgressStep step = load_signals_.NoteProgressTick(
      progress, web_contents()->ShouldShowLoadingUI());
  if (step.progress && step.progress_before_loading) {
    SendProgress(*step.progress);
  }
  if (step.loading_changed) {
    SendNavigation();
  }
  if (step.progress && !step.progress_before_loading) {
    SendProgress(*step.progress);
  }
}

void DesktopTabObserver::SendProgress(double progress) {
  base::DictValue data;
  data.Set("progress", progress);
  Send("progress", std::move(data));
}

void DesktopTabObserver::NoteHistoryChange() {
  content::NavigationController& controller = web_contents()->GetController();
  if (load_signals_.NoteHistory(controller.CanGoBack(),
                                controller.CanGoForward())) {
    NoteNavigation();
  }
}

void DesktopTabObserver::TitleWasSet(content::NavigationEntry*) {
  NoteNavigation();
}

void DesktopTabObserver::DidChangeThemeColor() {
  NoteNavigation();
}

void DesktopTabObserver::DidChangeVisibleSecurityState() {
  CheckSecurity();
}

void DesktopTabObserver::NavigationListPruned(const content::PrunedDetails&) {
  NoteNavigation();
}

void DesktopTabObserver::NavigationEntriesDeleted() {
  NoteNavigation();
}

void DesktopTabObserver::OnAudioStateChanged(bool) {}

void DesktopTabObserver::DidUpdateAudioMutingState(bool) {
  Send("media", ardia::MediaStateFor(web_contents()));
}

void DesktopTabObserver::MediaPictureInPictureChanged(bool active) {
  if (key_.empty() || !delegate_.send) {
    return;
  }
  base::DictValue state;
  state.Set("active", active);
  if (active) {
    const bool document = web_contents()->HasPictureInPictureDocument();
    state.Set("kind", document ? "document" : "video");
  }
  base::DictValue event;
  event.Set("event", "pip");
  event.Set("key", key_);
  event.Set("state", std::move(state));
  delegate_.send.Run("bridge", std::move(event));
}

void DesktopTabObserver::OnWebContentsFocused(content::RenderWidgetHost*) {
  Send("focus", base::DictValue());
}

void DesktopTabObserver::PrimaryMainFrameRenderProcessGone(
    base::TerminationStatus status) {
  if (status == base::TERMINATION_STATUS_NORMAL_TERMINATION ||
      status == base::TERMINATION_STATUS_STILL_RUNNING) {
    return;
  }
  ClearMediaSession();
  Send("crashed", RendererCrash(status, web_contents()->GetCrashedErrorCode()));
}

void DesktopTabObserver::WasDiscarded() {
  ClearMediaSession();
  discarded_ = true;
  base::DictValue data;
  data.Set("url", web_contents()->GetVisibleURL().spec());
  Send("discarded", std::move(data));
}

void DesktopTabObserver::OnPageScaleFactorChanged(float page_scale_factor) {
  pinch_scale_ = page_scale_factor;
  SendZoom(false);
}

void DesktopTabObserver::DidToggleFullscreenModeForTab(bool entered_fullscreen,
                                                       bool) {
  if (entered_fullscreen == fullscreen_) {
    return;
  }
  fullscreen_ = entered_fullscreen;
  base::DictValue data;
  data.Set("fullscreen", entered_fullscreen);
  Send("fullscreen", std::move(data));
}

void DesktopTabObserver::WebContentsDestroyed() {
  SetDevToolsOpen(false);
  media_session_receiver_.reset();
  media_session_sample_ = {};
  media_position_.reset();
  last_now_playing_.reset();
  StopWatchingKeys();
  audible_subscription_ = {};
  favicon_observation_.Reset();
  if (auto* popups = LivePopups()) {
    popups->manager()->RemoveObserver(this);
  }
  popups_ = nullptr;
  if (zoom_) {
    zoom_->RemoveObserver(this);
    zoom_ = nullptr;
  }
  if (find_helper_) {
    find_helper_->RemoveObserver(this);
    find_helper_ = nullptr;
  }
  if (delegate_.tab_destroyed) {
    delegate_.tab_destroyed.Run(this);
  }
  weak_factory_.InvalidateWeakPtrs();
}

void DesktopTabObserver::BeforeUnloadFired(bool proceed) {
  if (close_step_ == CloseStep::kOpen) {
    return;
  }
  if (proceed) {
    close_step_ = CloseStep::kUnloading;
    return;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&DesktopTabObserver::StartUnload,
                                weak_factory_.GetWeakPtr()));
}

void DesktopTabObserver::RenderFrameCreated(content::RenderFrameHost* frame) {
  if (delegate_.watch_escape_shortcut) {
    WatchKeysOf(frame);
  }
  if (!frame->GetParentOrOuterDocument() && delegate_.renderer_ready) {
    delegate_.renderer_ready.Run(frame);
  }
}

void DesktopTabObserver::RenderFrameHostChanged(
    content::RenderFrameHost*,
    content::RenderFrameHost* new_host) {
  if (delegate_.watch_escape_shortcut) {
    WatchKeysOf(new_host);
  }
}

void DesktopTabObserver::OnInputEventAck(
    const content::RenderWidgetHost&,
    blink::mojom::InputEventResultSource,
    blink::mojom::InputEventResultState state,
    const blink::WebInputEvent& event) {
  if (!delegate_.watch_escape_shortcut ||
      event.GetType() != blink::WebInputEvent::Type::kRawKeyDown ||
      (event.GetModifiers() & blink::WebInputEvent::kKeyModifiers) ||
      static_cast<const blink::WebKeyboardEvent&>(event).windows_key_code !=
          ui::VKEY_ESCAPE ||
      (state != blink::mojom::InputEventResultState::kNotConsumed &&
       state != blink::mojom::InputEventResultState::kNoConsumerExists)) {
    return;
  }
  base::DictValue data;
  data.Set("command", "escape");
  Send("command", std::move(data));
}

void DesktopTabObserver::RenderWidgetHostDestroyed(
    content::RenderWidgetHost* widget_host) {
  auto found = std::ranges::find(key_widgets_, widget_host);
  if (found == key_widgets_.end()) {
    return;
  }
  key_widgets_.erase(found);
  widget_host->RemoveInputEventObserver(this);
  widget_host->RemoveObserver(this);
}

void DesktopTabObserver::WatchKeys() {
  content::WebContents* contents = web_contents();
  content::RenderFrameHost* frame =
      contents ? contents->GetPrimaryMainFrame() : nullptr;
  if (!frame) {
    return;
  }
  frame->ForEachRenderFrameHost(
      [this](content::RenderFrameHost* child) { WatchKeysOf(child); });
}

void DesktopTabObserver::WatchKeysOf(content::RenderFrameHost* frame) {
  content::RenderWidgetHost* widget =
      frame ? frame->GetRenderWidgetHost() : nullptr;
  if (!widget || std::ranges::find(key_widgets_, widget) != key_widgets_.end()) {
    return;
  }
  key_widgets_.push_back(widget);
  widget->AddInputEventObserver(this);
  widget->AddObserver(this);
}

void DesktopTabObserver::StopWatchingKeys() {
  std::vector<raw_ptr<content::RenderWidgetHost>> widgets =
      std::move(key_widgets_);
  key_widgets_.clear();
  for (content::RenderWidgetHost* widget : widgets) {
    widget->RemoveInputEventObserver(this);
    widget->RemoveObserver(this);
  }
}

void DesktopTabObserver::StartUnload() {
  if (close_step_ == CloseStep::kUnloading) {
    return;
  }
  close_step_ = CloseStep::kUnloading;
  web_contents()->ClosePage();
}

void DesktopTabObserver::EnforceCloseDeadline(bool unload_given) {
  if (unload_given) {
    if (delegate_.delete_closed_tab) {
      delegate_.delete_closed_tab.Run(web_contents());
    }
    return;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE,
      base::BindOnce(&DesktopTabObserver::EnforceCloseDeadline,
                     weak_factory_.GetWeakPtr(), true),
      base::Seconds(2));
  StartUnload();
}

void DesktopTabObserver::OnFaviconUpdated(favicon::FaviconDriver*,
                                      NotificationIconType,
                                      const GURL& icon_url,
                                      bool,
                                      const gfx::Image&) {
  base::DictValue data;
  base::ListValue urls;
  if (icon_url.is_valid()) {
    data.Set("url", icon_url.spec());
    urls.Append(icon_url.spec());
  } else {
    data.Set("url", "");
  }
  data.Set("urls", std::move(urls));
  Send("favicon", std::move(data));
}

void DesktopTabObserver::OnFindResultAvailable(content::WebContents*) {
  if (!find_helper_) {
    return;
  }
  const find_in_page::FindNotificationDetails& result =
      find_helper_->find_result();
  base::DictValue data;
  data.Set("count", result.number_of_matches());
  data.Set("active", result.active_match_ordinal());
  data.Set("final", result.final_update());
  Send("find", std::move(data));
}

void DesktopTabObserver::OnFindTabHelperDestroyed(find_in_page::FindTabHelper* helper) {
  helper->RemoveObserver(this);
  find_helper_ = nullptr;
}

void DesktopTabObserver::OnZoomChanged(
    const zoom::ZoomController::ZoomChangedEventData& data) {
  if (data.web_contents == web_contents()) {
    SendZoom(false);
  }
}

void DesktopTabObserver::OnZoomControllerDestroyed(zoom::ZoomController* controller) {
  controller->RemoveObserver(this);
  zoom_ = nullptr;
}

void DesktopTabObserver::BlockedUrlAdded(int32_t popup_id, const GURL& url) {
  base::DictValue popup;
  popup.Set("id", base::NumberToString(popup_id));
  popup.Set("url", url.spec());
  popup.Set("origin", ardia::OriginOf(web_contents()->GetLastCommittedURL()));
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&DesktopTabObserver::SendBlockedPopup,
                                weak_factory_.GetWeakPtr(), popup_id,
                                std::move(popup)));
}

GURL DesktopTabObserver::CommittedPageURL(content::WebContents* contents) {
  content::NavigationEntry* committed =
      contents->GetController().GetLastCommittedEntry();
  if (!committed || committed->IsInitialEntry()) {
    return GURL();
  }
  DesktopTabObserver* observer = FromWebContents(contents);
  if (observer && observer->IsOpeningBlank(committed)) {
    return GURL();
  }
  return committed->GetURL();
}

double DesktopTabObserver::ZoomFactor(content::WebContents* contents) {
  if (!contents) {
    return 1.0;
  }
  return blink::ZoomLevelToZoomFactor(
      zoom::ZoomController::GetZoomLevelForWebContents(contents));
}

void DesktopTabObserver::TargetURLChanged(const GURL& url) {
  base::DictValue data;
  data.Set("text", url.spec());
  Send("status", std::move(data));
}

void DesktopTabObserver::RendererUnresponsive(
    content::RenderWidgetHost* host,
    base::RepeatingClosure restarter) {
  if (host) {
    unresponsive_ = std::make_pair(host->GetProcess()->GetDeprecatedID(),
                                   host->GetRoutingID());
  }
  hang_monitor_restarter_ = std::move(restarter);
  Send("unresponsive", base::DictValue());
}

void DesktopTabObserver::RendererResponsive(content::RenderWidgetHost* host) {
  if (!unresponsive_ ||
      (host && *unresponsive_ != std::make_pair(host->GetProcess()->GetDeprecatedID(),
                                                host->GetRoutingID()))) {
    return;
  }
  unresponsive_.reset();
  hang_monitor_restarter_.Reset();
  Send("responsive", base::DictValue());
}

void DesktopTabObserver::ResolveUnresponsive(bool terminate) {
  content::RenderWidgetHost* host =
      unresponsive_ ? content::RenderWidgetHost::FromID(unresponsive_->first,
                                                         unresponsive_->second)
                    : nullptr;
  base::RepeatingClosure restarter = std::move(hang_monitor_restarter_);
  hang_monitor_restarter_.Reset();
  if (terminate) {
    unresponsive_.reset();
    if (host && host->GetProcess()->IsInitializedAndNotDead()) {
      host->GetProcess()->Shutdown(content::RESULT_CODE_HUNG);
    }
  } else if (restarter) {
    restarter.Run();
  }
}

}
