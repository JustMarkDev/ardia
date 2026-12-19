#import "ArdiaPictureInPictureInternal.h"
#import "ACPiPHost.h"
#import "ACPiPHost.h"
#import "ACPiPHost.h"
#import "ArdiaPiPThrowMath.h"
#import "ArdiaPiPClickMath.h"
#import "ArdiaPiPSeekMath.h"
#import "ArdiaPiPZoomMath.h"

#import <ApplicationServices/ApplicationServices.h>
#import <dlfcn.h>
#import <objc/runtime.h>
#import <QuartzCore/QuartzCore.h>

using namespace ardia_pip;

namespace {

void InstallMenuMonitor() {
  static id monitor;
  if (monitor) return;
  monitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskRightMouseDown
                                                  handler:^NSEvent *(NSEvent *event) {
                                                    ArdiaPiPController *controller =
                                                        event.window ? [ArdiaPiPController forWindow:event.window] : nil;
                                                    if (!controller.acceptsInput) return event;
                                                    [NSMenu popUpContextMenu:[controller menu] withEvent:event forView:controller.overlay];
                                                    return nil;
                                                  }];
}

double ClickSkipSeconds(NSWindow *window, NSPoint local) {
  ArdiaPiPController *controller = [ArdiaPiPController forWindow:window];
  if (!controller.view || controller.stashedEdge != ArdiaPiPEdgeNone) return 0;
  return ardia_pip_seek::SkipSecondsAt(local.x, NSWidth(window.frame));
}

BOOL OnStashHandle(NSWindow *window, NSEvent *event) {
  ArdiaPiPController *controller = [ArdiaPiPController forWindow:window];
  ArdiaPiPHandle *handle = controller.overlay.handle;
  if (!handle || handle.hidden || controller.stashedEdge == ArdiaPiPEdgeNone) return NO;
  return NSPointInRect([handle convertPoint:event.locationInWindow fromView:nil], handle.bounds);
}

ardia_pip_click::CentreClickMemory gCentreClick;

ardia_pip_click::FocusMemory gFocus;

void LoseFocusWhenFocusLeaves() {
  NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
  [center addObserverForName:NSApplicationDidResignActiveNotification object:nil queue:nil usingBlock:^(NSNotification *) {
    ardia_pip_click::LoseFocus(gFocus);
  }];
  [center addObserverForName:NSWindowDidBecomeKeyNotification object:nil queue:nil usingBlock:^(NSNotification *note) {
    if (![ArdiaPiPController forWindow:note.object]) ardia_pip_click::LoseFocus(gFocus);
  }];
}

ardia_pip_click::Press PressOf(NSWindow *window, NSEvent *event, BOOL followsCentreClick, BOOL focuses) {
  ArdiaPiPController *controller = [ArdiaPiPController forWindow:window];
  return {event.clickCount, ClickSkipSeconds(window, event.locationInWindow), (bool)OnStashHandle(window, event),
          controller.stashedEdge != ArdiaPiPEdgeNone, (bool)followsCentreClick, (bool)focuses};
}

NSString *WhyPressPasses(NSWindow *window, NSEvent *event, const ardia_pip_click::Press &press) {
  if (event.modifierFlags & NSEventModifierFlagControl) return @"control held";
  if (press.onHandle) return nil;
  if ([window respondsToSelector:@selector(_resizeDirectionForMouseLocation:)] &&
      [window _resizeDirectionForMouseLocation:event.locationInWindow] != -1)
    return @"resize edge";
  NSView *frameView = window.contentView.superview;
  if (!frameView || [frameView hitTest:event.locationInWindow] != frameView) return @"Chrome control";
  return ardia_pip_click::PassesDoubleClick(press) ? @"double click" : nil;
}

void NotePress(NSWindow *window, NSEvent *event, BOOL focuses, NSString *outcome) {
  NoteGesture(@"press window=%ld clicks=%ld appActive=%d key=%d focuses=%d -> %@", (long)window.windowNumber, (long)event.clickCount,
              NSApp.isActive, window.keyWindow, focuses, outcome);
}

__weak ArdiaPiPController *gDragged;

NSPoint gGrabLocal;

NSPoint gGrabMouse;

double gGrabTravel;

ardia_pip_click::Press gGrab;

