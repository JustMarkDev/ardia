// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/pip/ac_pip_window.h"

#include <algorithm>
#include <optional>
#include <utility>
#include <vector>

#include "base/functional/bind.h"
#include "chrome/browser/ardia/pip/ac_pip_controls.h"
#include "chrome/browser/ardia/pip/ac_pip_mac.h"
#include "chrome/browser/picture_in_picture/picture_in_picture_widget_fade_animator.h"
#include "chrome/browser/picture_in_picture/picture_in_picture_window_manager.h"
#include "chrome/browser/ui/color/chrome_color_id.h"
#include "chrome/browser/ui/views/overlay/constants.h"
#include "chrome/browser/ui/views/overlay/minimize_button.h"
#include "chrome/browser/ui/views/overlay/overlay_window_live_caption_button.h"
#include "chrome/browser/ui/views/overlay/simple_overlay_window_image_button.h"
#include "chrome/browser/ui/views/overlay/toggle_mute_button.h"
#include "ui/compositor/layer.h"
#include "ui/display/display.h"
#include "ui/display/screen.h"
#include "ui/events/event.h"
#include "ui/gfx/font_list.h"
#include "ui/gfx/geometry/resize_utils.h"
#include "ui/gfx/text_constants.h"
#include "ui/views/animation/ink_drop.h"
#include "ui/views/background.h"
#include "ui/views/controls/image_view.h"
#include "ui/views/controls/label.h"

#if BUILDFLAG(IS_MAC)
#include "chrome/browser/ardia/pip/ac_pip_glass_mac.h"
#include "components/vector_icons/vector_icons.h"
#include "ui/gfx/geometry/rect_conversions.h"
#endif

bool g_ardia_pip_close_pauses_video = false;

namespace {

constexpr base::TimeDelta kCloseFade = base::Milliseconds(100);
constexpr base::TimeDelta kHideFade = base::Milliseconds(70);
constexpr base::TimeDelta kSaveBoundsAfterMoves = base::Milliseconds(250);
constexpr int kSeekButtonSize = 40;
constexpr int kSeekButtonCenterOffset = 76;

gfx::Point PointerInWindow(const gfx::Rect& bounds) {
  return display::Screen::Get()->GetCursorScreenPoint() -
         bounds.OffsetFromOrigin();
}

void StyleSeekButton(SimpleOverlayWindowImageButton* button) {
  views::InkDrop::Get(button)->SetMode(views::InkDropHost::InkDropMode::OFF);
  button->SetSize({kSeekButtonSize, kSeekButtonSize});
}

template <typename T, typename U>
T* ReplaceView(raw_ptr<U>& view, std::unique_ptr<T> replacement) {
  U* old_view = std::exchange(view, nullptr);
  views::View* parent = old_view->parent();
  const size_t index = parent->GetIndexOf(old_view).value();
  parent->RemoveChildViewT(old_view);
  return parent->AddChildViewAt(std::move(replacement), index);
}

#if BUILDFLAG(IS_MAC)
void LeaveDrawingToGlass(views::View* view) {
  view->SetPaintToLayer();
  view->layer()->SetFillsBoundsOpaquely(false);
  view->layer()->SetOpacity(0);
}

gfx::Rect ToRect(const ardia_pip_glass::Box& box) {
  return gfx::ToEnclosingRect(gfx::RectF(box.x, box.y, box.width, box.height));
}
#endif

}

ArdiaVideoOverlayWindow::ArdiaVideoOverlayWindow(
    content::VideoPictureInPictureWindowController* controller)
    : VideoOverlayWindowViews(controller), ac_hide_fade_(kHideFade) {
  hide_controls_timer_.Start(
      FROM_HERE, hide_controls_timer_.GetCurrentDelay(),
      base::BindRepeating(
          &ArdiaVideoOverlayWindow::HideIdleControlsUnlessPointerOnControl,
          base::Unretained(this)));
  hide_controls_timer_.Stop();
}

ArdiaVideoOverlayWindow::~ArdiaVideoOverlayWindow() {
  SavePendingBounds();
}

