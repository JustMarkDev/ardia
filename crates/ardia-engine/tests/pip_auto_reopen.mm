#import "ArdiaPictureInPictureInternal.h"

#import <objc/runtime.h>

#include <cstdio>

static NSMutableArray<NSDictionary *> *gEmitted;
static NSMutableArray<NSString *> *gTabCalls;
static BOOL gAppActive;
static __weak NSWindow *gKeyWindow;
static __weak NSWindow *gMeetWindow;
static BOOL gMeetWindowUncovered;
static __weak NSWindow *gChromeWindow;
static NSHashTable<NSWindow *> *gShownWindows;
static __weak NSWindow *gPressedWindow;
static const NSInteger kPressedWindowNumber = 4242;

void ACPiPEmit(NSDictionary *event) { [gEmitted addObject:event]; }

uint64_t ACPiPTabIdent(ArdiaCoreTab *tab) { return tab ? 7 : 0; }

extern "C" bool ardia_bridge_background_guard_installed(void) { return false; }

@interface ACFakeTab : NSObject
@property(nonatomic, strong) NSView *view;
@end

@implementation ACFakeTab
- (NSString *)url {
  return @"https://meet.example/";
}
- (BOOL)audible {
  return YES;
}
- (void)noteShownByHost:(BOOL)shown {
  [gTabCalls addObject:shown ? @"shown" : @"hidden"];
}
- (void)callPage:(NSString *)kind json:(NSString *)json {
  if (![json containsString:@"PictureInPictureCaptions"]) [gTabCalls addObject:kind];
}
- (void)exitPictureInPicture {
  [gTabCalls addObject:@"exit"];
}
@end

static int gFailures;

static void Expect(bool held, const char *what) {
  printf("%s %s\n", held ? "ok" : "FAILED", what);
  if (!held) gFailures++;
}

static void Swap(Class cls, SEL sel, id block) {
  Method method = class_getInstanceMethod(cls, sel);
  method_setImplementation(method, imp_implementationWithBlock(block));
}

static void FakeAppKitState() {
  Swap(NSApplication.class, @selector(isActive), ^BOOL(NSApplication *) {
    return gAppActive;
  });
  Swap(NSApplication.class, @selector(keyWindow), ^NSWindow *(NSApplication *) {
    return gAppActive ? gKeyWindow : nil;
  });
  Swap(NSWindow.class, @selector(makeKeyWindow), ^(NSWindow *window) {
    gKeyWindow = window;
  });
  Swap(NSWindow.class, @selector(isVisible), ^BOOL(NSWindow *window) {
    return [gShownWindows containsObject:window];
  });
  Swap(NSWindow.class, @selector(occlusionState), ^NSWindowOcclusionState(NSWindow *window) {
    if (window == gMeetWindow) return gMeetWindowUncovered ? NSWindowOcclusionStateVisible : 0;
    return [gShownWindows containsObject:window] ? NSWindowOcclusionStateVisible : 0;
  });
  Swap(object_getClass(NSEvent.class), @selector(pressedMouseButtons), ^NSUInteger(id) {
    return gPressedWindow ? 1 : 0;
  });
  Swap(object_getClass(NSWindow.class), @selector(windowNumberAtPoint:belowWindowWithWindowNumber:), ^NSInteger(id, NSPoint, NSInteger) {
    return gPressedWindow ? kPressedWindowNumber : 0;
  });
  Swap(NSApplication.class, @selector(windowWithWindowNumber:), ^NSWindow *(NSApplication *, NSInteger number) {
    return number == kPressedWindowNumber ? gPressedWindow : nil;
  });
}

static BOOL ChromeFramelessWindow(id, SEL, NSWindow *window) { return window && window == gChromeWindow; }

static void FakeChromeClasses() {
  Class core = objc_allocateClassPair(NSObject.class, "ArdiaCoreWindow", 0);
  class_addMethod(object_getClass(core), @selector(isChromeFramelessWindow:), (IMP)ChromeFramelessWindow, "B@:@");
  objc_registerClassPair(core);
  objc_registerClassPair(objc_allocateClassPair(NSView.class, "RenderWidgetHostViewCocoa", 0));
  objc_registerClassPair(objc_allocateClassPair(NSWindow.class, "NativeWidgetMacFramelessNSWindow", 0));
}