void NoteGrabTravel(NSEvent *event) {
  const NSPoint mouse = PointerOf(event);
  gGrabTravel = std::max(gGrabTravel, ardia_pip_seek::Travel(mouse.x - gGrabMouse.x, mouse.y - gGrabMouse.y));
}

void InstallDragMonitor() {
  static id monitor;
  if (monitor) return;
  LoseFocusWhenFocusLeaves();
  monitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskLeftMouseDown | NSEventMaskLeftMouseDragged | NSEventMaskLeftMouseUp
                                                  handler:^NSEvent *(NSEvent *event) {
                                                    if ([ArdiaPiPZoom continueEdgeResize:event]) return nil;
                                                    if (event.type == NSEventTypeLeftMouseDown) {
                                                      NSWindow *window = event.window;
                                                      ArdiaPiPController *pressed = window ? [ArdiaPiPController forWindow:window] : nil;
                                                      if (pressed && !pressed.acceptsInput) return nil;
                                                      const BOOL followsCentreClick = ardia_pip_click::TakeCentreClick(gCentreClick, window.windowNumber);
                                                      const BOOL focuses = ardia_pip_click::PressFocuses(gFocus, pressed ? window.windowNumber : 0);
                                                      if ([ArdiaPiPZoom beginEdgeResize:window event:event]) {
                                                        NotePress(window, event, focuses, @"edge resize");
                                                        ActivateWithOnlyPictureInPicture(pressed, NO);
                                                        return nil;
                                                      }
                                                      const auto press = pressed ? PressOf(window, event, followsCentreClick, focuses) : ardia_pip_click::Press{};
                                                      NSString *passes = pressed ? WhyPressPasses(window, event, press) : @"";
                                                      ArdiaPiPController *grabbed = passes ? nil : pressed;
                                                      gDragged = grabbed;
                                                      if (pressed)
                                                        NotePress(window, event, focuses,
                                                                  passes ? [@"passed: " stringByAppendingString:passes]
                                                                         : ardia_pip_click::BacksToTab(press) ? @"grab, back to tab on release"
                                                                                                              : @"grab");
                                                      if (!grabbed) return event;
                                                      ActivateWithOnlyPictureInPicture(grabbed, NO);
                                                      [grabbed dragBegan:event];
                                                      gGrabMouse = PointerOf(event);
                                                      gGrabLocal = NSMakePoint(gGrabMouse.x - NSMinX(window.frame), gGrabMouse.y - NSMinY(window.frame));
                                                      gGrabTravel = 0;
                                                      gGrab = press;
                                                      ardia_host::NotePointer(event, @"pipDrag");
                                                      return nil;
                                                    }
                                                    ArdiaPiPController *dragged = gDragged;
                                                    if (!dragged) return event;
                                                    if (!dragged.acceptsInput) {
                                                      gDragged = nil;
                                                      return nil;
                                                    }
                                                    NoteGrabTravel(event);
                                                    if (event.type == NSEventTypeLeftMouseUp) {
                                                      gDragged = nil;
                                                      [dragged dragEnded:event];
                                                      ardia_pip_click::NoteRelease(gCentreClick, dragged.window.windowNumber, gGrab, gGrabTravel);
                                                      const auto release = ardia_pip_click::ReleaseOf(gGrab, gGrabTravel);
                                                      NoteGesture(@"release window=%ld travel=%.0f click=%d skip=%+.0f focuses=%d handle=%d back=%d",
                                                                  (long)dragged.window.windowNumber, gGrabTravel, ardia_pip_seek::IsClick(gGrabTravel), gGrab.skipSeconds,
                                                                  gGrab.focuses, gGrab.onHandle,
                                                                  release == ardia_pip_click::Release::BackToTab);
                                                      if (release == ardia_pip_click::Release::Skip)
                                                        [dragged skipDraggedBy:gGrab.skipSeconds at:gGrabLocal clickCount:gGrab.clickCount];
                                                      if (release == ardia_pip_click::Release::Unstash) [dragged unstashFromHandle];
                                                      if (release == ardia_pip_click::Release::BackToTab) [dragged backToTabFromDoubleClick];
                                                      ardia_host::NotePointer(event, @"pipDrag");
                                                    } else {
                                                      [dragged dragMoved:event];
                                                    }
                                                    return nil;
                                                  }];
}

id gOtherAppPinchMonitor;

