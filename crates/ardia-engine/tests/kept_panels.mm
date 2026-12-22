#import "../src/macos/sheets/kept_panels.mm"

#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <initializer_list>

#define CHECK(condition)                                                      \
  do {                                                                        \
    if (!(condition)) {                                                       \
      fprintf(stderr, "%s:%d: failed: %s\n", __FILE__, __LINE__, #condition); \
      exit(1);                                                                \
    }                                                                         \
  } while (0)

static bool gQuitting = false;
static NSMapTable<NSWindow *, NSNumber *> *gPrivate = nil;
static NSString *gFolder = nil;

static kept_panels::Session (^const Owner)(NSWindow *) = ^(NSWindow *window) {
  if ([window.title isEqual:@"unknown"]) return kept_panels::Session{};
  const uint64_t session = [gPrivate objectForKey:window].unsignedLongLongValue;
  return session ? kept_panels::Session{session, true} : kept_panels::Session{1, false};
};

static bool Until(bool (^ready)()) {
  NSDate *end = [NSDate dateWithTimeIntervalSinceNow:20];
  while (!ready() && end.timeIntervalSinceNow > 0)
    [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.02]];
  return ready();
}

static NSWindow *Window(NSString *title) {
  NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(120, 160, 700, 500)
                                                 styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable
                                                   backing:NSBackingStoreBuffered
                                                     defer:NO];
  window.releasedWhenClosed = NO;
  window.title = title;
  [window orderFront:nil];
  return window;
}

struct Asked {
  __strong NSSavePanel *panel;
  __strong NSMutableArray<NSNumber *> *answers;
};

static Asked Ask(NSSavePanel *panel, NSWindow *parent) {
  NSMutableArray<NSNumber *> *answers = [NSMutableArray array];
  panel.directoryURL = [NSURL fileURLWithPath:gFolder isDirectory:YES];
  kept_panels::Desk desk = {^{ return gQuitting; }, Owner};
  kept_panels::Begin(panel, parent, ^(NSModalResponse response) { [answers addObject:@(response)]; }, desk, ^(kept_panels::Finish finish) {
    [panel beginSheetModalForWindow:parent completionHandler:finish];
  });
  CHECK(Until(^{ return parent.attachedSheet == panel; }));
  return {panel, answers};
}

static NSSavePanel *Replaced(NSWindow *host) {
  CHECK(Until(^{ return bool([host.attachedSheet isKindOfClass:NSSavePanel.class]); }));
  return (NSSavePanel *)host.attachedSheet;
}

static void AnAnswerPassesThroughOnce() {
  NSWindow *page = Window(@"page");
  Asked asked = Ask([NSSavePanel savePanel], page);
  [page endSheet:asked.panel returnCode:NSModalResponseOK];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  [page close];
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.2]];
  CHECK([asked.answers isEqual:@[ @(NSModalResponseOK) ]]);
}

static void ASavePanelAsksAgainWhenItsWindowCloses() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup"), *second = Window(@"second");
  [home orderBack:nil];
  Asked asked = Ask([NSSavePanel savePanel], popup);
  asked.panel.nameFieldStringValue = @"typed by hand.bin";
  [popup close];
  NSSavePanel *moved = Replaced(second);
  CHECK(moved != asked.panel);
  CHECK([moved.nameFieldStringValue isEqual:@"typed by hand.bin"]);
  CHECK([moved.directoryURL.path.lastPathComponent isEqual:gFolder.lastPathComponent]);
  CHECK(asked.answers.count == 0);
  [second close];
  NSSavePanel *again = Replaced(home);
  CHECK(asked.answers.count == 0);
  [home endSheet:again returnCode:NSModalResponseOK];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  CHECK([asked.answers isEqual:@[ @(NSModalResponseOK) ]]);
  CHECK([asked.panel.URL.lastPathComponent isEqual:@"typed by hand.bin"]);
  [home close];
}