static NSWindow *Window(Class cls, NSRect frame) {
  NSWindow *window = [[cls alloc] initWithContentRect:frame
                                            styleMask:NSWindowStyleMaskBorderless
                                              backing:NSBackingStoreBuffered
                                                defer:YES];
  window.releasedWhenClosed = NO;
  [gShownWindows addObject:window];
  return window;
}

static NSWindow *DocumentWindow() {
  NSWindow *window = Window(NSClassFromString(@"NativeWidgetMacFramelessNSWindow"), NSMakeRect(40, 40, 320, 180));
  window.level = NSFloatingWindowLevel;
  window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces;
  Class page = NSClassFromString(@"RenderWidgetHostViewCocoa");
  [window.contentView addSubview:[[page alloc] initWithFrame:window.contentView.bounds]];
  gChromeWindow = window;
  return window;
}

static void Reconsider(NSNotificationName name) { [NSNotificationCenter.defaultCenter postNotificationName:name object:NSApp]; }

static void UserIn(BOOL active, NSWindow *key, BOOL meetUncovered) {
  gAppActive = active;
  gKeyWindow = key;
  gMeetWindowUncovered = meetUncovered;
  Reconsider(active ? NSApplicationDidBecomeActiveNotification : NSApplicationDidResignActiveNotification);
  if (key) [NSNotificationCenter.defaultCenter postNotificationName:NSWindowDidBecomeKeyNotification object:key];
}

static void Focus(BOOL active, NSWindow *key, NSNotificationName name, NSWindow *object) {
  gAppActive = active;
  gKeyWindow = key;
  [NSNotificationCenter.defaultCenter postNotificationName:name object:object ?: NSApp];
}

static NSArray<NSString *> *TakeCalls() {
  NSArray<NSString *> *calls = [gTabCalls copy];
  [gTabCalls removeAllObjects];
  return calls;
}

static BOOL Kept() {
  for (NSDictionary *event in gEmitted)
    if ([event[@"name"] isEqual:@"autoPictureInPictureKept"]) return YES;
  return NO;
}

static ArdiaCoreTab *MeetTabIn(NSWindow *window) {
  ACFakeTab *tab = [ACFakeTab new];
  tab.view = [[NSView alloc] initWithFrame:window.contentView.bounds];
  [window.contentView addSubview:tab.view];
  return (ArdiaCoreTab *)tab;
}

static void ClosedWhileAwayStaysClosedUntilBack(NSString *kind) {
  [gEmitted removeAllObjects];
  NSWindow *meet = Window(NSWindow.class, NSMakeRect(0, 0, 800, 600));
  NSWindow *other = Window(NSWindow.class, NSMakeRect(900, 0, 800, 600));
  gMeetWindow = meet;
  ArdiaCoreTab *tab = MeetTabIn(meet);
  const char *k = kind.UTF8String;
  char what[256];

  UserIn(YES, meet, YES);
  ardia_pip::NoteHostShown(tab, YES);
  TakeCalls();
  UserIn(NO, nil, NO);
  snprintf(what, sizeof what, "%s: leaving the app hides the Meet tab from Chrome, so automatic PiP opens", k);
  Expect([TakeCalls() isEqual:@[ @"hidden" ]], what);

  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @YES, @"kind" : kind});
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @NO, @"kind" : kind, @"closedBy" : @"chrome", @"auto" : @YES});
  snprintf(what, sizeof what, "%s: closing the PiP with its close button while away holds the tab", k);
  Expect(Kept() && [ACPiPSource existingForTab:tab].heldUntilBack, what);

  UserIn(YES, other, YES);
  snprintf(what, sizeof what, "%s: a click in another Ardia window, with the Meet window in view, tells Chrome nothing", k);
  Expect(TakeCalls().count == 0, what);

  UserIn(NO, nil, NO);
  snprintf(what, sizeof what, "%s: a click in another app afterwards tells Chrome nothing, so the PiP stays closed", k);
  Expect(TakeCalls().count == 0, what);

  UserIn(YES, other, NO);
  UserIn(NO, nil, YES);
  UserIn(NO, nil, NO);
  snprintf(what, sizeof what, "%s: glimpses of the Meet window while in other apps tell Chrome nothing", k);
  Expect(TakeCalls().count == 0, what);

  UserIn(YES, meet, YES);
  snprintf(what, sizeof what, "%s: going back to the Meet window shows the tab to Chrome again", k);
  Expect([TakeCalls() isEqual:@[ @"shown" ]] && ![ACPiPSource existingForTab:tab].heldUntilBack, what);

  UserIn(NO, nil, NO);
  snprintf(what, sizeof what, "%s: leaving it again hides the tab, so automatic PiP can open again", k);
  Expect([TakeCalls() isEqual:@[ @"hidden" ]], what);

  ardia_pip::NoteHostShown(tab, NO);
  [gShownWindows removeObject:meet];
  [gShownWindows removeObject:other];
  TakeCalls();
}

