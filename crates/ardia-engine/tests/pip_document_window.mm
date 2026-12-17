#import "../src/macos/bridge.h"
#import "ArdiaPictureInPictureInternal.h"
#import "ArdiaPiPWindowEdge.h"

#import <objc/runtime.h>

#include <cstdio>

static NSMutableArray<NSDictionary *> *gEmitted;
static __weak NSWindow *gChromeWindow;

void ACPiPEmit(NSDictionary *event) { [gEmitted addObject:event]; }

uint64_t ACPiPTabIdent(ArdiaCoreTab *tab) { return tab ? 7 : 0; }

extern "C" bool ardia_bridge_background_guard_installed(void) { return true; }

@interface ACFakeTab : NSObject
@end

@implementation ACFakeTab
- (NSString *)url {
  return @"https://meet.example/";
}
@end

static int gFailures;

static void Expect(bool held, const char *what) {
  printf("%s %s\n", held ? "ok" : "FAILED", what);
  if (!held) gFailures++;
}

static void DrainMainQueue() {
  __block bool drained = false;
  dispatch_async(dispatch_get_main_queue(), ^{
    drained = true;
    CFRunLoopStop(CFRunLoopGetMain());
  });
  CFRunLoopRunInMode(kCFRunLoopDefaultMode, 5, false);
  Expect(drained, "the main queue reached the popup settlement barrier");
}

@interface ACMainWindowStandIn : NSWindow
@property(nonatomic) BOOL fullScreenElsewhere;
@end

@implementation ACMainWindowStandIn
- (NSWindowStyleMask)styleMask {
  return self.fullScreenElsewhere ? super.styleMask | NSWindowStyleMaskFullScreen : super.styleMask;
}
- (BOOL)isOnActiveSpace {
  return !self.fullScreenElsewhere;
}
@end