static void ASavePanelAsksAgainWhenItsWindowIsOrderedOut() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup");
  Asked asked = Ask([NSSavePanel savePanel], popup);
  asked.panel.nameFieldStringValue = @"typed by hand.bin";
  [popup orderOut:nil];
  NSSavePanel *moved = Replaced(home);
  CHECK([moved.nameFieldStringValue isEqual:@"typed by hand.bin"]);
  CHECK(asked.answers.count == 0);
  [home endSheet:moved returnCode:NSModalResponseOK];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  CHECK([asked.answers isEqual:@[ @(NSModalResponseOK) ]]);
  [home close];
  [popup close];
}

static void ALateAnswerFromTheLostPanelWins() {
  for (NSModalResponse late : {NSModalResponseOK, NSModalResponseCancel}) {
    for (int when = 0; when < 3; ++when) {
      NSWindow *home = Window(@"home"), *popup = Window(@"popup");
      NSMutableArray<NSNumber *> *answers = [NSMutableArray array];
      __block kept_panels::Finish slow = nil;
      NSSavePanel *panel = [NSSavePanel savePanel];
      panel.directoryURL = [NSURL fileURLWithPath:gFolder isDirectory:YES];
      panel.nameFieldStringValue = @"first.bin";
      kept_panels::Desk desk = {^{ return gQuitting; }, Owner};
      kept_panels::Begin(panel, popup, ^(NSModalResponse response) { [answers addObject:@(response)]; }, desk, ^(kept_panels::Finish finish) {
        slow = finish;
        [panel beginSheetModalForWindow:popup completionHandler:^(NSModalResponse) {}];
      });
      CHECK(Until(^{ return popup.attachedSheet == panel; }));
      if (when == 0) {
        [popup close];
        slow(late);
      } else {
        [popup orderOut:nil];
        NSSavePanel *fresh = Replaced(home);
        fresh.nameFieldStringValue = @"second.bin";
        if (when == 1) {
          slow(late);
        } else {
          [home endSheet:fresh returnCode:NSModalResponseOK];
          CHECK(Until(^{ return answers.count == 1; }));
          slow(late);
        }
      }
      const bool wins = late == NSModalResponseOK && when < 2;
      if (wins) {
        CHECK([panel.URL.lastPathComponent isEqual:@"first.bin"]);
      } else if (when < 2) {
        CHECK(answers.count == 0);
        [home endSheet:Replaced(home) returnCode:NSModalResponseOK];
      }
      CHECK(Until(^{ return answers.count == 1; }));
      [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.3]];
      CHECK([answers isEqual:@[ @(NSModalResponseOK) ]]);
      CHECK(!home.attachedSheet);
      [home close];
      [popup close];
    }
  }
}

static void ASavePanelBehindOtherSheetsShowsInItsTurn() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup");
  NSWindow *first = Window(@"first"), *second = Window(@"second");
  [popup beginSheet:first completionHandler:nil];
  [popup beginSheet:second completionHandler:nil];
  NSSavePanel *panel = [NSSavePanel savePanel];
  NSMutableArray<NSNumber *> *answers = [NSMutableArray array];
  kept_panels::Desk desk = {^{ return gQuitting; }, Owner};
  kept_panels::Begin(panel, popup, ^(NSModalResponse response) { [answers addObject:@(response)]; }, desk, ^(kept_panels::Finish finish) {
    [panel beginSheetModalForWindow:popup completionHandler:finish];
  });
  [popup endSheet:first];
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:1.6]];
  CHECK(popup.attachedSheet == second);
  CHECK(!home.attachedSheet);
  [popup endSheet:second];
  NSSavePanel *shown = Replaced(popup);
  CHECK(!home.attachedSheet);
  [popup endSheet:shown returnCode:NSModalResponseOK];
  CHECK(Until(^{ return answers.count == 1; }));
  CHECK([answers isEqual:@[ @(NSModalResponseOK) ]]);
  [home close];
  [popup close];
}

static void AMinimisedWindowKeepsItsSavePanel() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup");
  Asked asked = Ask([NSSavePanel savePanel], popup);
  [popup miniaturize:nil];
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:2.5]];
  CHECK(!home.attachedSheet);
  CHECK(popup.attachedSheet == asked.panel);
  [popup deminiaturize:nil];
  CHECK(Until(^{ return popup.visible && !popup.miniaturized; }));
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.8]];
  [popup endSheet:asked.panel returnCode:NSModalResponseCancel];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  [home close];
  [popup close];
}