static void SwitchingTabsKeepsTheBrowserKey(NSString *kind, BOOL pressed) {
  NSWindow *browser = Window(NSWindow.class, NSMakeRect(0, 0, 800, 600));
  gMeetWindow = browser;
  ArdiaCoreTab *tab = MeetTabIn(browser);
  UserIn(YES, browser, YES);
  ardia_pip::NoteHostShown(tab, YES);
  TakeCalls();
  ardia_pip::NoteHostShown(tab, NO);
  Expect([TakeCalls() isEqual:@[ @"hidden" ]], "switching away hides the playing tab");
  NSWindow *pip = DocumentWindow();
  if ([kind isEqual:@"video"]) {
    [pip.contentView.subviews.firstObject removeFromSuperview];
    pip.hasShadow = YES;
  }
  if (pressed) gPressedWindow = pip;
  Focus(YES, pip, NSWindowDidBecomeKeyNotification, pip);
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @YES, @"kind" : kind});
  printf("%-8s entry=%-9s key=%s\n", kind.UTF8String, pressed ? "press" : "automatic",
         NSApp.keyWindow == browser ? "browser" : NSApp.keyWindow == pip ? "PiP" : "other");
  Expect(NSApp.keyWindow == (pressed ? pip : browser),
         pressed ? "an intentional press keeps the PiP key" : "automatic PiP leaves the browser key after a tab switch");
  gPressedWindow = nil;
  Focus(YES, pip, NSWindowDidBecomeKeyNotification, pip);
  Expect(NSApp.keyWindow == pip && !TakeCalls().count, "a later click can give PiP the keyboard without closing it");
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @NO, @"kind" : kind, @"closedBy" : @"app"});
  [[ArdiaPiPController forWindow:pip] detach];
  [gShownWindows removeObject:browser];
  [gShownWindows removeObject:pip];
  TakeCalls();
}

