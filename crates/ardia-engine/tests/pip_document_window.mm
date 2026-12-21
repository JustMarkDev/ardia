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
@property(nonatomic, strong) NSDictionary *command;
@property(nonatomic, strong) NSString *frameCommand;
@end

@implementation ACFakeTab
- (void)callPage:(NSString *)kind json:(NSString *)json {
  self.command = [NSJSONSerialization JSONObjectWithData:[json dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
}
- (BOOL)hasLiveFrame:(NSString *)frame {
  return [frame isEqual:@"player"];
}
- (void)callFrame:(NSString *)frame kind:(NSString *)kind json:(NSString *)json {
  self.frameCommand = json;
}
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

static NSRect PulledOntoScreen(NSRect rect, NSScreen *screen) {
  const NSRect visible = screen.visibleFrame;
  rect.origin.x = MIN(MAX(NSMinX(rect), NSMinX(visible)), NSMaxX(visible) - NSWidth(rect));
  rect.origin.y = MIN(MAX(NSMinY(rect), NSMinY(visible)), NSMaxY(visible) - NSHeight(rect));
  return rect;
}

static void FakeChromeClasses() {
  Class core = objc_allocateClassPair(NSObject.class, "ArdiaCoreWindow", 0);
  class_addMethod(object_getClass(core), @selector(isChromeFramelessWindow:), (IMP)ChromeFramelessWindow, "B@:@");
  objc_registerClassPair(core);
  objc_registerClassPair(objc_allocateClassPair(NSView.class, "RenderWidgetHostViewCocoa", 0));
  objc_registerClassPair(objc_allocateClassPair(NSWindow.class, "NativeWidgetMacNSWindow", 0));
  Class frameless = objc_allocateClassPair(NSWindow.class, "NativeWidgetMacFramelessNSWindow", 0);
  class_addMethod(frameless, @selector(constrainFrameRect:toScreen:), imp_implementationWithBlock(^NSRect(NSWindow *, NSRect rect, NSScreen *screen) {
    return PulledOntoScreen(rect, screen ?: NSScreen.mainScreen);
  }), method_getTypeEncoding(class_getInstanceMethod(NSWindow.class, @selector(constrainFrameRect:toScreen:))));
  objc_registerClassPair(frameless);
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

static NSScreen *OutermostScreen(ArdiaPiPEdge edge) {
  NSScreen *outermost = NSScreen.screens.firstObject;
  for (NSScreen *screen in NSScreen.screens) {
    if (edge == ArdiaPiPEdgeRight ? NSMaxX(screen.frame) > NSMaxX(outermost.frame) : NSMinX(screen.frame) < NSMinX(outermost.frame)) outermost = screen;
  }
  return outermost;
}

static bool ThrowMathAloneRefuses(NSRect rect) {
  const auto screens = ardia_pip::ThrowScreens();
  return ardia_pip_throw::Shortfall(ardia_pip::ThrowRect(rect), screens.data(), (int)screens.size()) > 1e-9;
}

static void CheckTuckedWindowKeepsItsPlace() {
  NSRect everyScreen = NSZeroRect;
  for (NSScreen *each in NSScreen.screens) everyScreen = NSUnionRect(everyScreen, each.frame);
  NSWindow *window = [[NSClassFromString(@"NativeWidgetMacFramelessNSWindow") alloc] initWithContentRect:NSMakeRect(0, 0, 320, 180)
                                                                                                styleMask:NSWindowStyleMaskBorderless
                                                                                                  backing:NSBackingStoreBuffered
                                                                                                    defer:NO];
  window.releasedWhenClosed = NO;
  ArdiaPiPController *controller = [[ArdiaPiPController alloc] initWithWindow:window];
  for (ArdiaPiPEdge edge : {ArdiaPiPEdgeRight, ArdiaPiPEdgeLeft}) {
    const bool right = edge == ArdiaPiPEdgeRight;
    NSScreen *screen = OutermostScreen(edge);
    const NSRect visible = screen.visibleFrame;
    [window setFrame:NSMakeRect(NSMidX(visible) - 160, NSMidY(visible) - 90, 320, 180) display:NO];
    const NSRect tucked = [controller frameStashedAt:edge];
    Expect(ThrowMathAloneRefuses(tucked), right ? "the right tuck sits past the outermost display, where the throw math alone refuses it"
                                                : "the left tuck sits past the outermost display, where the throw math alone refuses it");
    Expect(!NSEqualRects([window constrainFrameRect:tucked toScreen:screen], tucked),
           right ? "a PiP that isn't tucked is still pulled back from the right edge" : "a PiP that isn't tucked is still pulled back from the left edge");
    [controller setStashedEdge:edge];
    Expect(NSEqualRects([window constrainFrameRect:tucked toScreen:screen], tucked),
           right ? "a PiP tucked at the right edge stays tucked when AppKit constrains it on a Space switch"
                 : "a PiP tucked at the left edge stays tucked when AppKit constrains it on a Space switch");
    NSRect lost = tucked;
    lost.origin.x = right ? NSMaxX(everyScreen) + 100 : NSMinX(everyScreen) - NSWidth(tucked) - 100;
    Expect(!NSEqualRects([window constrainFrameRect:lost toScreen:screen], lost), "a tucked PiP pushed off every screen is still pulled back");
    [controller setStashedEdge:ArdiaPiPEdgeNone];
  }
  [controller detach];
  [window close];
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

static void CheckVideoCaptions() {
  NSWindow *window = DocumentWindow();
  [window.contentView.subviews.firstObject removeFromSuperview];
  NSView *controls = [[NSView alloc] initWithFrame:window.contentView.bounds];
  controls.wantsLayer = YES;
  Class timelineClass = objc_allocateClassPair(NSView.class, "ArdiaPipGlassTimeline", 0);
  objc_registerClassPair(timelineClass);
  NSView *timeline = [[timelineClass alloc] initWithFrame:NSMakeRect(16, 6, 288, 38)];
  [controls addSubview:timeline];
  [window.contentView addSubview:controls];
  window.hasShadow = YES;
  ArdiaCoreTab *tab = (ArdiaCoreTab *)[ACFakeTab new];
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @YES, @"kind" : @"video"});
  ACFakeTab *fake = (ACFakeTab *)tab;
  ACPiPSource *source = [ACPiPSource existingForTab:tab];
  NSString *session = fake.command[@"session"];
  Expect(session.length && [fake.command[@"action"] isEqual:@"watchPictureInPictureCaptions"], "video requests captions");
  NSString *cue = [NSString stringWithFormat:@"{\"session\":\"%@\",\"text\":\"Hello\"}", session];
  ArdiaPiPOverlay *overlay = [ArdiaPiPController forWindow:window].overlay;
  [source receiveCaptions:cue frame:@"player" main:NO];
  Expect(overlay.subviews.count == 1, "unknown frame cannot add a caption");
  [source noteMediaFrame:@"player" main:NO];
  Expect([fake.frameCommand containsString:session], "late media frame receives the watch");
  [source receiveCaptions:cue frame:@"player" main:NO];
  NSTextField *label = nil;
  for (NSView *child in overlay.subviews)
    if ([child isKindOfClass:NSTextField.class]) label = (NSTextField *)child;
  [overlay layoutSubtreeIfNeeded];
  Expect([label.stringValue isEqual:@"Hello"] && NSMaxY(label.frame) < NSHeight(overlay.bounds) && ![overlay hitTest:label.frame.origin],
         "caption leaves space below and passes clicks through");
  [overlay setFrameSize:NSMakeSize(378, 189)];
  [overlay setCaptionText:@"okay, yes, obviously, yes,"];
  [overlay layoutSubtreeIfNeeded];
  Expect(!label.drawsBackground && label.maximumNumberOfLines == 2 && NSHeight(label.frame) <= 20,
         "short captions fit one line");
  auto opacity = ^CGFloat(CGFloat x, CGFloat y) {
    NSBitmapImageRep *rep = [overlay bitmapImageRepForCachingDisplayInRect:overlay.bounds];
    [overlay cacheDisplayInRect:overlay.bounds toBitmapImageRep:rep];
    return [rep colorAtX:x * rep.pixelsWide / NSWidth(overlay.bounds) y:y * rep.pixelsHigh / NSHeight(overlay.bounds)].alphaComponent;
  };
  Expect(opacity(189, 162) > 0.65 && opacity(189, 162) < 0.9 && opacity(20, 162) == 0 && opacity(189, 180) == 0,
         "a translucent caption backdrop leaves the timestamps and scrubber clear");
  ArdiaPiPController *controller = [ArdiaPiPController forWindow:window];
  NSMenu *captions = [controller.menu itemWithTitle:@"Captions"].submenu;
  NSMenu *sizes = [captions itemWithTitle:@"Text Size"].submenu;
  Expect([captions itemWithTitle:@"Classic"].state == NSControlStateValueOn &&
             [sizes itemWithTitle:@"Medium"].state == NSControlStateValueOn,
         "video menu shows caption defaults");
  [sizes performActionForItemAtIndex:[sizes indexOfItemWithTitle:@"Large"]];
  Expect([gEmitted.lastObject[@"name"] isEqual:@"pictureInPictureCaptionMenu"] &&
             [gEmitted.lastObject[@"payload"] isEqual:@{@"size" : @115}], "size menu sends a native caption choice");
  [captions performActionForItemAtIndex:[captions indexOfItemWithTitle:@"Customize Captions…"]];
  Expect([gEmitted.lastObject[@"payload"] isEqual:@{@"action" : @"customize"}], "menu opens caption customization");
  NSDictionary *defaults = ardia_pip::CaptionPreferences();
  CGFloat baseline = NSMaxY(label.frame);
  CGFloat normalSize = label.font.pointSize;
  NSMutableDictionary *style = [defaults mutableCopy];
  style[@"opacity"] = @0;
  ardia_pip::SetCaptionPreferences(style);
  [overlay layoutSubtreeIfNeeded];
  Expect(label.layer.shadowOpacity > 0 && opacity(189, 162) < 0.3, "shadow clears an existing backdrop without a new cue");
  [style addEntriesFromDictionary:@{@"weight" : @"bold", @"size" : @130, @"opacity" : @100, @"position" : @"top", @"lines" : @1}];
  ardia_pip::SetCaptionPreferences(style);
  [overlay layoutSubtreeIfNeeded];
  Expect(label.font.pointSize > normalSize && NSMaxY(label.frame) < 70 && label.maximumNumberOfLines == 1 &&
             [label.stringValue isEqual:@"okay, yes, obviously, yes,"], "live settings restyle the current cue in place");
  NSMenu *updated = [controller.menu itemWithTitle:@"Captions"].submenu;
  Expect([updated itemWithTitle:@"High Contrast"].state == NSControlStateValueOn &&
             [[updated itemWithTitle:@"Text Size"].submenu itemWithTitle:@"Extra Large"].state == NSControlStateValueOn,
         "caption menu reflects settings changes");
  ardia_pip::SetCaptionPreferences(defaults);
  [overlay layoutSubtreeIfNeeded];
  Expect(NSMaxY(label.frame) == baseline && label.font.pointSize == normalSize, "reset restores the current cue");
  auto showControls = ^(BOOL shown) {
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
      context.duration = 0.2;
      controls.animator.alphaValue = shown ? 1 : 0;
    } completionHandler:nil];
    [overlay layoutSubtreeIfNeeded];
  };
  showControls(NO);
  Expect(NSMaxY(label.frame) >= 176 && opacity(189, 180) > 0.65, "auto-hide lowers the current caption and backdrop without a new cue");
  showControls(YES);
  Expect(NSMaxY(label.frame) == baseline, "showing the seek bar raises the same cue");
  timeline.hidden = YES;
  [overlay layoutSubtreeIfNeeded];
  Expect(NSMaxY(label.frame) >= 176, "live streams without a seek bar use the lower position");
  timeline.hidden = NO;
  [overlay layoutSubtreeIfNeeded];
  Expect(NSMaxY(label.frame) == baseline, "restoring the seek bar makes room for the scrubber again");
  [overlay setCaptionText:@"Turns out, shocker, that opened a lot of doors for me, too."];
  [overlay layoutSubtreeIfNeeded];
  Expect(NSHeight(label.frame) > 20 && NSMinY(label.frame) >= 119 && NSMaxY(label.frame) == baseline && baseline <= 165 &&
             NSMinX(label.frame) >= 66 && NSMaxX(label.frame) <= 312,
         "two lines clear playback buttons, timestamps and expanded scrubber without moving the bottom edge");
  [overlay setFrameSize:NSMakeSize(320, 160)];
  [overlay layoutSubtreeIfNeeded];
  Expect(NSMinY(label.frame) >= 105 && NSMaxY(label.frame) <= 135, "default window keeps the padded caption below play");
  [overlay setFrameSize:NSMakeSize(260, 130)];
  [overlay setCaptionText:@"One line\nAnother line"];
  [overlay layoutSubtreeIfNeeded];
  Expect(NSMinX(label.frame) >= 40 && NSMaxX(label.frame) <= 220 && NSMaxY(label.frame) <= 41 && NSHeight(label.frame) > 18,
         "compact windows keep two lines between the corner buttons and above play");
  showControls(NO);
  Expect(NSMaxY(label.frame) >= 120, "compact captions return to the bottom when controls fade");
  showControls(YES);
  Expect(NSMaxY(label.frame) <= 41, "compact captions clear the controls when they return");
  [overlay setFrameSize:NSMakeSize(378, 189)];
  [overlay setCaptionText:[@"word " stringByPaddingToLength:300 withString:@"word " startingAtIndex:0]];
  [overlay layoutSubtreeIfNeeded];
  Expect(NSMinY(label.frame) >= 119 && NSMaxY(label.frame) == baseline, "long cues stay inside the two-line area after resizing");
  [overlay setFrameSize:NSMakeSize(260, 130)];
  [style addEntriesFromDictionary:@{@"size" : @140, @"lines" : @3, @"position" : @"bottom"}];
  ardia_pip::SetCaptionPreferences(style);
  [overlay layoutSubtreeIfNeeded];
  Expect(NSMaxY(label.frame) <= 42 && NSMinY(label.frame) >= 0, "large text clears controls in compact PiP");
  timeline.hidden = YES;
  [overlay layoutSubtreeIfNeeded];
  Expect(NSMaxY(label.frame) <= 42 && NSMinY(label.frame) >= 0 && label.maximumNumberOfLines < 3,
         "live captions avoid the play button even without a seek bar");
  showControls(NO);
  Expect(label.maximumNumberOfLines == 3 && NSMaxY(label.frame) >= 120, "hidden controls restore all three lines");
  timeline.hidden = NO;
  ardia_pip::SetCaptionPreferences(defaults);
  NSString *clear = [cue stringByReplacingOccurrencesOfString:@"Hello" withString:@""];
  [source receiveCaptions:clear frame:@"" main:YES];
  [source receiveCaptions:[clear stringByReplacingOccurrencesOfString:session withString:@"expired"] frame:@"player" main:NO];
  Expect(!label.hidden, "another frame or stale session cannot clear the cue");
  [source receiveCaptions:clear frame:@"player" main:NO];
  Expect(label.hidden, "empty cue clears the overlay");
  Expect(opacity(189, 162) == 0, "empty cue removes the backdrop");
  [source receiveCaptions:cue frame:@"player" main:NO];
  ardia_pip::TabChangedPictureInPicture(tab, @{@"active" : @NO, @"kind" : @"video", @"closedBy" : @"user"});
  [source receiveCaptions:cue frame:@"player" main:NO];
  Expect(label.hidden && [fake.command[@"action"] isEqual:@"stopPictureInPictureCaptions"] &&
             [fake.command[@"session"] isEqual:session] && [fake.frameCommand containsString:@"stopPictureInPictureCaptions"],
         "exit stops both watches and rejects late cues");
  NSUInteger events = gEmitted.count;
  [sizes performActionForItemAtIndex:[sizes indexOfItemWithTitle:@"Large"]];
  Expect(gEmitted.count == events, "an expired menu cannot change caption settings");
  [window close];
}

int main() {
  @autoreleasepool {
    gEmitted = [NSMutableArray array];
    FakeChromeClasses();
    [NSApplication sharedApplication];
    ardia_pip::Install();
    CheckLittleLinkWindow();
    CheckVideoCaptions();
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
    Expect(![(ACFakeTab *)tab command], "document PiP never watches captions");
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
    CheckTuckedWindowKeepsItsPlace();
    printf("%d failed\n", gFailures);
    return gFailures ? 1 : 0;
  }
}