static NSSavePanel *Alone(NSSavePanel *lost) {
  for (NSWindow *window in NSApp.windows)
    if (window != lost && window.visible && !window.sheetParent && [window isKindOfClass:NSSavePanel.class]) return (NSSavePanel *)window;
  return nil;
}

static void ASavePanelStandsAloneWithoutAWindow() {
  NSWindow *popup = Window(@"popup");
  Asked asked = Ask([NSSavePanel savePanel], popup);
  [popup close];
  CHECK(Until(^{ return Alone(asked.panel) != nil; }));
  [Alone(asked.panel) cancel:nil];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  CHECK([asked.answers isEqual:@[ @(NSModalResponseCancel) ]]);
}

static NSWindow *PrivateWindow(NSString *title, int session) {
  NSWindow *window = Window(title);
  [gPrivate setObject:@(session) forKey:window];
  return window;
}

static void NothingReopened(Asked asked, NSArray<NSWindow *> *windows) {
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:1.6]];
  for (NSWindow *window in windows) CHECK(!window.attachedSheet);
  CHECK(!Alone(asked.panel));
  CHECK(asked.answers.count == 0);
}

static void APrivatePanelReopensInItsOwnSession() {
  NSWindow *sibling = PrivateWindow(@"private two", 7), *other = PrivateWindow(@"other private", 8), *asking = PrivateWindow(@"private one", 7);
  NSWindow *normal = Window(@"normal");
  Asked asked = Ask([NSSavePanel savePanel], asking);
  [other orderFront:nil];
  [normal orderFront:nil];
  [asking close];
  NSSavePanel *moved = Replaced(sibling);
  CHECK(!normal.attachedSheet && !other.attachedSheet);
  [sibling endSheet:moved returnCode:NSModalResponseOK];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  for (NSWindow *window in @[ sibling, other, normal ]) [window close];
}

static void APrivatePanelEndsWithItsLastWindow() {
  NSWindow *normal = Window(@"normal"), *other = PrivateWindow(@"other private", 8), *asking = PrivateWindow(@"private one", 7);
  Asked asked = Ask([NSSavePanel savePanel], asking);
  [asking close];
  NothingReopened(asked, @[ normal, other ]);
  [normal close];
  [other close];
}

static void APrivatePanelStandsAloneOnlyWhileItsSessionHasAWindow() {
  NSWindow *normal = Window(@"normal"), *busy = PrivateWindow(@"private two", 7), *sheet = Window(@"sheet"), *asking = PrivateWindow(@"private one", 7);
  [busy beginSheet:sheet completionHandler:nil];
  Asked asked = Ask([NSSavePanel savePanel], asking);
  [asking close];
  CHECK(Until(^{ return Alone(asked.panel) != nil; }));
  CHECK(!normal.attachedSheet);
  [Alone(asked.panel) cancel:nil];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  [busy endSheet:sheet];
  [busy close];
  [normal close];
}

static void ANormalPanelNeverReopensOnAPrivateWindow() {
  NSWindow *normal = Window(@"normal"), *asking = Window(@"asking"), *secret = PrivateWindow(@"private one", 7);
  Asked asked = Ask([NSSavePanel savePanel], asking);
  [secret orderFront:nil];
  [asking close];
  NSSavePanel *moved = Replaced(normal);
  CHECK(!secret.attachedSheet);
  [normal endSheet:moved returnCode:NSModalResponseOK];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  [normal close];
  [secret close];
}

static void APanelOfAnUnknownSessionDoesNotReopen() {
  NSWindow *normal = Window(@"normal"), *asking = Window(@"unknown");
  Asked asked = Ask([NSSavePanel savePanel], asking);
  [asking close];
  NothingReopened(asked, @[ normal ]);
  [normal close];
}

static void AnOpenPanelIsCancelledWithItsPage() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup");
  Asked asked = Ask([NSOpenPanel openPanel], popup);
  [popup close];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  CHECK([asked.answers isEqual:@[ @(NSModalResponseCancel) ]]);
  CHECK(!home.attachedSheet);
  [home close];
}