static void PressingTheDocumentPipNeverClosesIt() {
  NSWindow *meet = Window(NSWindow.class, NSMakeRect(0, 0, 800, 600));
  gMeetWindow = meet;
  ArdiaCoreTab *tab = MeetTabIn(meet);
  NSWindow *pip = DocumentWindow();
  Expect(ardia_pip::IsPictureInPictureWindow(pip), "the stand-in reads as Chrome's document Picture in Picture window");

  UserIn(YES, meet, YES);
  ardia_pip::NoteHostShown(tab, YES);
  UserIn(NO, nil, NO);
  TakeCalls();
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @YES, @"kind" : @"document"});

  UserIn(YES, pip, YES);
  Expect(TakeCalls().count == 0,
         "a press on the document PiP that activates Ardia (its leave call button) neither closes the PiP nor shows the tab");
  Expect(!ardia_pip_user_in_another_app(), "other tabs (WebKit's) still count the person as in Ardia while they use the PiP");

  UserIn(NO, nil, NO);
  Expect(TakeCalls().count == 0, "the click lands in the PiP and Ardia going back behind tells Chrome nothing new");

  UserIn(YES, pip, YES);
  ardia_pip::NoteHostShown(tab, NO);
  TakeCalls();
  ardia_pip::NoteHostShown(tab, YES);
  Expect([TakeCalls() isEqual:@[ @"shown", @"exit" ]],
         "Ardia switching to the Meet tab while the PiP holds the key still shows it to Chrome and closes the PiP");
  ardia_pip::NoteHostShown(tab, NO);
  Expect([TakeCalls() isEqual:@[ @"hidden" ]], "Ardia switching away from it while the PiP holds the key still reaches Chrome");
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @NO, @"kind" : @"document", @"closedBy" : @"app"});
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @YES, @"kind" : @"document"});
  UserIn(NO, nil, NO);
  ardia_pip::NoteHostShown(tab, YES);
  TakeCalls();

  UserIn(YES, meet, YES);
  Expect([TakeCalls() isEqual:@[ @"shown", @"exit" ]], "going back to the Meet window still shows the tab and closes the PiP");

  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @NO, @"kind" : @"document", @"closedBy" : @"app"});
  ardia_pip::NoteHostShown(tab, NO);
  [gShownWindows removeObject:meet];
  [gShownWindows removeObject:pip];
  TakeCalls();
}

static void FocusPassingThroughNoKeyWindowNeverClosesThePip() {
  NSWindow *meet = Window(NSWindow.class, NSMakeRect(0, 0, 800, 600));
  gMeetWindow = meet;
  ArdiaCoreTab *tab = MeetTabIn(meet);
  NSWindow *pip = DocumentWindow();

  UserIn(YES, meet, YES);
  ardia_pip::NoteHostShown(tab, YES);
  UserIn(NO, nil, NO);
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @YES, @"kind" : @"document"});
  TakeCalls();

  gPressedWindow = pip;
  gMeetWindowUncovered = YES;
  Focus(YES, nil, NSApplicationDidBecomeActiveNotification, nil);
  Expect(TakeCalls().count == 0, "a click into the PiP from another app: Ardia active with no key window yet tells Chrome nothing");
  Focus(YES, meet, NSWindowDidBecomeKeyNotification, meet);
  Expect(TakeCalls().count == 0, "AppKit giving the last browser window the key while the press is down tells Chrome nothing");
  Focus(YES, nil, NSWindowDidResignKeyNotification, meet);
  Expect(TakeCalls().count == 0, "that window resigning the key, with no key window, tells Chrome nothing");
  Focus(YES, pip, NSWindowDidBecomeKeyNotification, pip);
  gPressedWindow = nil;
  Expect(TakeCalls().count == 0, "the PiP taking the key and the click landing never closes it");
  UserIn(NO, nil, NO);
  Expect(TakeCalls().count == 0, "going back to the other app afterwards tells Chrome nothing new");

  Focus(YES, nil, NSApplicationDidBecomeActiveNotification, nil);
  Focus(YES, nil, NSWindowDidResignKeyNotification, meet);
  Focus(YES, pip, NSWindowDidBecomeKeyNotification, pip);
  Expect(TakeCalls().count == 0, "the page's own focus request activating Ardia through no key window never closes the PiP");
  UserIn(NO, nil, NO);
  TakeCalls();

  gPressedWindow = pip;
  gMeetWindowUncovered = YES;
  Focus(YES, nil, NSApplicationDidBecomeActiveNotification, nil);
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @NO, @"kind" : @"document", @"closedBy" : @"chrome", @"auto" : @YES});
  gPressedWindow = nil;
  Expect(TakeCalls().count == 0 && [ACPiPSource existingForTab:tab].heldUntilBack,
         "its close button pressed from another app, mid-activation, still holds the tab");

  UserIn(YES, meet, YES);
  ardia_pip::NoteHostShown(tab, NO);
  [gShownWindows removeObject:meet];
  [gShownWindows removeObject:pip];
  TakeCalls();
}