static void CheckLittleLinkWindow() {
  ACMainWindowStandIn *main = [[ACMainWindowStandIn alloc] initWithContentRect:NSMakeRect(0, 0, 800, 600)
                                                                    styleMask:NSWindowStyleMaskTitled
                                                                      backing:NSBackingStoreBuffered
                                                                        defer:NO];
  NSWindow *preview = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 500, 350)
                                                 styleMask:NSWindowStyleMaskTitled
                                                   backing:NSBackingStoreBuffered
                                                     defer:NO];
  main.releasedWhenClosed = preview.releasedWhenClosed = NO;
  const auto original = preview.collectionBehavior;
  ardia_bridge_prepare_little_link_window((__bridge void *)preview);
  Expect(preview.collectionBehavior == original && ![preview _isNonactivatingPanel], "an ordinary desktop keeps its link behavior");
  main.fullScreenElsewhere = YES;
  ardia_bridge_prepare_little_link_window((__bridge void *)preview);
  Expect(!preview.visible && [preview _isNonactivatingPanel], "the link preview can join another app before first display");
  Expect((preview.collectionBehavior & NSWindowCollectionBehaviorFullScreenAuxiliary) &&
             (preview.collectionBehavior & NSWindowCollectionBehaviorMoveToActiveSpace) &&
             !(preview.collectionBehavior & NSWindowCollectionBehaviorCanJoinAllSpaces),
         "only the active Space gets the preview");
  Expect(preview.level == NSNormalWindowLevel && !ardia_pip::PreventsActivation(preview), "normal stacking and click activation remain");
  Expect(![main _isNonactivatingPanel], "the main browser window is unchanged");
  Class chrome = NSClassFromString(@"NativeWidgetMacNSWindow");
  auto popout = ^NSWindow *{
    NSWindow *window = [[chrome alloc] initWithContentRect:NSMakeRect(0, 0, 380, 630)
                                                styleMask:NSWindowStyleMaskTitled
                                                  backing:NSBackingStoreBuffered
                                                    defer:NO];
    window.releasedWhenClosed = NO;
    window.collectionBehavior = NSWindowCollectionBehaviorFullScreenPrimary;
    return window;
  };
  NSWindow *ordinary = popout();
  Expect(![ordinary _isNonactivatingPanel], "unrelated app windows retain their normal behavior");
  ardia_host::ChromeAppWindowFrom(preview);
  NSWindow *unlock = popout();
  Expect([unlock _isNonactivatingPanel] && (unlock.collectionBehavior & NSWindowCollectionBehaviorFullScreenAuxiliary) &&
             (unlock.collectionBehavior & NSWindowCollectionBehaviorMoveToActiveSpace) &&
             !(unlock.collectionBehavior & (NSWindowCollectionBehaviorFullScreenPrimary | NSWindowCollectionBehaviorCanJoinAllSpaces)),
         "a browser popup follows the link preview on the active Space");
  Expect(unlock.level == NSNormalWindowLevel && !ardia_pip::PreventsActivation(unlock), "the popup can take keyboard focus");
  NSWindow *next = popout();
  Expect(![next _isNonactivatingPanel] && (next.collectionBehavior & NSWindowCollectionBehaviorFullScreenPrimary),
         "the next window does not inherit the popup behavior");
  DrainMainQueue();
  NSWindow *little = popout();
  little.level = NSFloatingWindowLevel;
  NSWindow *chooser = popout();
  NSAccessibilitySubrole originalSubrole = chooser.accessibilitySubrole;
  ardia_host::PreparePagePopup(chooser, little);
  Expect(chooser.level == little.level && [chooser.accessibilitySubrole isEqualToString:NSAccessibilityFloatingWindowSubrole],
         "the account chooser floats with Little Ardia before it is shown");
  Expect(!ardia_pip::PreventsActivation(chooser), "a page popup can accept sign-in input");
  NSWindow *cancelled = popout();
  ardia_host::PreparePagePopup(cancelled, little);
  [cancelled close];
  Expect(little.level == NSFloatingWindowLevel, "cancelling sign-in leaves Little Ardia floating");
  NSWindow *desktop = popout();
  ardia_host::PreparePagePopup(desktop, ordinary);
  Expect(desktop.level == NSNormalWindowLevel && desktop.collectionBehavior == ordinary.collectionBehavior,
         "a normal browser's page popup keeps its level and Space behavior");
  NSWindow *provider = popout();
  ardia_host::PreparePagePopup(provider, preview);
  Expect((provider.collectionBehavior & NSWindowCollectionBehaviorMoveToActiveSpace) &&
             (provider.collectionBehavior & NSWindowCollectionBehaviorFullScreenAuxiliary),
         "a page popup follows a link preview onto its active Space");
  [provider close];
  [desktop close];
  ardia_host::ChromeAppWindowFrom(little);
  NSWindow *floated = popout();
  Expect(floated.level == NSFloatingWindowLevel, "a popup from a floating window opens at its level");
  Expect(![floated _isNonactivatingPanel] && (floated.collectionBehavior & NSWindowCollectionBehaviorFullScreenPrimary),
         "a popup on an ordinary desktop keeps its Space behavior");
  floated.level = NSNormalWindowLevel;
  DrainMainQueue();
  Expect(floated.level == NSFloatingWindowLevel, "a level Chrome sets while opening the popup does not put it behind");
  ardia_host::ChromeAppWindowFrom(preview);
  NSWindow *first = popout();
  __block NSWindow *second = nil;
  dispatch_async(dispatch_get_main_queue(), ^{
    second.level = NSNormalWindowLevel;
  });
  ardia_host::ChromeAppWindowFrom(little);
  second = popout();
  Expect(second.level == NSFloatingWindowLevel, "the second popup immediately inherits its own opener's level");
  DrainMainQueue();
  Expect(second.level == NSFloatingWindowLevel, "the first popup's callback leaves the second free to reapply its floating level");
  NSWindow *later = popout();
  Expect(later.level == NSNormalWindowLevel, "a window opened afterwards stays at the normal level");
  [little close];
  Expect(chooser.level == NSNormalWindowLevel, "a sign-in popup left open stops floating when Little Ardia closes");
  Expect([chooser.accessibilitySubrole isEqualToString:originalSubrole], "the surviving popup regains its original accessibility subrole");
  [chooser close];
  Expect(floated.level == NSNormalWindowLevel, "the popup stops floating once its opener closes");
  Expect(second.level == NSNormalWindowLevel, "the second popup stops floating when its own opener closes");
  [second close];
  [first close];
  [later close];
  [floated close];
  [next close];
  [unlock close];
  [ordinary close];
  main.fullScreenElsewhere = NO;
  [preview close];
  [main close];
}