void ArdiaVideoOverlayWindow::SetUpViews() {
  VideoOverlayWindowViews::SetUpViews();

  controls_scrim_view_->SetBackground(
      views::CreateSolidBackground(SkColorSetA(SK_ColorBLACK, 0x5A)));
  controls_top_scrim_view_->SetBackground(nullptr);
  controls_bottom_scrim_view_->SetBackground(nullptr);

  origin_->SetFontList(gfx::FontList().DeriveWithSizeDelta(
      13 - gfx::FontList().GetFontSize()));
  origin_->SetEnabledColor(kColorPipWindowForeground);
  origin_->SetHorizontalAlignment(gfx::ALIGN_CENTER);

  back_to_tab_button_ = ReplaceView(
      back_to_tab_button_,
      std::make_unique<ArdiaBackToTabButton>(base::BindRepeating(
          [](ArdiaVideoOverlayWindow* window) {
            if (!window->CanHandleInput()) {
              return;
            }
            PictureInPictureWindowManager::GetInstance()
                ->ExitPictureInPictureViaWindowUi(
                    PictureInPictureWindowManager::UiBehavior::
                        kCloseWindowAndFocusOpener);
          },
          base::Unretained(this))));
  close_controls_view_ = ReplaceView(
      close_controls_view_,
      std::make_unique<ArdiaCloseButton>(base::BindRepeating(
          &ArdiaVideoOverlayWindow::OnCloseButtonPressed,
          base::Unretained(this))));
  auto play_pause = std::make_unique<ArdiaPlaybackButton>(base::BindRepeating(
      [](ArdiaVideoOverlayWindow* window) {
        window->TogglePlayPause();
        window->PushGlassState();
      },
      base::Unretained(this)));
  play_pause->SetSize({kCenterButtonSize, kCenterButtonSize});
  play_pause_controls_view_ =
      ReplaceView(play_pause_controls_view_, std::move(play_pause));
#if BUILDFLAG(IS_MAC)
  auto replace_seek_button = [this](auto& button, auto action,
                                    const gfx::VectorIcon& icon) {
    auto replacement = std::make_unique<ArdiaSeekButton>(
        base::BindRepeating(action, base::Unretained(this)), icon,
        button->GetTooltipText());
    button = ReplaceView(button, std::move(replacement));
  };
  replace_seek_button(replay_10_seconds_button_,
                      &VideoOverlayWindowViews::Replay10Seconds,
                      vector_icons::kReplay10Icon);
  replace_seek_button(forward_10_seconds_button_,
                      &VideoOverlayWindowViews::Forward10Seconds,
                      vector_icons::kForward10Icon);
#endif
  StyleSeekButton(replay_10_seconds_button_.get());
  StyleSeekButton(forward_10_seconds_button_.get());

  ac_progress_bar_ = playback_controls_container_view_->AddChildViewAt(
      std::make_unique<ArdiaProgressBar>(base::BindRepeating(
          &VideoOverlayWindowViews::SeekForProgressBarInteraction,
          base::Unretained(this))),
      playback_controls_container_view_->GetIndexOf(progress_view_).value() +
          1);
  ac_progress_bar_->SetChangedCallback(base::BindRepeating(
      &ArdiaVideoOverlayWindow::PushGlassState, base::Unretained(this)));

#if BUILDFLAG(IS_MAC)
  controls_scrim_view_->SetBackground(nullptr);
  for (views::View* control :
       {static_cast<views::View*>(back_to_tab_button_.get()),
        static_cast<views::View*>(close_controls_view_.get()),
        static_cast<views::View*>(play_pause_controls_view_.get()),
        static_cast<views::View*>(replay_10_seconds_button_.get()),
        static_cast<views::View*>(forward_10_seconds_button_.get()),
        static_cast<views::View*>(ac_progress_bar_.get())}) {
    LeaveDrawingToGlass(control);
  }
#endif
}