static void MinimizingTheLastWindowWithNoPipStillHidesTheTab() {
  NSWindow *meet = Window(NSWindow.class, NSMakeRect(0, 0, 800, 600));
  gMeetWindow = meet;
  ArdiaCoreTab *tab = MeetTabIn(meet);

  UserIn(YES, meet, YES);
  ardia_pip::NoteHostShown(tab, YES);
  Expect([TakeCalls() isEqual:@[ @"shown" ]], "with no PiP open, the Meet tab in the key window is shown to Chrome");

  Focus(YES, nil, NSWindowDidResignKeyNotification, meet);
  Expect(TakeCalls().count == 0, "the last browser window losing the key on its way down tells Chrome nothing yet");
  gMeetWindowUncovered = NO;
  [NSNotificationCenter.defaultCenter postNotificationName:NSWindowDidMiniaturizeNotification object:meet];
  Expect([TakeCalls() isEqual:@[ @"hidden" ]],
         "minimizing it while Ardia stays active with no key window and no PiP hides the tab, so automatic PiP opens");

  UserIn(YES, meet, YES);
  TakeCalls();
  NSWindow *pip = DocumentWindow();
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @YES, @"kind" : @"document"});
  Focus(YES, nil, NSWindowDidResignKeyNotification, meet);
  gMeetWindowUncovered = NO;
  [NSNotificationCenter.defaultCenter postNotificationName:NSWindowDidMiniaturizeNotification object:meet];
  Expect(TakeCalls().count == 0, "with a PiP open, minimizing while no window holds the key waits for focus to settle");
  UserIn(NO, nil, NO);
  Expect([TakeCalls() isEqual:@[ @"hidden" ]], "once focus settles in another app, the minimized tab is hidden from Chrome");

  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @NO, @"kind" : @"document", @"closedBy" : @"app"});
  ardia_pip::NoteHostShown(tab, NO);
  [gShownWindows removeObject:meet];
  [gShownWindows removeObject:pip];
  TakeCalls();
}

static void VideoControlsDuringHide() {
  NSWindow *host = Window(NSWindow.class, NSMakeRect(0, 0, 800, 600));
  ArdiaCoreTab *tab = MeetTabIn(host);
  ACPiPSource *source = [ACPiPSource forTab:tab];
  NSWindow *window = Window(NSWindow.class, NSMakeRect(40, 40, 320, 180));
  window.styleMask |= NSWindowStyleMaskResizable;
  ArdiaPiPController *controller = [[ArdiaPiPController alloc] initWithWindow:window];
  controller.view = source;
  [source setInPictureInPicture:YES];
  TakeCalls();
  Expect([controller skipBy:10 at:NSZeroPoint clickCount:1] && [TakeCalls() isEqual:@[@"media"]], "a live video accepts skip");
  NSEvent *press = [NSEvent mouseEventWithType:NSEventTypeLeftMouseDown location:NSMakePoint(20, 90) modifierFlags:0
                                   timestamp:1 windowNumber:window.windowNumber context:nil eventNumber:1 clickCount:1 pressure:1];
  [controller dragBegan:press];
  window.ignoresMouseEvents = YES;
  [NSNotificationCenter.defaultCenter postNotificationName:@"ArdiaPictureInPictureWillHide" object:window];
  Expect(![controller skipBy:10 at:NSZeroPoint clickCount:1], "the native skip is blocked before the host receives the exit");
  Expect(![ArdiaPiPZoom zooms:window], "the fading window cannot start a resize");
  [source setInPictureInPicture:NO];
  window.ignoresMouseEvents = NO;
  Expect(![controller skipBy:-10 at:NSZeroPoint clickCount:1] && !TakeCalls().count, "a visible window without a session cannot seek");
  [source setInPictureInPicture:YES];
  Expect(![controller skipDraggedBy:-10 at:NSZeroPoint clickCount:1] && !TakeCalls().count, "a held native press cannot skip the replacement video");
  [controller dragBegan:press];
  Expect([controller skipDraggedBy:-10 at:NSZeroPoint clickCount:1] && [TakeCalls() isEqual:@[@"media"]] && [ArdiaPiPZoom zooms:window],
         "reopening the same window restores skip and resize");
  [controller detach];
  [gShownWindows removeObject:host];
  [gShownWindows removeObject:window];
}