void FollowPinchesFromOtherApps() {
  const BOOL wanted = ardia_pip_zoom::WantsOtherAppPinches(NSApp.isActive, [ArdiaPiPZoom enabled], [ArdiaPiPZoom anyZoomable]);
  if (wanted == (gOtherAppPinchMonitor != nil)) return;
  if (!wanted) {
    [NSEvent removeMonitor:gOtherAppPinchMonitor];
    gOtherAppPinchMonitor = nil;
    NoteGesture(@"other-app pinch monitor off appActive=%d zoomOn=%d zoomable=%d", NSApp.isActive, [ArdiaPiPZoom enabled], [ArdiaPiPZoom anyZoomable]);
    return;
  }
  gOtherAppPinchMonitor = [NSEvent addGlobalMonitorForEventsMatchingMask:NSEventMaskMagnify
                                                                 handler:^(NSEvent *event) {
                                                                   PinchFromOtherApp(event);
                                                                 }];
  NoteGesture(@"other-app pinch monitor %@", gOtherAppPinchMonitor ? @"on" : @"refused by macOS");
}

void InstallZoomMonitor() {
  static id monitor;
  if (!monitor) {
    monitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskScrollWheel | NSEventMaskMagnify
                                                    handler:^NSEvent *(NSEvent *event) {
                                                      return [ArdiaPiPController handleSwipe:event] || [ArdiaPiPZoom handle:event] ? nil : event;
                                                    }];
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    for (NSNotificationName name in @[ NSApplicationDidBecomeActiveNotification, NSApplicationDidResignActiveNotification ])
      [center addObserverForName:name object:NSApp queue:nil usingBlock:^(NSNotification *) {
        FollowPinchesFromOtherApps();
      }];
    [center addObserverForName:NSWindowWillCloseNotification object:nil queue:nil usingBlock:^(NSNotification *note) {
      [ArdiaPiPZoom dropStandInOn:note.object];
      RefreshPinchesFromOtherApps();
    }];
    [center addObserverForName:NSWindowDidChangeOcclusionStateNotification object:nil queue:nil usingBlock:^(NSNotification *note) {
      NSWindow *window = note.object;
      if (!window.visible) [ArdiaPiPZoom dropStandInOn:window];
      RefreshPinchesFromOtherApps();
    }];
    [center addObserverForName:NSApplicationDidHideNotification object:NSApp queue:nil usingBlock:^(NSNotification *) {
      [ArdiaPiPZoom dropStandInOn:nil];
    }];
    [center addObserverForName:NSUserDefaultsDidChangeNotification object:nil queue:nil usingBlock:^(NSNotification *) {
      RefreshPinchesFromOtherApps();
    }];
  }
  FollowPinchesFromOtherApps();
}

bool Attach(ACPiPSource *view, NSString *host, ACPiPStamp *stamp) {
  for (NSWindow *window in NSApp.windows) {
    ArdiaPiPController *controller = [ArdiaPiPController forWindow:window];
    if (!IsChromeVideoPictureInPicture(window) && !(controller && window.visible)) continue;
    if (!window.hasShadow) continue;
    if (controller.view && controller.view.browserId != view.browserId) continue;
    BOOL fresh = !controller;
    if (fresh) controller = [[ArdiaPiPController alloc] initWithWindow:window];
    controller.view = view;
    controller.host = host;
    [view attachCaptionOverlay:controller.overlay];
    [controller roundCorners];
    JoinFullScreenSpaces(window);
    PreventActivation(window);
    [view keepBrowserKeyOnEntry:window];
    if (fresh) NoteGesture(@"video window=%ld size=%.0fx%.0f", (long)window.windowNumber, NSWidth(window.frame), NSHeight(window.frame));
    if (fresh) [view emit:@"pictureInPicture" payload:[stamp onto:@{@"kind" : @"video", @"active" : @YES, @"fullScreenSpaces" : @(JoinsFullScreenSpaces(window)), @"leftApp" : @(view.leftAppInPictureInPicture), @"leftTab" : @(!view.seenByUser)}]];
    if (ardia_host::Background()) {
      window.alphaValue = 0;
      window.ignoresMouseEvents = YES;
    }
    InstallMenuMonitor();
    InstallDragMonitor();
    InstallZoomMonitor();
    return true;
  }
  return false;
}

}