@interface FormatChoice : NSObject
@property(nonatomic, weak) NSSavePanel *panel;
@end

@implementation FormatChoice
- (void)choose:(NSPopUpButton *)menu {
  self.panel.allowedContentTypes = @[ menu.indexOfSelectedItem ? UTTypePlainText : UTTypeHTML ];
}
@end

static void TheFormatMenuStillWorksAfterThePanelMoves() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup");
  NSSavePanel *panel = [NSSavePanel savePanel];
  NSPopUpButton *formats = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(0, 0, 200, 30) pullsDown:NO];
  [formats addItemsWithTitles:@[ @"Web page", @"Text" ]];
  FormatChoice *choice = [FormatChoice new];
  choice.panel = panel;
  formats.target = choice;
  formats.action = @selector(choose:);
  NSView *accessory = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 200, 30)];
  [accessory addSubview:formats];
  panel.accessoryView = accessory;
  panel.allowedContentTypes = @[ UTTypeHTML ];
  Asked asked = Ask(panel, popup);
  [popup close];
  NSSavePanel *moved = Replaced(home);
  CHECK(moved.accessoryView == accessory);
  CHECK([moved.allowedContentTypes isEqual:@[ UTTypeHTML ]]);
  [formats.menu performActionForItemAtIndex:1];
  CHECK([moved.allowedContentTypes isEqual:@[ UTTypePlainText ]]);
  [home endSheet:moved returnCode:NSModalResponseOK];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  CHECK(asked.panel.accessoryView == accessory);
  CHECK(formats.indexOfSelectedItem == 1);
  [home close];
}

static void NothingAsksAgainWhileQuitting() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup");
  Asked asked = Ask([NSSavePanel savePanel], popup);
  gQuitting = true;
  [popup close];
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.4]];
  CHECK(!home.attachedSheet);
  gQuitting = false;
  NSWindow *late = Window(@"late");
  Asked askedLate = Ask([NSSavePanel savePanel], late);
  [late close];
  gQuitting = true;
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.4]];
  CHECK(!home.attachedSheet);
  CHECK(askedLate.answers.count == 0);
  gQuitting = false;
  [home close];
}

int main(int argc, char **argv) {
  @autoreleasepool {
    gFolder = [NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
    CHECK([NSFileManager.defaultManager createDirectoryAtPath:gFolder withIntermediateDirectories:YES attributes:nil error:nil]);
    gPrivate = [NSMapTable strongToStrongObjectsMapTable];
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
    struct Case {
      const char *name;
      void (*run)();
    };
    const Case cases[] = {
        {"answered-once", AnAnswerPassesThroughOnce},
        {"window-closes", ASavePanelAsksAgainWhenItsWindowCloses},
        {"window-ordered-out", ASavePanelAsksAgainWhenItsWindowIsOrderedOut},
        {"late-answer", ALateAnswerFromTheLostPanelWins},
        {"behind-other-sheets", ASavePanelBehindOtherSheetsShowsInItsTurn},
        {"minimised", AMinimisedWindowKeepsItsSavePanel},
        {"alone", ASavePanelStandsAloneWithoutAWindow},
        {"private-same-session", APrivatePanelReopensInItsOwnSession},
        {"private-last-window", APrivatePanelEndsWithItsLastWindow},
        {"private-alone", APrivatePanelStandsAloneOnlyWhileItsSessionHasAWindow},
        {"normal-not-on-private", ANormalPanelNeverReopensOnAPrivateWindow},
        {"unknown-session", APanelOfAnUnknownSessionDoesNotReopen},
        {"open-panel", AnOpenPanelIsCancelledWithItsPage},
        {"format-menu", TheFormatMenuStillWorksAfterThePanelMoves},
        {"quitting", NothingAsksAgainWhileQuitting},
    };
    for (const Case &one : cases) {
      if (argc > 1 && strcmp(argv[1], one.name)) continue;
      one.run();
      for (NSWindow *window in NSApp.windows) [window orderOut:nil];
      fprintf(stderr, "ok %s\n", one.name);
    }
    [NSFileManager.defaultManager removeItemAtPath:gFolder error:nil];
    fprintf(stderr, "every save panel got its answer\n");
  }
  return 0;
}
