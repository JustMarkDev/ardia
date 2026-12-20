#import "../src/macos/sheets/instant_sheets.mm"

#include <cstdio>
#include <cstdlib>

#define CHECK(condition)                                                      \
  do {                                                                        \
    if (!(condition)) {                                                       \
      fprintf(stderr, "%s:%d: failed: %s\n", __FILE__, __LINE__, #condition); \
      exit(1);                                                                \
    }                                                                         \
  } while (0)

using instant_sheets::State;

static int gAppKitAsks = 0;

@interface FakeSheetMoveHelper : NSObject
@property(nonatomic) BOOL appKitSkips;
@end

@implementation FakeSheetMoveHelper
- (BOOL)shouldSkipAnimation {
  ++gAppKitAsks;
  return self.appKitSkips;
}
@end

@interface FakeBaseHelper : NSObject
@end

@implementation FakeBaseHelper
- (BOOL)shouldSkipAnimation {
  return NO;
}
@end

@interface FakeInheritingHelper : FakeBaseHelper
@end

@implementation FakeInheritingHelper
@end

@interface FakeHelperWithoutSkip : NSObject
@end

@implementation FakeHelperWithoutSkip
@end

@interface FakeHelperWithObjectSkip : NSObject
@end

@implementation FakeHelperWithObjectSkip
- (id)shouldSkipAnimation {
  return nil;
}
@end

static int gSheetSteps = 0;
static IMP gStepOriginal = nullptr;

static void CountedStep(id helper, SEL selector, double progress) {
  ++gSheetSteps;
  ((void (*)(id, SEL, double))gStepOriginal)(helper, selector, progress);
}

static void EveryInstallCountAndAppKitAnswerSkips() {
  Class helper = FakeSheetMoveHelper.class;
  CHECK(instant_sheets::Install(helper) == State::Installed);
  IMP first = method_getImplementation(class_getInstanceMethod(helper, @selector(shouldSkipAnimation)));
  for (int installs = 0; installs < 3; ++installs) {
    CHECK(instant_sheets::Install(helper) == State::Installed);
    CHECK(method_getImplementation(class_getInstanceMethod(helper, @selector(shouldSkipAnimation))) == first);
    for (int appKitSkips = 0; appKitSkips < 2; ++appKitSkips) {
      FakeSheetMoveHelper *sheet = [FakeSheetMoveHelper new];
      sheet.appKitSkips = appKitSkips;
      gAppKitAsks = 0;
      CHECK([sheet shouldSkipAnimation]);
      CHECK(gAppKitAsks == 0);
    }
  }
}

static void AnInheritedSelectorIsAddedToTheSubclassOnly() {
  CHECK(instant_sheets::Install(FakeInheritingHelper.class) == State::Installed);
  CHECK([[FakeInheritingHelper new] shouldSkipAnimation]);
  CHECK(![[FakeBaseHelper new] shouldSkipAnimation]);
}

static void AnUnexpectedHelperIsLeftAlone() {
  CHECK(instant_sheets::Install(Nil) == State::MissingClass);
  CHECK(instant_sheets::Install(FakeHelperWithoutSkip.class) == State::MissingSelector);
  CHECK(!class_getInstanceMethod(FakeHelperWithoutSkip.class, @selector(shouldSkipAnimation)));
  IMP untouched = method_getImplementation(class_getInstanceMethod(FakeHelperWithObjectSkip.class, @selector(shouldSkipAnimation)));
  CHECK(instant_sheets::Install(FakeHelperWithObjectSkip.class) == State::UnexpectedSignature);
  CHECK(method_getImplementation(class_getInstanceMethod(FakeHelperWithObjectSkip.class, @selector(shouldSkipAnimation))) == untouched);
}

static NSWindow *Window(CGFloat width, CGFloat height) {
  NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, width, height)
                                                 styleMask:NSWindowStyleMaskTitled
                                                   backing:NSBackingStoreBuffered
                                                     defer:NO];
  window.releasedWhenClosed = NO;
  return window;
}

static void ARealSheetOpensAndClosesWithoutAnimating() {
  [NSApplication sharedApplication];
  [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
  CHECK(instant_sheets::Current() == State::NotInstalled);
  CHECK(instant_sheets::Install() == State::Installed);
  CHECK(instant_sheets::Current() == State::Installed);
  Method step = class_getInstanceMethod(NSClassFromString(@"NSSheetMoveHelper"), @selector(animateStep:));
  CHECK(step);
  gStepOriginal = method_setImplementation(step, (IMP)CountedStep);
  NSWindow *parent = Window(800, 600);
  for (int round = 0; round < 2; ++round) {
    NSWindow *sheet = Window(500, 400);
    __block bool ended = false;
    gSheetSteps = 0;
    [parent beginSheet:sheet completionHandler:^(NSModalResponse) {
      ended = true;
    }];
    CHECK(parent.attachedSheet == sheet);
    [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.3]];
    const int openSteps = gSheetSteps;
    gSheetSteps = 0;
    [parent endSheet:sheet];
    [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.3]];
    const int closeSteps = gSheetSteps;
    fprintf(stderr, "round %d: %d open and %d close animation steps\n", round, openSteps, closeSteps);
    CHECK(openSteps == 0);
    CHECK(closeSteps == 0);
    CHECK(ended);
    CHECK(parent.attachedSheet == nil);
    CHECK(!sheet.isVisible);
  }
}

int main() {
  @autoreleasepool {
    EveryInstallCountAndAppKitAnswerSkips();
    AnInheritedSelectorIsAddedToTheSubclassOnly();
    AnUnexpectedHelperIsLeftAlone();
    ARealSheetOpensAndClosesWithoutAnimating();
  }
  return 0;
}
