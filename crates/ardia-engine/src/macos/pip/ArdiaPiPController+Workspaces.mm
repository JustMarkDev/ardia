#import "../bridge.h"
#import "ArdiaPictureInPictureInternal.h"
#import "ACPiPHost.h"

#import <objc/runtime.h>

using namespace ardia_pip;

namespace {

const void *const kFloatsOverWorkspacesKey = &kFloatsOverWorkspacesKey;

BOOL FloatsOverWorkspaces(NSWindow *window) {
  if ([ArdiaPiPController forWindow:window] || objc_getAssociatedObject(window, kFloatsOverWorkspacesKey)) return YES;
  if (!IsChromeFloatingWindow(window)) return NO;
  objc_setAssociatedObject(window, kFloatsOverWorkspacesKey, @YES, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  return YES;
}

void AnswerSystemFloatingSubrole(Class windowClass) {
  SEL subrole = @selector(accessibilitySubrole);
  Method inherited = class_getInstanceMethod(windowClass, subrole);
  if (!inherited) return;
  auto chrome = (NSAccessibilitySubrole (*)(id, SEL))method_getImplementation(inherited);
  IMP floating = imp_implementationWithBlock(^NSAccessibilitySubrole(NSWindow *window) {
    return FloatsOverWorkspaces(window) ? NSAccessibilitySystemFloatingWindowSubrole : chrome(window, subrole);
  });
  if (!class_addMethod(windowClass, subrole, floating, method_getTypeEncoding(inherited))) method_setImplementation(inherited, floating);
}

void JoinBeforeFirstShown(NSWindow *window) {
  if (window.visible || window.level < NSFloatingWindowLevel || !(window.collectionBehavior & NSWindowCollectionBehaviorCanJoinAllSpaces)) return;
  JoinFullScreenSpaces(window);
}

const void *const kJoinsFullScreenSpacesKey = &kJoinsFullScreenSpacesKey;

BOOL MarkedToJoinFullScreenSpaces(NSWindow *window) { return objc_getAssociatedObject(window, kJoinsFullScreenSpacesKey) != nil; }

void AnswerNonactivatingPanelForMarkedWindows() {
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    ardia_runtime::ReplaceMethod(NSWindow.class, @selector(_isNonactivatingPanel), ^id(IMP original) {
      return ^BOOL(NSWindow *window) {
        return MarkedToJoinFullScreenSpaces(window) || ((BOOL (*)(id, SEL))original)(window, @selector(_isNonactivatingPanel));
      };
    });
  });
}

NSWindowCollectionBehavior LittleWindowBehavior(NSWindow *window, NSWindowCollectionBehavior behavior) {
  AnswerNonactivatingPanelForMarkedWindows();
  objc_setAssociatedObject(window, kJoinsFullScreenSpacesKey, @YES, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  const NSWindowCollectionBehavior exclusive = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenPrimary |
                                               NSWindowCollectionBehaviorFullScreenNone;
  return (behavior & ~exclusive) | NSWindowCollectionBehaviorMoveToActiveSpace | NSWindowCollectionBehaviorFullScreenAuxiliary;
}

__weak NSWindow *gPopupOpener;
__weak NSWindow *gOpeningPopup;
uint64_t gPopupGeneration;

BOOL FollowsToActiveSpace(NSWindow *opener) {
  return MarkedToJoinFullScreenSpaces(opener) && (opener.collectionBehavior & NSWindowCollectionBehaviorMoveToActiveSpace);
}

void FloatWithOpener(NSWindow *popup, NSWindow *opener) {
  if (opener.level >= NSFloatingWindowLevel && popup.level < opener.level) popup.level = opener.level;
}

void SettleWhenOpenerCloses(NSWindow *popup, NSWindow *opener, NSAccessibilitySubrole subrole = nil) {
  if (popup.level < NSFloatingWindowLevel) return;
  NSAccessibilitySubrole original = subrole ? popup.accessibilitySubrole : nil;
  if (subrole) popup.accessibilitySubrole = subrole;
  __weak NSWindow *floating = popup, *parent = opener;
  __block id token = [NSNotificationCenter.defaultCenter
      addObserverForName:NSWindowWillCloseNotification
                  object:nil
                   queue:nil
              usingBlock:^(NSNotification *note) {
                if (note.object != parent && note.object != floating) return;
                [NSNotificationCenter.defaultCenter removeObserver:token];
                token = nil;
                if (note.object != parent) return;
                floating.level = NSNormalWindowLevel;
                if (subrole) floating.accessibilitySubrole = original;
              }];
}

void FollowLittleWindow(Class windowClass) {
  ardia_runtime::ReplaceMethod(windowClass, @selector(setCollectionBehavior:), ^id(IMP original) {
    return ^(NSWindow *window, NSWindowCollectionBehavior behavior) {
      if (gPopupOpener && (!gOpeningPopup || gOpeningPopup == window) && !window.visible &&
          (behavior & NSWindowCollectionBehaviorFullScreenPrimary)) {
        gOpeningPopup = window;
        if (FollowsToActiveSpace(gPopupOpener)) behavior = LittleWindowBehavior(window, behavior);
        FloatWithOpener(window, gPopupOpener);
      }
      ((void (*)(id, SEL, NSWindowCollectionBehavior))original)(window, @selector(setCollectionBehavior:), behavior);
    };
  });
}

void JoinWhenChromeMakesItFloat(Class windowClass) {
  ardia_runtime::ReplaceMethod(windowClass, @selector(setCollectionBehavior:), ^id(IMP original) {
    return ^(NSWindow *window, NSWindowCollectionBehavior behavior) {
      ((void (*)(id, SEL, NSWindowCollectionBehavior))original)(window, @selector(setCollectionBehavior:), behavior);
      JoinBeforeFirstShown(window);
    };
  });
  ardia_runtime::ReplaceMethod(windowClass, @selector(setLevel:), ^id(IMP original) {
    return ^(NSWindow *window, NSWindowLevel level) {
      ((void (*)(id, SEL, NSWindowLevel))original)(window, @selector(setLevel:), level);
      JoinBeforeFirstShown(window);
    };
  });
}

}

