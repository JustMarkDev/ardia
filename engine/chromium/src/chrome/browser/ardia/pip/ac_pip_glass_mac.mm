// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/pip/ac_pip_glass_mac.h"

#import <Cocoa/Cocoa.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>

#include <algorithm>
#include <cmath>
#include <string>

#include "chrome/browser/ardia/pip/ac_pip_glass_controls_mac.h"
#include "chrome/browser/ardia/pip/ac_pip_glass_layout.h"

bool g_ardia_pip_glass = true;

namespace {

using ardia_pip_glass::Box;
using ardia_pip_glass::Layout;

using ardia_pip_glass::DisableActions;
using ardia_pip_glass::Material;

constexpr CGFloat kControlsLayerZ = 50;
constexpr NSTimeInterval kProgressTick = 1.0 / 15;
constexpr CGFloat kSkipCircleDrop = 1.0 / 24;

const void* const kKeepsActiveAppearanceKey = &kKeepsActiveAppearanceKey;

void AnswerActiveAppearance(Class window_class) {
  static NSMutableSet<Class>* answered = [NSMutableSet set];
  if (!window_class || [answered containsObject:window_class]) {
    return;
  }
  const SEL selector = NSSelectorFromString(@"_hasActiveAppearance");
  const Method inherited = class_getInstanceMethod(window_class, selector);
  if (!inherited) {
    return;
  }
  [answered addObject:window_class];
  auto original = reinterpret_cast<BOOL (*)(id, SEL)>(
      method_getImplementation(inherited));
  const IMP active = imp_implementationWithBlock(^BOOL(NSWindow* window) {
    return objc_getAssociatedObject(window, kKeepsActiveAppearanceKey) != nil ||
           original(window, selector);
  });
  if (!class_addMethod(window_class, selector, active,
                       method_getTypeEncoding(inherited))) {
    method_setImplementation(inherited, active);
  }
}

void KeepActiveAppearance(NSWindow* window, BOOL keep) {
  if (!window) {
    return;
  }
  if (keep) {
    AnswerActiveAppearance(window.class);
  }
  objc_setAssociatedObject(window, kKeepsActiveAppearanceKey,
                           keep ? @YES : nil,
                           OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}

BOOL GlassAvailable() {
  static const BOOL available =
      NSClassFromString(@"NSGlassEffectView") != nil &&
      [NSProcessInfo.processInfo
          isOperatingSystemAtLeastVersion:{26, 0, 0}];
  return available;
}

Material WantedMaterial() {
  const BOOL reduced_transparency = NSWorkspace.sharedWorkspace
                                        .accessibilityDisplayShouldReduceTransparency;
  return g_ardia_pip_glass && GlassAvailable() && !reduced_transparency
             ? Material::kGlass
             : Material::kVibrancy;
}

BOOL IncreasedContrast() {
  return NSWorkspace.sharedWorkspace.accessibilityDisplayShouldIncreaseContrast;
}

NSRect RectOf(const Box& box) {
  return NSMakeRect(box.x, box.y, box.width, box.height);
}

NSImage* Symbol(NSArray<NSString*>* names,
                CGFloat point_size,
                NSFontWeight weight) {
  NSImageSymbolConfiguration* configuration =
      [NSImageSymbolConfiguration configurationWithPointSize:point_size
                                                      weight:weight];
  for (NSString* name in names) {
    NSImage* image = [NSImage imageWithSystemSymbolName:name
                               accessibilityDescription:nil];
    if (image) {
      return [image imageWithSymbolConfiguration:configuration];
    }
  }
  return nil;
}


}

@interface ArdiaPipGlassView : NSView
- (void)update:(const ArdiaPipGlassState&)state;
@end

@implementation ArdiaPipGlassView {
  NSView* _glassScrim;
  NSView* _scrim;
  CAShapeLayer* _scrimCut;
  ArdiaPipGlassControl* _close;
  ArdiaPipGlassControl* _backToTab;
  ArdiaPipGlassControl* _playPause;
  ArdiaPipGlassControl* _replay;
  ArdiaPipGlassControl* _forward;
  ArdiaPipGlassTimeline* _timeline;
  ArdiaPipGlassState _state;
  Layout _layout;
  BOOL _hasState;
  BOOL _shown;
  CFTimeInterval _positionAt;
  NSTimer* _tick;
  id _pressMonitor;
  NSTrackingArea* _pointerArea;
  id _accessibilityObserver;
  __weak ArdiaPipGlassControl* _pressedControl;
}

- (instancetype)initWithFrame:(NSRect)frame {
  if ((self = [super initWithFrame:frame])) {
    self.wantsLayer = YES;
    self.layer.zPosition = kControlsLayerZ;
    self.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    self.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    self.accessibilityElement = NO;
    self.alphaValue = 0;
    _glassScrim = [[NSView alloc] initWithFrame:NSZeroRect];
    _glassScrim.wantsLayer = YES;
    _glassScrim.accessibilityElement = NO;
    [self addSubview:_glassScrim];
    _scrim = [[NSView alloc] initWithFrame:NSZeroRect];
    _scrim.wantsLayer = YES;
    _scrim.accessibilityElement = NO;
    _scrimCut = [CAShapeLayer layer];
    _scrimCut.fillRule = kCAFillRuleEvenOdd;
    _scrim.layer.mask = _scrimCut;
    [self addSubview:_scrim];
    _close = [self control];
    _backToTab = [self control];
    _replay = [self control];
    _forward = [self control];
    _playPause = [self control];
    _timeline = [[ArdiaPipGlassTimeline alloc] initWithFrame:NSZeroRect];
    [self addSubview:_timeline];
    __weak ArdiaPipGlassView* weak_self = self;
    _pressMonitor = [NSEvent
        addLocalMonitorForEventsMatchingMask:NSEventMaskLeftMouseDown |
                                             NSEventMaskLeftMouseUp
                                     handler:^NSEvent*(NSEvent* event) {
                                       [weak_self notePress:event];
                                       return event;
                                     }];
    _accessibilityObserver = [NSWorkspace.sharedWorkspace.notificationCenter
        addObserverForName:
            NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification
                    object:nil
                     queue:nil
                usingBlock:^(NSNotification*) {
                  [weak_self refreshMaterials];
                }];
  }
  return self;
}

- (void)dealloc {
  [_tick invalidate];
  if (_pressMonitor) {
    [NSEvent removeMonitor:_pressMonitor];
  }
  if (_accessibilityObserver) {
    [NSWorkspace.sharedWorkspace.notificationCenter
        removeObserver:_accessibilityObserver];
  }
}

- (ArdiaPipGlassControl*)control {
  ArdiaPipGlassControl* control =
      [[ArdiaPipGlassControl alloc] initWithFrame:NSZeroRect];
  [self addSubview:control];
  return control;
}

- (BOOL)isFlipped {
  return YES;
}

- (NSView*)hitTest:(NSPoint)point {
  return nil;
}

- (NSArray<ArdiaPipGlassControl*>*)buttons {
  return @[ _close, _backToTab, _replay, _forward, _playPause ];
}

- (NSArray<ArdiaPipGlassControl*>*)controls {
  return [[self buttons] arrayByAddingObject:_timeline];
}

- (void)updateTrackingAreas {
  [super updateTrackingAreas];
  if (_pointerArea) {
    return;
  }
  _pointerArea = [[NSTrackingArea alloc]
      initWithRect:NSZeroRect
           options:NSTrackingMouseMoved | NSTrackingMouseEnteredAndExited |
                   NSTrackingActiveAlways | NSTrackingInVisibleRect
             owner:self
          userInfo:nil];
  [self addTrackingArea:_pointerArea];
}

- (void)mouseEntered:(NSEvent*)event {
  [self hoverButton:[self buttonAt:event.locationInWindow]];
}

- (void)mouseMoved:(NSEvent*)event {
  [self hoverButton:[self buttonAt:event.locationInWindow]];
}

- (void)mouseExited:(NSEvent*)event {
  [self hoverButton:nil];
}

- (ArdiaPipGlassControl*)buttonAt:(NSPoint)window_point {
  if (!_shown) {
    return nil;
  }
  const NSPoint point = [self convertPoint:window_point fromView:nil];
  for (ArdiaPipGlassControl* button in [self buttons]) {
    if (!button.hidden && NSPointInRect(point, button.frame)) {
      return button;
    }
  }
  return nil;
}

- (void)hoverButton:(ArdiaPipGlassControl*)hovered {
  for (ArdiaPipGlassControl* button in [self buttons]) {
    button.hovered = button == hovered;
  }
}

- (void)hoverButtonUnderPointer {
  NSWindow* window = self.window;
  [self hoverButton:window ? [self buttonAt:window.mouseLocationOutsideOfEventStream]
                           : nil];
}

- (void)refreshMaterials {
  const Material material = WantedMaterial();
  const BOOL contrast = IncreasedContrast();
  for (ArdiaPipGlassControl* control in [self controls]) {
    [control useMaterial:material contrast:contrast];
  }
  const ardia_pip_glass::GlassLook look =
      ardia_pip_glass::LookFor(material == Material::kGlass, contrast);
  const CGFloat scrim = look.scrim;
  const CGFloat under_glass = look.under_glass_scrim;
  const CGFloat around_glass = 1 - (1 - scrim) / (1 - under_glass);
  DisableActions(^{
    self->_glassScrim.layer.backgroundColor =
        [NSColor colorWithWhite:0 alpha:under_glass].CGColor;
    self->_scrim.layer.backgroundColor =
        [NSColor colorWithWhite:0 alpha:around_glass].CGColor;
  });
}

- (void)notePress:(NSEvent*)event {
  if (event.window != self.window) {
    return;
  }
  if (event.type == NSEventTypeLeftMouseUp) {
    _pressedControl.pressed = NO;
    _pressedControl = nil;
    [self hoverButton:[self buttonAt:event.locationInWindow]];
    return;
  }
  ArdiaPipGlassControl* pressed = [self buttonAt:event.locationInWindow];
  for (ArdiaPipGlassControl* button in [self buttons]) {
    [button listenForPressesOn:button == pressed ? self.superview : nil];
  }
  _pressedControl = pressed;
  pressed.pressed = YES;
}

- (void)update:(const ArdiaPipGlassState&)state {
  const BOOL resized = !_hasState || state.width != _state.width ||
                       state.height != _state.height ||
                       state.duration != _state.duration ||
                       state.live != _state.live;
  _state = state;
  _hasState = YES;
  _positionAt = CACurrentMediaTime();
  [self refreshMaterials];
  if (resized) {
    _layout = ardia_pip_glass::LayoutFor(state.width, state.height, state.live,
                                         state.duration);
    [self place];
    [self hoverButtonUnderPointer];
  }
  [self showGlyphs];
  [self showProgress];
  [self showShown:state.shown animated:state.animate];
  [self scheduleTick];
}

- (void)place {
  const Layout& layout = _layout;
  const NSRect bounds = NSMakeRect(0, 0, _state.width, _state.height);
  _glassScrim.frame = bounds;
  _scrim.frame = bounds;
  _close.frame = RectOf(layout.close);
  _backToTab.frame = RectOf(layout.back_to_tab);
  _playPause.frame = RectOf(layout.play_pause);
  _replay.frame = RectOf(layout.replay);
  _forward.frame = RectOf(layout.forward);
  _timeline.frame = RectOf(layout.timeline);
  const NSPoint origin = NSMakePoint(layout.timeline.x, layout.timeline.y);
  auto local = [origin](const Box& box) {
    return NSMakeRect(box.x - origin.x, box.y - origin.y, box.width,
                      box.height);
  };
  [_timeline placeTrack:local(layout.track)
                elapsed:local(layout.elapsed)
              remaining:local(layout.remaining)
             showLabels:layout.shows_labels];
}

- (void)showGlyphs {
  const CGFloat scale = _layout.centre_scale;
  [_close setGlyph:Symbol(@[ @"xmark" ], 15, NSFontWeightSemibold)];
  [_backToTab setGlyph:Symbol(@[ @"pip.exit", @"arrow.up.left.square" ], 16,
                              NSFontWeightMedium)];
  NSArray<NSString*>* centre =
      _state.playback == ArdiaPipGlassState::Playback::kPlaying
          ? @[ @"pause.fill" ]
      : _state.playback == ArdiaPipGlassState::Playback::kEnded
          ? @[ @"arrow.counterclockwise" ]
          : @[ @"play.fill" ];
  [_playPause setGlyph:Symbol(centre, std::round(28 * scale),
                              NSFontWeightRegular)];
  const CGFloat skip = std::round(24 * scale);
  const CGFloat raise = skip * kSkipCircleDrop;
  [_replay setGlyph:Symbol(@[ @"10.arrow.trianglehead.counterclockwise",
                              @"gobackward.10" ],
                           skip, NSFontWeightMedium)
           raisedBy:raise];
  [_forward setGlyph:Symbol(@[ @"10.arrow.trianglehead.clockwise",
                               @"goforward.10" ],
                            skip, NSFontWeightMedium)
            raisedBy:raise];
  const BOOL centre_shown = _state.centre_controls;
  _playPause.hidden = !centre_shown || !_state.play_pause;
  _replay.hidden = !centre_shown || !_state.replay || !_layout.shows_skip;
  _forward.hidden = !centre_shown || !_state.forward || !_layout.shows_skip;
  _timeline.hidden =
      !centre_shown || !_state.timeline || !_layout.shows_timeline;
  [self cutScrim];
}

- (void)cutScrim {
  CGMutablePathRef path = CGPathCreateMutable();
  const NSRect bounds = _scrim.bounds;
  CGPathAddRect(path, nullptr, bounds);
  const CGAffineTransform flip =
      CGAffineTransformMake(1, 0, 0, -1, 0, NSHeight(bounds));
  for (ArdiaPipGlassControl* control in [self controls]) {
    if (control.hidden || NSIsEmptyRect(control.frame)) {
      continue;
    }
    const CGFloat radius = NSHeight(control.frame) / 2;
    CGPathAddRoundedRect(path, &flip, NSRectToCGRect(control.frame), radius,
                         radius);
  }
  DisableActions(^{
    self->_scrimCut.frame = self->_scrim.bounds;
    self->_scrimCut.path = path;
  });
  CGPathRelease(path);
}

- (double)currentPosition {
  double position = _state.position;
  if (_state.rate != 0 && !_state.scrub_fraction) {
    position += _state.rate * (CACurrentMediaTime() - _positionAt);
  }
  return std::clamp(position, 0.0, std::max(0.0, _state.duration));
}

- (void)showProgress {
  if (_timeline.hidden || _state.duration <= 0) {
    return;
  }
  const double fraction = _state.scrub_fraction.value_or(
      [self currentPosition] / _state.duration);
  const double position = fraction * _state.duration;
  [_timeline
      showFraction:fraction
       elapsedText:@(ardia_pip_glass::FormatTime(position).c_str())
     remainingText:@(ardia_pip_glass::FormatRemaining(_state.duration -
                                                      position)
                         .c_str())];
}

- (void)scheduleTick {
  const BOOL ticking = _shown && !_timeline.hidden && _state.rate != 0 &&
                       !_state.scrub_fraction;
  if (!ticking) {
    [_tick invalidate];
    _tick = nil;
    return;
  }
  if (_tick) {
    return;
  }
  __weak ArdiaPipGlassView* weak_self = self;
  _tick = [NSTimer scheduledTimerWithTimeInterval:kProgressTick
                                          repeats:YES
                                            block:^(NSTimer*) {
                                              [weak_self showProgress];
                                            }];
  [NSRunLoop.currentRunLoop addTimer:_tick forMode:NSRunLoopCommonModes];
}

- (void)showShown:(BOOL)shown animated:(BOOL)animated {
  if (_shown == shown) {
    return;
  }
  _shown = shown;
  if (!shown) {
    _pressedControl.pressed = NO;
    _pressedControl = nil;
  }
  [self hoverButtonUnderPointer];
  [NSAnimationContext
      runAnimationGroup:^(NSAnimationContext* context) {
        context.duration = animated ? ardia_pip_glass::kFadeSeconds : 0;
        context.timingFunction = [CAMediaTimingFunction
            functionWithName:kCAMediaTimingFunctionEaseInEaseOut];
        self.animator.alphaValue = shown ? 1 : 0;
      }
      completionHandler:nil];
}

@end

namespace {

class ArdiaPipGlassMac : public ArdiaPipGlass {
 public:
  explicit ArdiaPipGlassMac(NSWindow* window) : window_(window) {}

  ~ArdiaPipGlassMac() override {
    KeepActiveAppearance(window_, NO);
    [view_ removeFromSuperview];
  }

  void Update(const ArdiaPipGlassState& state) override {
    NSWindow* window = window_;
    NSView* content = window.contentView;
    if (!content) {
      return;
    }
    if (!view_ || view_.superview != content) {
      KeepActiveAppearance(window, YES);
      [view_ removeFromSuperview];
      view_ = [[ArdiaPipGlassView alloc] initWithFrame:content.bounds];
      [content addSubview:view_];
    }
    [view_ update:state];
  }

 private:
  __weak NSWindow* window_;
  ArdiaPipGlassView* __strong view_;
};

}

std::unique_ptr<ArdiaPipGlass> ArdiaPipGlass::Create(gfx::NativeWindow window) {
  NSWindow* ns_window = window.GetNativeNSWindow();
  if (!ns_window) {
    return nullptr;
  }
  return std::make_unique<ArdiaPipGlassMac>(ns_window);
}