void ArdiaVideoOverlayWindow::OnUpdateControlsBounds() {
  VideoOverlayWindowViews::OnUpdateControlsBounds();

  const gfx::Size size = GetBounds().size();
  constexpr int kMargin = kArdiaPipButtonMargin;
  constexpr int kButton = kArdiaPipButtonSize;

  title_view_->SetBoundsRect({0, 0, size.width(), kMargin + kButton});
  favicon_view_->SetVisible(false);
  constexpr int kOriginX = kMargin + kButton + 8;
  origin_->SetBoundsRect({kOriginX, kMargin - 1,
                          std::max(0, size.width() - 2 * kOriginX), kButton});

  minimize_button_->SetVisible(false);
#if BUILDFLAG(IS_MAC)
  ac_glass_layout_ = ardia_pip_glass::LayoutFor(
      size.width(), size.height(), is_live_,
      position_.duration().is_max() ? 0 : position_.duration().InSecondsF());
  const auto& layout = ac_glass_layout_;
  origin_->SetVisible(false);
  close_controls_view_->SetBoundsRect(ToRect(layout.close));
  back_to_tab_button_->SetBoundsRect(ToRect(layout.back_to_tab));
#else
  static_cast<ArdiaBackToTabButton*>(back_to_tab_button_.get())
      ->Place(size);
  static_cast<ArdiaCloseButton*>(close_controls_view_.get())->Place(size);
#endif

  if (vc_controls_container_view_->GetVisible()) {
    PushGlassState();
    return;
  }

#if BUILDFLAG(IS_MAC)
  play_pause_controls_view_->SetBoundsRect(ToRect(layout.play_pause));
  if (!layout.shows_skip) {
    replay_10_seconds_button_->SetVisible(false);
    forward_10_seconds_button_->SetVisible(false);
  }
  ac_progress_bar_->SetBoundsRect(ToRect(layout.scrub));
  ac_progress_bar_->SetTrack(0, layout.track.width);
  ac_progress_bar_->SetVisible(layout.shows_timeline);
#else
  const gfx::Point center(size.width() / 2, (size.height() + 1) / 2);
  play_pause_controls_view_->SetPosition(
      {center.x() - kCenterButtonSize / 2, center.y() - kCenterButtonSize / 2});
  replay_10_seconds_button_->SetPosition(
      {center.x() - kSeekButtonCenterOffset - kSeekButtonSize / 2,
       center.y() - kSeekButtonSize / 2});
  forward_10_seconds_button_->SetPosition(
      {center.x() + kSeekButtonCenterOffset - kSeekButtonSize / 2,
       center.y() - kSeekButtonSize / 2});
  ac_progress_bar_->Place(size);
  ac_progress_bar_->SetVisible(!is_live_);
#endif
  progress_view_->SetVisible(false);
  timestamp_->SetVisible(false);
  live_status_->SetVisible(false);
  live_caption_button_->SetVisible(false);
  if (toggle_mute_button_) {
    toggle_mute_button_->SetVisible(false);
  }
  previous_track_controls_view_->SetVisible(false);
  next_track_controls_view_->SetVisible(false);
  PushGlassState();
}

void ArdiaVideoOverlayWindow::UpdateControlsVisibility(
    bool is_visible,
    bool should_animate) {
  force_title_and_scrim_visible_ =
      !IsOverlayViewShown() && force_controls_visible_.value_or(is_visible);

  const OverlayControlsFadeAnimation* title_fade =
      title_and_top_scrim_fade_animation_.get();
  const OverlayControlsFadeAnimation* controls_fade = fade_animation_.get();
  VideoOverlayWindowViews::UpdateControlsVisibility(is_visible,
                                                    should_animate);

  if (title_and_top_scrim_fade_animation_ &&
      title_and_top_scrim_fade_animation_.get() != title_fade) {
    title_and_top_scrim_fade_animation_ =
        std::make_unique<ArdiaControlsFadeAnimation>(
            std::vector<raw_ptr<views::View>>{title_view_,
                                              controls_top_scrim_view_},
            title_and_top_scrim_fade_animation_->type());
    title_and_top_scrim_fade_animation_->Start();
  }
  if (fade_animation_ && fade_animation_.get() != controls_fade) {
    fade_animation_ = std::make_unique<ArdiaControlsFadeAnimation>(
        std::vector<raw_ptr<views::View>>{controls_container_view_,
                                          controls_scrim_view_,
                                          controls_bottom_scrim_view_},
        fade_animation_->type());
    fade_animation_->Start();
  }
#if BUILDFLAG(IS_MAC)
  ac_controls_shown_ =
      !IsOverlayViewShown() && force_controls_visible_.value_or(is_visible);
  ac_controls_animate_ = should_animate;
  PushGlassState();
#endif
}

