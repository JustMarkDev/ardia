#import "kept_panels.h"

#import <objc/runtime.h>

#include <initializer_list>

@interface ACPanelQuestion : NSObject
@property(nonatomic, strong) NSSavePanel *asked;
@property(nonatomic, strong) NSSavePanel *shown;
@property(nonatomic, copy) kept_panels::Finish finish;
@property(nonatomic, strong) id formatWatch;
@property(nonatomic) BOOL answered;
@property(nonatomic) kept_panels::Session session;
@end

@implementation ACPanelQuestion
@end

namespace kept_panels {
namespace {

const void *const kPicksKey = &kPicksKey;
const void *const kKeptKey = &kKeptKey;
constexpr int64_t kDetachedGrace = NSEC_PER_SEC;

bool Shares(Session asking, NSWindow *window, const Desk &desk) {
  const Session session = desk.sessionOf(window);
  if (!asking.profile || !session.profile) return false;
  return asking.isPrivate ? session.isPrivate && session.profile == asking.profile : !session.isPrivate;
}

bool MayAskAgain(Session asking, const Desk &desk) {
  if (desk.quitting() || !asking.profile) return false;
  if (!asking.isPrivate) return true;
  for (NSWindow *window in NSApp.windows)
    if ((window.visible || window.miniaturized) && Shares(asking, window, desk)) return true;
  return false;
}

bool CanHost(NSWindow *window, Session asking, const Desk &desk) {
  return window.visible && !window.miniaturized && window.onActiveSpace && !window.attachedSheet && !window.sheetParent &&
         (window.styleMask & NSWindowStyleMaskTitled) && window.level == NSNormalWindowLevel && Shares(asking, window, desk);
}

NSWindow *Host(NSWindow *asked, Session asking, const Desk &desk) {
  if (CanHost(asked, asking, desk)) return asked;
  for (NSWindow *window in NSApp.orderedWindows)
    if (CanHost(window, asking, desk)) return window;
  return nil;
}

NSSavePanel *Replacement(NSSavePanel *lost) {
  NSSavePanel *fresh = [NSSavePanel savePanel];
  fresh.title = lost.title;
  fresh.message = lost.message;
  fresh.prompt = lost.prompt;
  fresh.nameFieldLabel = lost.nameFieldLabel;
  fresh.allowedContentTypes = lost.allowedContentTypes;
  fresh.allowsOtherFileTypes = lost.allowsOtherFileTypes;
  fresh.canSelectHiddenExtension = lost.canSelectHiddenExtension;
  fresh.extensionHidden = lost.extensionHidden;
  fresh.canCreateDirectories = lost.canCreateDirectories;
  fresh.treatsFilePackagesAsDirectories = lost.treatsFilePackagesAsDirectories;
  fresh.showsHiddenFiles = lost.showsHiddenFiles;
  fresh.showsTagField = lost.showsTagField;
  fresh.tagNames = lost.tagNames;
  fresh.directoryURL = lost.directoryURL;
  fresh.nameFieldStringValue = lost.nameFieldStringValue;
  fresh.delegate = lost.delegate;
  NSView *accessory = lost.accessoryView;
  lost.accessoryView = nil;
  fresh.accessoryView = accessory;
  return fresh;
}

NSPopUpButton *FormatMenu(NSView *view) {
  if ([view isKindOfClass:NSPopUpButton.class]) return (NSPopUpButton *)view;
  for (NSView *child in view.subviews)
    if (NSPopUpButton *found = FormatMenu(child)) return found;
  return nil;
}

void FollowFormat(ACPanelQuestion *question) {
  NSMenu *menu = FormatMenu(question.shown.accessoryView).menu;
  if (!menu || question.formatWatch) return;
  __weak ACPanelQuestion *asking = question;
  question.formatWatch = [NSNotificationCenter.defaultCenter addObserverForName:NSMenuDidSendActionNotification
                                                                         object:menu
                                                                          queue:nil
                                                                     usingBlock:^(NSNotification *) {
                                                                       asking.shown.allowedContentTypes = asking.asked.allowedContentTypes;
                                                                     }];
}

void Dismiss(NSSavePanel *panel) {
  if (NSWindow *holder = panel.sheetParent) [holder endSheet:panel returnCode:NSModalResponseCancel];
  else if (panel.visible) [panel cancel:nil];
  [panel orderOut:nil];
}

void Answer(ACPanelQuestion *question, NSSavePanel *panel, NSModalResponse response) {
  NSSavePanel *shown = question.shown, *asked = question.asked;
  if (question.answered || (panel != shown && response != NSModalResponseOK)) return;
  question.answered = YES;
  if (question.formatWatch) [NSNotificationCenter.defaultCenter removeObserver:question.formatWatch];
  question.shown = nil;
  if (response == NSModalResponseOK && panel != asked && panel.URL) {
    ReturnPicks(asked, @[ panel.URL ]);
    asked.tagNames = panel.tagNames;
  }
  if (shown && shown != asked) {
    NSView *accessory = shown.accessoryView;
    shown.accessoryView = nil;
    asked.accessoryView = accessory;
  }
  if (shown && shown != panel) Dismiss(shown);
  question.finish(response);
}

void Watch(ACPanelQuestion *question, NSSavePanel *panel, NSWindow *parent, Desk desk, void (^begin)(Finish finish));

void AskAgain(ACPanelQuestion *question, NSSavePanel *lost, NSWindow *parent, Desk desk) {
  if (question.answered || desk.quitting()) return;
  if ([lost isKindOfClass:NSOpenPanel.class]) {
    question.shown = lost;
    return Answer(question, lost, NSModalResponseCancel);
  }
  if (!MayAskAgain(question.session, desk)) return;
  NSLog(@"[ardia-engine] a save panel was lost before anyone answered, so it asks again");
  NSSavePanel *fresh = Replacement(lost);
  question.shown = fresh;
  FollowFormat(question);
  if (NSWindow *host = Host(parent, question.session, desk)) {
    Watch(question, fresh, host, desk, ^(Finish finish) {
      [fresh beginSheetModalForWindow:host completionHandler:finish];
    });
  } else {
    fresh.level = NSModalPanelWindowLevel;
    [fresh beginWithCompletionHandler:^(NSModalResponse response) {
      Answer(question, fresh, response);
    }];
  }
}

void Watch(ACPanelQuestion *question, NSSavePanel *panel, NSWindow *parent, Desk desk, void (^begin)(Finish finish)) {
  objc_setAssociatedObject(panel, kKeptKey, @YES, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  __block bool settled = false;
  __block bool attached = false;
  NSMutableArray *watches = [NSMutableArray array];
  void (^settle)() = ^{
    settled = true;
    objc_setAssociatedObject(panel, kKeptKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    for (id watch in watches) [NSNotificationCenter.defaultCenter removeObserver:watch];
    [watches removeAllObjects];
  };
  void (^recover)() = ^{
    if (settled || desk.quitting()) return;
    settle();
    question.shown = nil;
    Dismiss(panel);
    dispatch_async(dispatch_get_main_queue(), ^{
      AskAgain(question, panel, parent, desk);
    });
  };
  void (^watch)(NSNotificationName, void (^)()) = ^(NSNotificationName name, void (^act)()) {
    [watches addObject:[NSNotificationCenter.defaultCenter addObserverForName:name
                                                                       object:parent
                                                                        queue:nil
                                                                   usingBlock:^(NSNotification *) {
                                                                     act();
                                                                   }]];
  };
  void (^noteAttached)() = ^{
    attached = attached || parent.attachedSheet == panel;
  };
  watch(NSWindowWillCloseNotification, recover);
  watch(NSWindowWillBeginSheetNotification, ^{
    dispatch_async(dispatch_get_main_queue(), noteAttached);
  });
  watch(NSWindowDidEndSheetNotification, ^{
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, kDetachedGrace), dispatch_get_main_queue(), ^{
      const bool waits = !attached && parent.attachedSheet;
      if (!waits && !panel.sheetParent && !panel.visible) recover();
    });
  });
  begin(^(NSModalResponse response) {
    if (!settled) settle();
    Answer(question, panel, response);
  });
  noteAttached();
}

}

void ReturnPicks(NSSavePanel *panel, NSArray<NSURL *> *picks) {
  objc_setAssociatedObject(panel, kPicksKey, picks, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  static NSMutableSet<NSValue *> *patched = [NSMutableSet set];
  for (SEL selector : {@selector(URLs), @selector(URL)}) {
    Method method = class_getInstanceMethod(object_getClass(panel), selector);
    if (!method || [patched containsObject:[NSValue valueWithPointer:method]]) continue;
    [patched addObject:[NSValue valueWithPointer:method]];
    auto original = (id (*)(id, SEL))method_getImplementation(method);
    const bool many = selector == @selector(URLs);
    method_setImplementation(method, imp_implementationWithBlock(^id(id self_) {
      NSArray<NSURL *> *urls = objc_getAssociatedObject(self_, kPicksKey);
      if (urls) return many ? urls : urls.firstObject;
      return original(self_, selector);
    }));
  }
}

void Begin(NSSavePanel *panel, NSWindow *parent, Finish finish, Desk desk, void (^begin)(Finish finish)) {
  if (!parent || !finish || objc_getAssociatedObject(panel, kKeptKey)) return begin(finish);
  ACPanelQuestion *question = [ACPanelQuestion new];
  question.asked = panel;
  question.shown = panel;
  question.finish = finish;
  question.session = desk.sessionOf(parent);
  Watch(question, panel, parent, desk, begin);
}

}