namespace ardia_pip {

static NSTimeInterval gBackToTabActivationUntil = 0;

void MarkBackToTabActivation() {
  if (!ardia_host::Background() && !NSApp.isActive) gBackToTabActivationUntil = NSProcessInfo.processInfo.systemUptime + 2;
}

BOOL ConsumeBackToTabActivation() {
  const BOOL pending = NSProcessInfo.processInfo.systemUptime <= gBackToTabActivationUntil;
  gBackToTabActivationUntil = 0;
  return pending;
}

static BOOL gActiveOnlyForPictureInPicture;

static NSUInteger gPictureInPictureActivation;

static void EndActiveOnlyForPictureInPicture(NSString *why) {
  if (!gActiveOnlyForPictureInPicture) return;
  gActiveOnlyForPictureInPicture = NO;
  NoteGesture(@"active only for PiP ended: %@", why);
  for (NSWindow *window in NSApp.windows) ardia_host::ReconsiderSight(window);
}

static void WatchActiveOnlyForPictureInPicture() {
  static BOOL watching;
  if (watching) return;
  watching = YES;
  NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
  [center addObserverForName:NSApplicationDidResignActiveNotification object:nil queue:nil usingBlock:^(NSNotification *) {
    EndActiveOnlyForPictureInPicture(@"resigned active");
  }];
  [center addObserverForName:NSWindowDidBecomeKeyNotification object:nil queue:nil usingBlock:^(NSNotification *note) {
    if (![ArdiaPiPController forWindow:note.object]) EndActiveOnlyForPictureInPicture(@"another window became key");
  }];
}

BOOL ActiveOnlyForPictureInPicture() { return gActiveOnlyForPictureInPicture; }

void ActivateWithOnlyPictureInPicture(ArdiaPiPController *controller, BOOL move) {
  NSWindow *window = controller.window;
  if (!window || NSApp.active) return;
  NoteGesture(@"activate with only PiP asked (%@) window=%ld", move ? @"move" : @"press", (long)window.windowNumber);
  gActivations++;
  const NSUInteger activation = ++gPictureInPictureActivation;
  ACPiPStamp *activationStamp = ACPiPStamp.begin;
  __weak ACPiPSource *source = controller.view;
  __block BOOL becameActive = NO;
  __block id watch = [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationDidBecomeActiveNotification object:nil queue:nil usingBlock:^(NSNotification *) {
    becameActive = YES;
  }];
  const double reportAfter = ardia_host::Background() ? 1.5 : 0.5;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(reportAfter * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
    [NSNotificationCenter.defaultCenter removeObserver:watch];
    watch = nil;
    if (!NSApp.active && activation == gPictureInPictureActivation) EndActiveOnlyForPictureInPicture(@"still inactive after the wait");
    NoteGesture(@"activation outcome (%@) becameActive=%d activeNow=%d", move ? @"move" : @"press", becameActive, NSApp.active);
    [source emit:@"pictureInPictureActivated" payload:[activationStamp onto:@{@"move" : @(move), @"activated" : @(becameActive || NSApp.active)}]];
  });
  if (ardia_host::Background()) {
    NoteGesture(@"activation refused: test instance");
    return ardia_host::LogActivation(@"activate with only Picture in Picture in front (skipped in a test instance)");
  }
  WatchActiveOnlyForPictureInPicture();
  gActiveOnlyForPictureInPicture = YES;
  MarkBackToTabActivation();
  typedef CGError (*BringsOneWindowForward)(ProcessSerialNumber *, uint32_t, uint32_t);
  static const auto bringForward = (BringsOneWindowForward)dlsym(RTLD_DEFAULT, "_SLPSSetFrontProcessWithOptions");
  static const uint32_t kUserGenerated = 0x200;
  ProcessSerialNumber process;
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
  const BOOL known = GetCurrentProcess(&process) == noErr;
#pragma clang diagnostic pop
  const CGError brought = bringForward && known ? bringForward(&process, (uint32_t)window.windowNumber, kUserGenerated) : kCGErrorCannotComplete;
  if (brought != kCGErrorSuccess) {
    NoteGesture(@"activation refused: bring forward found=%d process=%d error=%d", bringForward != nullptr, known, brought);
    ConsumeBackToTabActivation();
    return EndActiveOnlyForPictureInPicture(@"activation refused");
  }
  [window makeKeyWindow];
}