gfx::Rect ArdiaVideoOverlayWindow::GetProgressViewBounds() {
  return ac_progress_bar_->GetVisible() ? ac_progress_bar_->GetMirroredBounds()
                                        : gfx::Rect();
}

void ArdiaVideoOverlayWindow::SetMediaPosition(
    const media_session::MediaPosition& position) {
  [[maybe_unused]] const base::TimeDelta duration = position_.duration();
  VideoOverlayWindowViews::SetMediaPosition(position);
  ac_progress_bar_->SetMediaPosition(position);
#if BUILDFLAG(IS_MAC)
  if (position.duration() != duration) {
    OnUpdateControlsBounds();
  }
#endif
  PushGlassState();
}

void ArdiaVideoOverlayWindow::SetPlaybackState(PlaybackState playback_state) {
  VideoOverlayWindowViews::SetPlaybackState(playback_state);
  PushGlassState();
}

void ArdiaVideoOverlayWindow::UpdateNaturalSize(const gfx::Size& natural_size) {
  VideoOverlayWindowViews::UpdateNaturalSize(natural_size);
#if BUILDFLAG(IS_LINUX)
  ResizeArdiaPictureInPicture(this);
#endif
}

void ArdiaVideoOverlayWindow::FitVideo() {
  UpdateNaturalSize(natural_size_);
}

void ArdiaVideoOverlayWindow::PushGlassState() {
#if BUILDFLAG(IS_MAC)
  if (!ac_progress_bar_) {
    return;
  }
  if (!ac_glass_) {
    ac_glass_ = ArdiaPipGlass::Create(GetNativeWindow());
    if (!ac_glass_) {
      return;
    }
  }
  const gfx::Rect bounds = GetBounds();
  ArdiaPipGlassState state;
  state.width = bounds.width();
  state.height = bounds.height();
  state.shown = ac_controls_shown_;
  state.animate = ac_controls_animate_;
  state.centre_controls = !vc_controls_container_view_->GetVisible() &&
                          playback_controls_container_view_->GetVisible();
  state.play_pause = play_pause_controls_view_->GetVisible();
  state.timeline = ac_progress_bar_->GetVisible();
  state.live = is_live_;
  const PlaybackState playback =
      static_cast<ArdiaPlaybackButton*>(play_pause_controls_view_.get())
          ->playback_state();
  state.playback = playback == kPlaying ? ArdiaPipGlassState::Playback::kPlaying
                   : playback == kEndOfVideo
                       ? ArdiaPipGlassState::Playback::kEnded
                       : ArdiaPipGlassState::Playback::kPaused;
  const base::TimeDelta duration = position_.duration();
  if (duration.is_positive() && !duration.is_max()) {
    state.duration = duration.InSecondsF();
    state.position = position_.GetPosition().InSecondsF();
    state.rate = position_.playback_rate();
  }
  state.scrub_fraction = ac_progress_bar_->drag_fraction();
  const gfx::Point pointer = PointerInWindow(bounds);
  state.expand_track =
      state.shown && state.centre_controls && state.timeline &&
      (ac_progress_bar_->dragging() ||
       ac_glass_layout_.scrub.Contains(pointer.x(), pointer.y()));
  state.show_details = state.shown && state.centre_controls &&
                       (state.scrub_fraction ||
                        ac_glass_layout_.DetailsAt(pointer.x(), pointer.y()) ||
                        replay_10_seconds_button_->HasFocus() ||
                        forward_10_seconds_button_->HasFocus());
  state.replay = replay_10_seconds_button_->GetVisible();
  state.forward = forward_10_seconds_button_->GetVisible();
  replay_10_seconds_button_->SetBoundsRect(
      state.show_details && state.replay ? ToRect(ac_glass_layout_.replay)
                                         : gfx::Rect());
  forward_10_seconds_button_->SetBoundsRect(
      state.show_details && state.forward ? ToRect(ac_glass_layout_.forward)
                                          : gfx::Rect());
  ac_glass_->Update(state);
#endif
}

gfx::Rect ArdiaVideoOverlayWindow::GetWorkAreaForWindow() const {
  if (ac_opening_work_area_ && !views::Widget::IsVisible()) {
    return *ac_opening_work_area_;
  }
  return VideoOverlayWindowViews::GetWorkAreaForWindow();
}