static BOOL ChromeFramelessWindow(id, SEL, NSWindow *window) { return window && window == gChromeWindow; }

static void FakeChromeClasses() {
  Class core = objc_allocateClassPair(NSObject.class, "ArdiaCoreWindow", 0);
  class_addMethod(object_getClass(core), @selector(isChromeFramelessWindow:), (IMP)ChromeFramelessWindow, "B@:@");
  objc_registerClassPair(core);
  objc_registerClassPair(objc_allocateClassPair(NSView.class, "RenderWidgetHostViewCocoa", 0));
  objc_registerClassPair(objc_allocateClassPair(NSWindow.class, "NativeWidgetMacNSWindow", 0));
  objc_registerClassPair(objc_allocateClassPair(NSWindow.class, "NativeWidgetMacFramelessNSWindow", 0));
}

static NSWindow *DocumentWindow() {
  Class frameless = NSClassFromString(@"NativeWidgetMacFramelessNSWindow");
  NSWindow *window = [[frameless alloc] initWithContentRect:NSMakeRect(40, 40, 320, 180)
                                                 styleMask:NSWindowStyleMaskBorderless
                                                   backing:NSBackingStoreBuffered
                                                     defer:NO];
  window.releasedWhenClosed = NO;
  window.alphaValue = 0;
  window.ignoresMouseEvents = YES;
  window.level = NSFloatingWindowLevel;
  window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces;
  Class page = NSClassFromString(@"RenderWidgetHostViewCocoa");
  [window.contentView addSubview:[[page alloc] initWithFrame:window.contentView.bounds]];
  gChromeWindow = window;
  [window orderFront:nil];
  return window;
}

static BOOL SendScroll(NSWindow *window, CGScrollPhase phase) {
  CGEventRef scroll = CGEventCreateScrollWheelEvent2(nullptr, kCGScrollEventUnitPixel, 2, 0, 0, 0);
  CGEventSetLocation(scroll, CGPointMake(NSMidX(window.frame), NSMaxY(NSScreen.screens.firstObject.frame) - NSMidY(window.frame)));
  CGEventSetIntegerValueField(scroll, kCGScrollWheelEventIsContinuous, 1);
  CGEventSetIntegerValueField(scroll, kCGScrollWheelEventScrollPhase, phase);
  NSEvent *event = [NSEvent eventWithCGEvent:scroll];
  CFRelease(scroll);
  return [ArdiaPiPController handleSwipe:event];
}

static void CheckFingersRestingOnVideo() {
  NSWindow *window = [[NSClassFromString(@"NativeWidgetMacFramelessNSWindow") alloc] initWithContentRect:NSMakeRect(40, 40, 320, 180)
                                                                                              styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskResizable
                                                                                                backing:NSBackingStoreBuffered
                                                                                                  defer:NO];
  window.releasedWhenClosed = NO;
  window.alphaValue = 0;
  window.hasShadow = YES;
  window.level = NSFloatingWindowLevel;
  window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces;
  gChromeWindow = window;
  [window orderFront:nil];
  ArdiaCoreTab *tab = (ArdiaCoreTab *)[ACFakeTab new];
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @YES, @"kind" : @"video"});
  Expect([ArdiaPiPZoom zooms:window], "a video window that nobody has moved can be pinched");
  const NSInteger before = ardia_pip::gActivations;
  Expect(!SendScroll(window, kCGScrollPhaseMayBegin), "fingers resting on the video are not a move");
  Expect(ardia_pip::gActivations == before + 1, "fingers resting on the video bring it forward, so the pinch that follows reaches it");
  SendScroll(window, kCGScrollPhaseCancelled);
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @NO, @"kind" : @"video", @"closedBy" : @"user"});
  [window close];
}