BOOL ActivateApp(NSString *why) {
  gActivations++;
  const BOOL fromOtherApp = !NSApp.isActive;
  NoteGesture(@"activate app: %@ fromOtherApp=%d", why, fromOtherApp);
  if (ardia_host::Background()) {
    ardia_host::LogActivation([@"activateIgnoringOtherApps (skipped in a test instance): " stringByAppendingString:why]);
    return fromOtherApp;
  }
  MarkBackToTabActivation();
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
  [NSApp activateIgnoringOtherApps:YES];
#pragma clang diagnostic pop
  return fromOtherApp;
}

void WatchZoom() { InstallZoomMonitor(); }

void PinchFromOtherApp(NSEvent *event) {
  if (!ardia_pip_zoom::WantsOtherAppPinches(NSApp.isActive, [ArdiaPiPZoom enabled], [ArdiaPiPZoom anyZoomable])) return FollowPinchesFromOtherApps();
  [ArdiaPiPZoom handleFromOtherApp:event];
}

void RefreshPinchesFromOtherApps() {
  dispatch_async(dispatch_get_main_queue(), ^{
    FollowPinchesFromOtherApps();
  });
}

BOOL FollowsPinchesFromOtherApps() { return gOtherAppPinchMonitor != nil; }

void CancelPressOn(NSWindow *window) {
  if (gDragged.window == window) gDragged = nil;
  if (gCentreClick.window == window.windowNumber) gCentreClick = {};
}

NSWindow *GrabbedWindow() { return gDragged.window; }

BOOL TabRequestedActivation(ACPiPSource *view, BOOL chromePictureInPicture, BOOL *fromOtherApp) {
  *fromOtherApp = NO;
  for (NSWindow *window in NSApp.windows)
    if ([ArdiaPiPController forWindow:window].view == view && window.visible) {
      MarkBackToTabActivation();
      NoteGesture(@"Back to Tab from Chrome's button window=%ld shadow=%d", (long)window.windowNumber, window.hasShadow);
      if (window.hasShadow) continue;
      *fromOtherApp = ActivateApp(@"Back to Tab (Chrome's button)");
      return YES;
    }
  if (!chromePictureInPicture || !view.showsDocument) return NO;
  NoteGesture(@"Back to Tab from the document window");
  *fromOtherApp = ActivateApp(@"Back to Tab (document window)");
  return YES;
}

namespace {

BOOL SessionLive(ACPiPSource *view, NSUInteger session) {
  return view && view.inPictureInPicture && view.pictureInPictureSession == session;
}

void LookForVideoWindow(__weak ACPiPSource *weakView, NSUInteger session, NSString *host, ACPiPStamp *stamp, int tries) {
  ACPiPSource *strongView = weakView;
  if (!SessionLive(strongView, session) || strongView.showsDocument || Attach(strongView, host, stamp) || tries >= 19) return;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 50 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
    LookForVideoWindow(weakView, session, host, stamp, tries + 1);
  });
}

void LookForDocumentWindow(__weak ACPiPSource *weakView, NSUInteger session, ACPiPStamp *stamp, int tries) {
  ACPiPSource *strongView = weakView;
  if (!SessionLive(strongView, session)) return;
  NSWindow *found = nil;
  for (NSWindow *window in NSApp.windows)
    if (window.visible && IsChromeDocumentPictureInPicture(window) && IsChromeFloatingWindow(window)) found = window;
  if (strongView && found) {
    NoteGesture(@"document window=%ld size=%.0fx%.0f", (long)found.windowNumber, NSWidth(found.frame), NSHeight(found.frame));
    JoinFullScreenSpaces(found);
    PreventActivation(found);
    [strongView keepBrowserKeyOnEntry:found];
    InstallZoomMonitor();
    [strongView emit:@"pictureInPicture" payload:[stamp onto:@{@"kind" : @"document", @"active" : @YES, @"fullScreenSpaces" : @(JoinsFullScreenSpaces(found)), @"leftApp" : @(strongView.leftAppInPictureInPicture), @"leftTab" : @(!strongView.seenByUser)}]];
  }
  if (!strongView || found || tries >= 19) return;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 50 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
    LookForDocumentWindow(weakView, session, stamp, tries + 1);
  });
}

}

void VideoEntered(ACPiPSource *view, NSString *host, ACPiPStamp *stamp) {
  LookForVideoWindow(view, view.pictureInPictureSession, host, stamp, 0);
}

void DocumentEntered(ACPiPSource *view, ACPiPStamp *stamp) {
  LookForDocumentWindow(view, view.pictureInPictureSession, stamp, 0);
}
}