gfx::Rect ArdiaVideoOverlayWindow::CalculateAndUpdateWindowBounds() {
  ac_opening_work_area_.reset();
  std::optional<gfx::Rect> saved;
  if (!has_been_shown_ || !views::Widget::IsVisible()) {
    saved = LoadArdiaPictureInPictureBounds();
    if (!saved && has_been_shown_) {
      saved = GetBounds();
    }
  }
  if (saved && !saved->IsEmpty()) {
    display::Screen* screen = display::Screen::Get();
    const bool on_a_display = std::ranges::any_of(
        screen->GetAllDisplays(), [&](const display::Display& display) {
          return display.bounds().Intersects(*saved);
        });
    const gfx::Rect work_area =
        on_a_display ? screen->GetDisplayMatching(*saved).work_area()
                     : screen->GetPrimaryDisplay().work_area();
    ac_opening_work_area_ = work_area;
    UpdateMaxSize(work_area);
    gfx::Rect rect = *saved;
    gfx::Size size = rect.size();
    size.SetToMin(max_size_);
    size.SetToMax(GetMinimumSize());
    rect.set_size(size);
    if (!natural_size_.IsEmpty()) {
      const gfx::Point center = rect.CenterPoint();
      const bool left = center.x() < work_area.CenterPoint().x();
      const bool top = center.y() < work_area.CenterPoint().y();
      const gfx::ResizeEdge edge =
          top ? (left ? gfx::ResizeEdge::kBottomRight
                      : gfx::ResizeEdge::kBottomLeft)
              : (left ? gfx::ResizeEdge::kTopRight
                      : gfx::ResizeEdge::kTopLeft);
      gfx::SizeRectToAspectRatio(
          edge,
          static_cast<float>(natural_size_.width()) / natural_size_.height(),
          GetMinimumSize(), max_size_, &rect);
      UpdateLayerBoundsWithLetterboxing(rect.size());
    }
    if (!on_a_display) {
      const int margin = (work_area.width() - rect.width() +
                          work_area.height() - rect.height()) /
                         2 * 0.02;
      rect.set_origin({work_area.right() - rect.width() - margin,
                       work_area.bottom() - rect.height() - margin});
    }
    rect.AdjustToFit(work_area);
    return rect;
  }
  return VideoOverlayWindowViews::CalculateAndUpdateWindowBounds();
}

void ArdiaVideoOverlayWindow::SetForcedTucking(bool tuck) {}

void ArdiaVideoOverlayWindow::ShowInactive() {
  ac_hide_timer_.Stop();
  GetRootView()->SetCanProcessEventsWithinSubtree(true);
  ResetArdiaPictureInPictureFade(GetNativeWindow());
  SetVisibilityChangedAnimationsEnabled(false);
  SetOpacity(1.0f);
  views::Widget::ShowInactive();
  VideoOverlayWindowViews::ShowInactive();
  if (fade_animator_) {
    fade_animator_->CancelAndReset();
  }
  SetOpacity(1.0f);
}

void ArdiaVideoOverlayWindow::Hide() {
  GetRootView()->SetCanProcessEventsWithinSubtree(false);
  hide_controls_timer_.Stop();
  OnMouseCaptureLost();
  ReleaseCapture();
  SavePendingBounds();
  RemoveOverlayViewIfExists();
  if (fade_animator_) {
    fade_animator_->CancelAndReset();
  }
  const base::TimeDelta fade = std::exchange(ac_hide_fade_, kHideFade);
  if (views::Widget::IsVisible() && fade.is_positive()) {
    if (!ac_hide_timer_.IsRunning()) {
      FadeOutArdiaPictureInPicture(GetNativeWindow(), fade);
      ac_hide_timer_.Start(
          FROM_HERE, fade,
          base::BindOnce(&ArdiaVideoOverlayWindow::FinishHide,
                         base::Unretained(this)));
    }
  } else {
    ac_hide_timer_.Stop();
    views::Widget::Hide();
  }
  MaybeUnregisterFrameSinkHierarchy();
  PictureInPictureWindowManager::GetInstance()->OnPictureInPictureWindowHidden(
      this);
}

void ArdiaVideoOverlayWindow::FinishHide() {
  views::Widget::Hide();
}