static void PipTheUserOpenedStaysOpenOnReturn(NSString *kind, BOOL appAsked) {
  NSWindow *browser = Window(NSWindow.class, NSMakeRect(0, 0, 800, 600));
  gMeetWindow = browser;
  ArdiaCoreTab *tab = MeetTabIn(browser);
  UserIn(YES, browser, YES);
  ardia_pip::NoteHostShown(tab, YES);
  if (appAsked) {
    ardia_pip::NoteHostShown(tab, NO);
    ardia_pip::BeginPictureInPictureRequest(tab);
  }
  NSWindow *pip = DocumentWindow();
  if ([kind isEqual:@"video"]) {
    [pip.contentView.subviews.firstObject removeFromSuperview];
    pip.hasShadow = YES;
  }
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @YES, @"kind" : kind});
  if (!appAsked) ardia_pip::NoteHostShown(tab, NO);
  TakeCalls();
  ardia_pip::NoteHostShown(tab, YES);
  printf("%-8s opened=%s\n", kind.UTF8String, appAsked ? "app-asked" : "on-tab");
  Expect([TakeCalls() isEqual:@[ @"shown" ]],
         appAsked ? "PiP the app asked for stays open when the user comes back to its tab"
                  : "PiP opened on the tab stays open when the user comes back to it");
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @NO, @"kind" : kind, @"closedBy" : @"app"});
  [[ArdiaPiPController forWindow:pip] detach];
  [gShownWindows removeObject:browser];
  [gShownWindows removeObject:pip];
  TakeCalls();
}

static NSWindow *PipWindowOf(NSString *kind) {
  NSWindow *pip = DocumentWindow();
  if ([kind isEqual:@"video"]) {
    [pip.contentView.subviews.firstObject removeFromSuperview];
    pip.hasShadow = YES;
  }
  return pip;
}

static void ReturnToTabAfterEntryWhileAway(NSString *kind, BOOL autoOn, NSString *request, BOOL closes, const char *what) {
  NSWindow *browser = Window(NSWindow.class, NSMakeRect(0, 0, 800, 600));
  gMeetWindow = browser;
  ArdiaCoreTab *tab = MeetTabIn(browser);
  ardia_pip::NoteAutoPictureInPicture(autoOn);
  UserIn(YES, browser, YES);
  ardia_pip::NoteHostShown(tab, YES);
  ardia_pip::NoteHostShown(tab, NO);
  if (request.length) {
    ACPiPStamp *stamp = ardia_pip::BeginPictureInPictureRequest(tab);
    ardia_pip::EndPictureInPictureRequest(tab, stamp, ![request isEqual:@"failed"]);
    NSDate *giveUp = [NSDate dateWithTimeIntervalSinceNow:3];
    while ([request isEqual:@"late"] && [ACPiPSource existingForTab:tab].requestStamp == stamp && giveUp.timeIntervalSinceNow > 0)
      [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.05]];
  }
  NSWindow *pip = PipWindowOf(kind);
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @YES, @"kind" : kind});
  TakeCalls();
  ardia_pip::NoteHostShown(tab, YES);
  printf("%-8s auto=%s request=%s\n", kind.UTF8String, autoOn ? "on" : "off", request.length ? request.UTF8String : "none");
  Expect([TakeCalls() isEqual:closes ? @[ @"shown", @"exit" ] : @[ @"shown" ]], what);
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @NO, @"kind" : kind, @"closedBy" : @"app"});
  [[ArdiaPiPController forWindow:pip] detach];
  ardia_pip::NoteAutoPictureInPicture(YES);
  [gShownWindows removeObject:browser];
  [gShownWindows removeObject:pip];
  TakeCalls();
}

