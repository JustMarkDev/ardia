#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <functional>
#include <optional>
#include <string_view>
#include <utility>

namespace ui {
enum Phase { Press, Drag, Release };
struct MouseEvent {
  Phase phase;
  bool IsOnlyLeftMouseButton() const { return true; }
  int x() const { return 50; }
  void SetHandled() {}
};
using KeyEvent = MouseEvent;
using GestureEvent = MouseEvent;
using ScrollEvent = MouseEvent;
}

namespace base {
double Seconds(double n) { return n; }
struct TimeDelta {
  int ms;
  bool is_positive() const { return ms > 0; }
};
template <class T> T* Unretained(T* value) { return value; }
auto BindOnce(auto method, auto* target) { return std::bind_front(method, target); }
struct Timer {
  std::function<void()> pending;
  bool IsRunning() const { return !!pending; }
  void Stop() { pending = {}; }
  void Start(int, TimeDelta, std::function<void()> task) { pending = std::move(task); }
  void Fire() { if (pending) std::exchange(pending, {})(); }
};
}

constexpr int FROM_HERE = 0;
constexpr double kSeekTime = 10;
constexpr base::TimeDelta kCloseFade{100};
bool g_ardia_pip_close_pauses_video = false;
constexpr base::TimeDelta kHideFade{70};
struct ArdiaProgressBar {
  bool dragging_ = false;
  std::optional<double> drag_fraction_;
  struct Seek {
    std::function<void(double)> callback;
    void Run(double fraction) { callback(fraction); }
  } seek_;
  double FractionAt(int x) { return x / 100.0; }
  void SchedulePaint() {}
  void Changed() { SchedulePaint(); }
  bool OnMousePressed(const ui::MouseEvent&);
  bool OnMouseDragged(const ui::MouseEvent&);
  void OnMouseReleased(const ui::MouseEvent&);
  void OnMouseCaptureLost();
};

#include "progress.inc"

struct Position {
  double GetPosition() const { return 15; }
  double duration() const { return 60; }
};
struct Button {
  void SetPlaybackState(int) {}
};
struct Controller {
  int calls = 0;
  bool TogglePlayPause() { ++calls; return true; }
  void SeekTo(double) { ++calls; }
  bool GetMuteStatus() const { return false; }
  void RequestMute(bool) { ++calls; }
  std::optional<int> origin = 1;
  auto GetOrigin() { return origin; }
  Controller* GetWebContents() { return this; }
};

struct PictureInPictureWindowManager {
  enum class UiBehavior { kCloseWindowAndFocusOpener, kCloseWindowOnly };
  int exits = 0;
  void ExitPictureInPictureViaWindowUi(UiBehavior) { ++exits; }
  static PictureInPictureWindowManager* GetInstance() {
    static PictureInPictureWindowManager manager;
    return &manager;
  }
  void OnPictureInPictureWindowHidden(void*) {}
};

namespace views {
struct Widget {
  bool visible = false;
  bool enabled = true;
  bool capture = false;
  bool pressed = false;
  std::string_view control;
  ArdiaProgressBar progress;
  Widget* GetRootView() { return this; }
  const Widget* GetRootView() const { return this; }
  void SetCanProcessEventsWithinSubtree(bool value) { enabled = value; }
  bool GetCanProcessEventsWithinSubtree() const { return enabled; }
  bool IsVisible() const { return visible; }
  bool IsClosed() const { return false; }
  void ShowInactive() { visible = true; }
  void Hide() { visible = false; }
  void OnMouseCaptureLost() {
    if (pressed && control == "seek") progress.OnMouseCaptureLost();
    pressed = false;
  }
  void ReleaseCapture() { capture = false; }
  void SetVisibilityChangedAnimationsEnabled(bool) {}
  void SetOpacity(float) {}
  Widget* GetNativeWindow() { return this; }
};
}

void ResetArdiaPictureInPictureFade(views::Widget*) {}
void FadeOutArdiaPictureInPicture(views::Widget*, base::TimeDelta) {}