bool ArdiaVideoOverlayWindow::CanHandleInput() const {
  return !IsClosed() && views::Widget::IsVisible() &&
         GetRootView()->GetCanProcessEventsWithinSubtree() &&
         controller_->GetWebContents() && controller_->GetOrigin().has_value();
}

void ArdiaVideoOverlayWindow::OnMouseEvent(ui::MouseEvent* event) {
  if (!CanHandleInput()) {
    OnMouseCaptureLost();
    ReleaseCapture();
    event->SetHandled();
    return;
  }
  VideoOverlayWindowViews::OnMouseEvent(event);
}

void ArdiaVideoOverlayWindow::OnKeyEvent(ui::KeyEvent* event) {
  if (!CanHandleInput()) {
    event->SetHandled();
    return;
  }
  VideoOverlayWindowViews::OnKeyEvent(event);
}

void ArdiaVideoOverlayWindow::OnGestureEvent(ui::GestureEvent* event) {
  if (!CanHandleInput()) {
    event->SetHandled();
    return;
  }
  VideoOverlayWindowViews::OnGestureEvent(event);
}

void ArdiaVideoOverlayWindow::OnScrollEvent(ui::ScrollEvent* event) {
  if (!CanHandleInput()) {
    event->SetHandled();
    return;
  }
  VideoOverlayWindowViews::OnScrollEvent(event);
}

void ArdiaVideoOverlayWindow::OnCloseButtonPressed() {
  if (!CanHandleInput()) {
    return;
  }
  ac_hide_fade_ = kCloseFade;
  if (g_ardia_pip_close_pauses_video) {
    CloseAndPauseIfAvailable();
    return;
  }
  PictureInPictureWindowManager::GetInstance()->ExitPictureInPictureViaWindowUi(
      PictureInPictureWindowManager::UiBehavior::kCloseWindowOnly);
}

void ArdiaVideoOverlayWindow::HideIdleControlsUnlessPointerOnControl() {
  const gfx::Point pointer = PointerInWindow(GetBounds());
  const views::View* controls[] = {
      back_to_tab_button_.get(),        close_controls_view_.get(),
      play_pause_controls_view_.get(),  replay_10_seconds_button_.get(),
      forward_10_seconds_button_.get(), ac_progress_bar_.get()};
  for (const views::View* control : controls) {
    if (control->GetVisible() &&
        control->GetMirroredBounds().Contains(pointer)) {
      return;
    }
  }
  UpdateControlsVisibility(false, true);
}

void ArdiaVideoOverlayWindow::OnNativeWidgetDestroyed() {
  SavePendingBounds();
  views::Widget::OnNativeWidgetDestroyed();
  const bool should_pause_video = false;
  controller_->OnWindowDestroyed(should_pause_video);
}

void ArdiaVideoOverlayWindow::OnNativeWidgetMove() {
  VideoOverlayWindowViews::OnNativeWidgetMove();
  MaybeSaveBounds();
}

void ArdiaVideoOverlayWindow::OnNativeWidgetSizeChanged(
    const gfx::Size& new_size) {
  VideoOverlayWindowViews::OnNativeWidgetSizeChanged(new_size);
  MaybeSaveBounds();
}

void ArdiaVideoOverlayWindow::MaybeSaveBounds() {
  if (has_been_shown_ && !is_tucking_forced_ && views::Widget::IsVisible() &&
      !ac_hide_timer_.IsRunning()) {
    ac_pending_bounds_ = GetBounds();
    ac_save_bounds_timer_.Start(
        FROM_HERE, kSaveBoundsAfterMoves,
        base::BindOnce(&ArdiaVideoOverlayWindow::SavePendingBounds,
                       base::Unretained(this)));
  }
}

void ArdiaVideoOverlayWindow::SavePendingBounds() {
  ac_save_bounds_timer_.Stop();
  if (const std::optional<gfx::Rect> bounds =
          std::exchange(ac_pending_bounds_, std::nullopt)) {
    SaveArdiaPictureInPictureBounds(*bounds);
  }
}

std::unique_ptr<VideoOverlayWindowViews> NewArdiaVideoOverlayWindow(
    content::VideoPictureInPictureWindowController* controller) {
  return std::make_unique<ArdiaVideoOverlayWindow>(controller);
}