static void CheckResizingKeepsWindowEdge() {
  NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 320, 180)
                                               styleMask:NSWindowStyleMaskBorderless
                                                 backing:NSBackingStoreBuffered
                                                   defer:YES];
  window.releasedWhenClosed = NO;
  for (NSAppearanceName look in @[ NSAppearanceNameAqua, NSAppearanceNameDarkAqua ]) {
    window.appearance = [NSAppearance appearanceNamed:look];
    CALayer *card = [CALayer layer], *clip = [CALayer layer];
    [card addSublayer:clip];
    const ardia_pip::WindowEdge edge = ardia_pip::MakeWindowEdge(card, clip, window);
    ardia_pip::PlaceWindowEdge(edge, CGSizeMake(640, 360), 20);
    Expect([card.sublayers isEqualToArray:@[ edge.shadow, edge.outer, clip, edge.inner ]], "the border is drawn over the video and the shadow under it");
    Expect(CGSizeEqualToSize(edge.inner.frame.size, CGSizeMake(640, 360)) && edge.inner.borderWidth > 0, "a resizing video keeps its border");
    Expect(CGRectEqualToRect(CGPathGetBoundingBox(edge.shadow.shadowPath), CGRectMake(0, 0, 640, 360)) && edge.shadow.shadowOpacity > 0,
           "a resizing video keeps its shadow");
    Expect((edge.outer.borderWidth > 0) == [look isEqualToString:NSAppearanceNameDarkAqua], "only the dark window has a solid outer line");
  }
  [window close];
}

static BOOL EmittedDocumentEntry() {
  for (NSDictionary *event in gEmitted)
    if ([event[@"name"] isEqual:@"pictureInPicture"] && [event[@"payload"][@"kind"] isEqual:@"document"]) return YES;
  return NO;
}

int main() {
  @autoreleasepool {
    gEmitted = [NSMutableArray array];
    FakeChromeClasses();
    [NSApplication sharedApplication];
    ardia_pip::Install();
    CheckLittleLinkWindow();
    NSWindow *window = DocumentWindow();
    ArdiaCoreTab *tab = (ArdiaCoreTab *)[ACFakeTab new];

    Expect(window.visible && ardia_pip::IsChromeDocumentPictureInPicture(window) && ardia_pip::IsChromeFloatingWindow(window),
           "the stand-in window reads as Chrome's document Picture in Picture");
    Expect(ardia_pip::JoinsFullScreenSpaces(window), "Chrome's floating window answers as a nonactivating panel before it opens");
    Expect(!ardia_pip::PreventsActivation(window), "a fresh document window still activates the app");

    ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @YES, @"kind" : @"document"});
    Expect(EmittedDocumentEntry(), "the document window is found and reported");
    Expect(ardia_pip::PreventsActivation(window), "a press or drag on the document window leaves the app in the back");
    Expect(ardia_pip::JoinsFullScreenSpaces(window), "the document window still joins full-screen Spaces");

    BOOL fromOtherApp = YES;
    Expect(!ardia_pip::TabRequestedActivationFor(tab, NO, &fromOtherApp) && !fromOtherApp,
           "the page's own activation request is left to the page");

    const NSInteger activationsBefore = ardia_pip::gActivations;
    Expect(ardia_pip::TabRequestedActivationFor(tab, YES, &fromOtherApp), "Back to Tab from the document window is handled");
    Expect(ardia_pip::gActivations == activationsBefore + 1, "Back to Tab from the document window activates the app");
    Expect(fromOtherApp == !NSApp.isActive, "Back to Tab reports whether it came from another app");

    ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @NO, @"kind" : @"document", @"closedBy" : @"user"});
    Expect(!ardia_pip::TabRequestedActivationFor(tab, YES, &fromOtherApp), "a closed document window is not brought back to");

    ArdiaCoreTab *videoTab = (ArdiaCoreTab *)[ACFakeTab new];
    ardia_pip::TabChangedPictureInPicture(videoTab, @{@"active" : @YES, @"kind" : @"video"});
    const NSInteger activationsBeforeVideo = ardia_pip::gActivations;
    Expect(!ardia_pip::TabRequestedActivationFor(videoTab, YES, &fromOtherApp) && ardia_pip::gActivations == activationsBeforeVideo,
           "a video PiP without its window is left to the video Back to Tab path");
    ardia_pip::TabChangedPictureInPicture(videoTab, @{@"active" : @NO, @"kind" : @"video", @"closedBy" : @"user"});

    [window close];
    CheckFingersRestingOnVideo();
    CheckResizingKeepsWindowEdge();
    printf("%d failed\n", gFailures);
    return gFailures ? 1 : 0;
  }
}