struct VideoOverlayWindowViews : views::Widget {
  virtual bool CanHandleInput() const { return true; }
  virtual void Activate() = 0;
  enum State { kPlaying, kPaused };
  Position position_;
  Button play;
  Button* play_pause_controls_view_ = &play;
  int other = 0;
#include "playback.inc"
  void CloseAndPauseIfAvailable() { ++other; }
  Controller session;
  Controller* controller_ = &session;
  void OnMouseEvent(ui::MouseEvent* event) {
    if (event->phase == ui::Press && enabled) {
      capture = pressed = true;
      if (control == "seek") progress.OnMousePressed(*event);
    } else if (event->phase == ui::Drag && pressed && control == "seek") {
      progress.OnMouseDragged(*event);
    } else if (event->phase == ui::Release && pressed) {
      capture = pressed = false;
      if (control == "seek") progress.OnMouseReleased(*event);
      else Activate();
    }
  }
  void OnKeyEvent(ui::KeyEvent*) { ++other; }
  void OnGestureEvent(ui::GestureEvent*) { ++other; }
  void OnScrollEvent(ui::ScrollEvent*) { ++other; }
};

struct ArdiaVideoOverlayWindow : VideoOverlayWindowViews {
  struct Animator { void CancelAndReset() {} };
  Animator* fade_animator_ = nullptr;
  base::Timer ac_hide_timer_, hide_controls_timer_;
  base::TimeDelta ac_hide_fade_ = kHideFade;
  void SavePendingBounds() {}
  void RemoveOverlayViewIfExists() {}
  void MaybeUnregisterFrameSinkHierarchy() {}
  void Send(ui::Phase phase) {
    ui::MouseEvent event{phase};
    OnMouseEvent(&event);
  }
  ArdiaVideoOverlayWindow() {
    progress.seek_.callback = [this](double fraction) { SeekForProgressBarInteraction(fraction); };
  }
  void Activate() {
#include "buttons.inc"
    if (control == "play") TogglePlayPause();
    if (control == "forward") Forward10Seconds();
    if (control == "replay") Replay10Seconds();
    if (control == "seek") SeekForProgressBarInteraction(0.5);
    if (control == "close") OnCloseButtonPressed();
    if (control == "back") back(this);
    if (control == "mute") mute(this);
  }
  int calls() const { return session.calls + PictureInPictureWindowManager::GetInstance()->exits + other; }
#include "overlay.inc"
};

void Require(bool condition) {
  if (!condition) std::exit(1);
}

int main(int argc, char** argv) {
  Require(argc == 3);
  ArdiaVideoOverlayWindow window;
  window.control = argv[1];
  const std::string_view scenario = argv[2];
  window.ShowInactive();
  if (scenario != "during" && scenario != "before-reset") {
    window.Send(ui::Press);
    window.Send(ui::Drag);
  }
  if (scenario != "player-gone") {
    window.Hide();
    Require(window.visible && window.ac_hide_timer_.IsRunning());
  }
  if (scenario != "before-reset") window.session.origin.reset();
  if (scenario == "reopen") {
    window.session.origin = 2;
    window.ShowInactive();
    window.ac_hide_timer_.Fire();
    Require(window.visible && window.enabled);
  }
  if (scenario == "during" || scenario == "before-reset") window.Send(ui::Press);
  window.Send(ui::Drag);
  window.Send(ui::Release);
  if (window.calls()) std::fprintf(stderr, "%s %s dispatched %d stale action(s)\n", argv[1], argv[2], window.calls());
  Require(window.calls() == 0);
  if (window.control == "seek") {
    Require(!window.progress.OnMouseDragged({ui::Drag}));
    window.progress.OnMouseReleased({ui::Release});
    Require(window.calls() == 0);
  }
  if (scenario != "reopen") {
    Require(!window.CanHandleInput());
    window.Activate();
    Require(window.calls() == 0);
    ui::KeyEvent event{ui::Press};
    window.OnKeyEvent(&event);
    window.OnGestureEvent(&event);
    window.OnScrollEvent(&event);
    Require(window.calls() == 0);
    if (scenario == "player-gone") return 0;
    Require(!window.capture && !window.pressed && !window.progress.dragging_);
    window.ac_hide_timer_.Fire();
    Require(!window.visible);
    window.session.origin = 2;
    window.ShowInactive();
  }
  Require(window.CanHandleInput());
  window.Send(ui::Release);
  Require(window.calls() == 0);
  window.Send(ui::Press);
  window.Send(ui::Drag);
  window.Send(ui::Release);
  Require(window.calls() == 1);
}