namespace ardia_pip {

BOOL JoinsFullScreenSpaces(NSWindow *window) {
  const NSWindowCollectionBehavior needed =
      NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary;
  const BOOL nonactivating = [window respondsToSelector:@selector(_isNonactivatingPanel)] && [window _isNonactivatingPanel];
  return nonactivating && (window.collectionBehavior & needed) == needed;
}

void JoinFullScreenSpaces(NSWindow *window) {
  const NSWindowCollectionBehavior exclusive = NSWindowCollectionBehaviorPrimary | NSWindowCollectionBehaviorAuxiliary |
                                               NSWindowCollectionBehaviorFullScreenPrimary | NSWindowCollectionBehaviorFullScreenNone;
  const NSWindowCollectionBehavior joined = (window.collectionBehavior & ~exclusive) | NSWindowCollectionBehaviorCanJoinAllSpaces |
                                            NSWindowCollectionBehaviorFullScreenAuxiliary;
  if (joined != window.collectionBehavior) window.collectionBehavior = joined;
  objc_setAssociatedObject(window, kJoinsFullScreenSpacesKey, @YES, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}

void FloatOverActiveSpace(NSWindow *window) {
  AnswerNonactivatingPanelForMarkedWindows();
  window.collectionBehavior &= ~NSWindowCollectionBehaviorMoveToActiveSpace;
  JoinFullScreenSpaces(window);
  PreventActivation(window);
}

}

extern "C" void ardia_bridge_prepare_little_link_window(void *window) {
  if (!window || !NSThread.isMainThread) return;
  NSWindow *preview = (__bridge NSWindow *)window;
  for (NSWindow *other in NSApp.windows) {
    if (other == preview || !(other.styleMask & NSWindowStyleMaskFullScreen) || other.isOnActiveSpace || other.miniaturized) continue;
    preview.collectionBehavior = LittleWindowBehavior(preview, preview.collectionBehavior);
    return;
  }
}

void ardia_host::PreparePagePopup(NSWindow *popup, NSWindow *opener) {
  if (!opener) return;
  if (FollowsToActiveSpace(opener)) popup.collectionBehavior = LittleWindowBehavior(popup, popup.collectionBehavior);
  if (opener.level < NSFloatingWindowLevel) return;
  FloatWithOpener(popup, opener);
  SettleWhenOpenerCloses(popup, opener, NSAccessibilityFloatingWindowSubrole);
}

void ardia_host::ChromeAppWindowFrom(NSWindow *opener) {
  const uint64_t generation = ++gPopupGeneration;
  gOpeningPopup = nil;
  gPopupOpener = nil;
  if (!opener || (!FollowsToActiveSpace(opener) && opener.level < NSFloatingWindowLevel)) return;
  gPopupOpener = opener;
  dispatch_async(dispatch_get_main_queue(), ^{
    if (generation != gPopupGeneration) return;
    NSWindow *popup = gOpeningPopup;
    NSWindow *popupOpener = gPopupOpener;
    gPopupOpener = nil;
    gOpeningPopup = nil;
    if (!popup || !popupOpener) return;
    FloatWithOpener(popup, popupOpener);
    SettleWhenOpenerCloses(popup, popupOpener);
  });
}

@implementation ArdiaPiPController (Workspaces)

+ (void)installWorkspaceHooks {
  FollowLittleWindow(NSClassFromString(@"NativeWidgetMacNSWindow"));
  Class frameless = NSClassFromString(@"NativeWidgetMacFramelessNSWindow");
  if (!frameless) return;
  AnswerSystemFloatingSubrole(frameless);
  AnswerNonactivatingPanelForMarkedWindows();
  JoinWhenChromeMakesItFloat(frameless);
}

@end