static void RequestInSightThenEntryAfterTabSwitch(NSString *kind, BOOL autoOn) {
  NSWindow *browser = Window(NSWindow.class, NSMakeRect(0, 0, 800, 600));
  gMeetWindow = browser;
  ArdiaCoreTab *tab = MeetTabIn(browser);
  ardia_pip::NoteAutoPictureInPicture(autoOn);
  UserIn(YES, browser, YES);
  ardia_pip::NoteHostShown(tab, YES);
  ACPiPStamp *stamp = ardia_pip::BeginPictureInPictureRequest(tab);
  ardia_pip::EndPictureInPictureRequest(tab, stamp, YES);
  ardia_pip::NoteHostShown(tab, NO);
  NSWindow *pip = PipWindowOf(kind);
  Focus(YES, pip, NSWindowDidBecomeKeyNotification, pip);
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @YES, @"kind" : kind, @"auto" : @(autoOn)});
  TakeCalls();
  printf("%-8s auto=%s request=in-sight key=%s\n", kind.UTF8String, autoOn ? "on" : "off",
         NSApp.keyWindow == browser ? "browser" : NSApp.keyWindow == pip ? "PiP" : "other");
  Expect(NSApp.keyWindow == (autoOn ? browser : pip),
         autoOn ? "automatic PiP after an unanswered request on a visible tab leaves the browser key"
                : "with automatic PiP off, PiP requested on a visible tab and entered after a tab switch keeps the keyboard");
  ardia_pip::NoteHostShown(tab, YES);
  Expect([TakeCalls() isEqual:autoOn ? @[ @"shown", @"exit" ] : @[ @"shown" ]],
         autoOn ? "a request the page left unanswered on a visible tab does not keep a later automatic PiP open on return"
                : "with automatic PiP off, PiP requested on a visible tab stays open on return");
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @NO, @"kind" : kind, @"closedBy" : @"app"});
  [[ArdiaPiPController forWindow:pip] detach];
  ardia_pip::NoteAutoPictureInPicture(YES);
  [gShownWindows removeObject:browser];
  [gShownWindows removeObject:pip];
  TakeCalls();
}

int main() {
  @autoreleasepool {
    gEmitted = [NSMutableArray array];
    gTabCalls = [NSMutableArray array];
    gShownWindows = [NSHashTable weakObjectsHashTable];
    [NSApplication sharedApplication];
    FakeChromeClasses();
    FakeAppKitState();

    ClosedWhileAwayStaysClosedUntilBack(@"document");
    ClosedWhileAwayStaysClosedUntilBack(@"video");
    PressingTheDocumentPipNeverClosesIt();
    FocusPassingThroughNoKeyWindowNeverClosesThePip();
    MinimizingTheLastWindowWithNoPipStillHidesTheTab();

    for (NSString *kind in @[ @"video", @"document" ]) {
      SwitchingTabsKeepsTheBrowserKey(kind, NO);
      SwitchingTabsKeepsTheBrowserKey(kind, YES);
      PipTheUserOpenedStaysOpenOnReturn(kind, NO);
      PipTheUserOpenedStaysOpenOnReturn(kind, YES);
      ReturnToTabAfterEntryWhileAway(kind, NO, nil, NO,
                                     "with automatic PiP off, PiP the user opened before switching tabs stays open on return");
      ReturnToTabAfterEntryWhileAway(kind, YES, nil, YES, "automatic PiP that opened while the user was away closes on return");
      ReturnToTabAfterEntryWhileAway(kind, YES, @"late", NO,
                                     "PiP the app asked for stays open on return when the page opens it after the request window");
      ReturnToTabAfterEntryWhileAway(kind, YES, @"failed", YES,
                                     "a request the page turned down does not keep a later automatic PiP open on return");
      RequestInSightThenEntryAfterTabSwitch(kind, YES);
      RequestInSightThenEntryAfterTabSwitch(kind, NO);
    }
    VideoControlsDuringHide();
    printf("%d failed\n", gFailures);
    return gFailures ? 1 : 0;
  }
}
