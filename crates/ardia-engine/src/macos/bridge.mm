#import <AppKit/AppKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/message.h>
#import <objc/runtime.h>

#import "ArdiaCore.h"
#import "answers.h"
#import "code_range.h"
#import "bridge.h"
#import "pip/ACPiPHost.h"
#import "capture/ACCapture.h"
#import "sheets/instant_sheets.h"
#import "tab_adopt.h"

@interface ACPageCover : NSView
@property(nonatomic, readonly) uint64_t serial;
+ (void)coverTab:(ArdiaCoreTab *)tab keepingShape:(BOOL)keepsShape then:(void (^)(uint64_t cover))then;
- (void)uncover:(BOOL)fade;
@end

@implementation ACPageCover {
  CGImageRef _picture;
  BOOL _keepsShape;
}

+ (void)coverTab:(ArdiaCoreTab *)tab keepingShape:(BOOL)keepsShape then:(void (^)(uint64_t cover))then {
  static uint64_t lastSerial = 0;
  NSView *page = tab.view;
  if (!page.window || page.isHiddenOrHasHiddenAncestor) return then(0);
  __weak ArdiaCoreTab *weakTab = tab;
  __weak NSWindow *weakWindow = page.window;
  __weak NSView *weakHost = page.superview;
  [tab copyPicture:0.25
        completion:^(CGImageRef picture) {
          ArdiaCoreTab *t = weakTab;
          NSView *now = t.view;
          if (!picture || !now.window || now.window != weakWindow || now.superview != weakHost) return then(0);
          ACPageCover *cover = [[ACPageCover alloc] initWithFrame:now.bounds picture:picture];
          cover->_serial = ++lastSerial;
          cover->_keepsShape = keepsShape;
          [now addSubview:cover];
          [cover displayIfNeeded];
          [cover updateLayer];
          then(cover.serial);
        }];
}

- (instancetype)initWithFrame:(NSRect)frame picture:(CGImageRef)picture {
  if ((self = [super initWithFrame:frame])) {
    _picture = CGImageRetain(picture);
    self.wantsLayer = YES;
    self.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    self.layer.contents = (__bridge id)_picture;
    self.layer.contentsGravity = kCAGravityResize;
    __weak ACPageCover *weakSelf = self;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(4 * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
      [weakSelf uncover:NO];
    });
  }
  return self;
}

- (void)dealloc {
  CGImageRelease(_picture);
}

- (BOOL)wantsUpdateLayer {
  return YES;
}

- (void)updateLayer {
  self.layer.contents = (__bridge id)_picture;
  self.layer.contentsGravity = _keepsShape ? kCAGravityResizeAspect : kCAGravityResize;
  self.layer.backgroundColor = _keepsShape ? NSColor.blackColor.CGColor : nil;
}

- (NSView *)hitTest:(NSPoint)point {
  return nil;
}

- (BOOL)isAccessibilityElement {
  return NO;
}

- (void)uncover:(BOOL)fade {
  if (!self.superview) return;
  if (!fade) return [self removeFromSuperview];
  [NSAnimationContext
      runAnimationGroup:^(NSAnimationContext *context) {
        context.duration = 0.1;
        self.animator.alphaValue = 0;
      }
      completionHandler:^{
        [self removeFromSuperview];
      }];
}

@end


#include <libproc.h>
#include <sys/param.h>
#include <atomic>
#include <climits>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <initializer_list>
#include <map>
#include <set>
#include <pthread.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>
#include <utility>

static const NSUInteger kLargestSharedImage = 32 * 1024 * 1024;
static const NSTimeInterval kStagedShareLifetime = 3600;

static void RemoveSharedFile(NSString *path) {
  if (!path.length) return;
  struct stat info;
  if (lstat(path.fileSystemRepresentation, &info) != 0 || !S_ISREG(info.st_mode)) return;
  unlink(path.fileSystemRepresentation);
  rmdir(path.stringByDeletingLastPathComponent.fileSystemRepresentation);
}

static NSString *StageSharedImage(NSData *image) {
  if (!image.length || image.length > kLargestSharedImage) return nil;
  NSString *dir = [NSTemporaryDirectory() stringByAppendingPathComponent:[NSString stringWithFormat:@"Ardia Share Staging %d", getpid()]];
  if (mkdir(dir.fileSystemRepresentation, 0700) != 0 && errno != EEXIST) return nil;
  struct stat info;
  if (lstat(dir.fileSystemRepresentation, &info) != 0 || !S_ISDIR(info.st_mode) || info.st_uid != getuid() || (info.st_mode & 077))
    return nil;
  NSDate *stale = [NSDate dateWithTimeIntervalSinceNow:-kStagedShareLifetime];
  for (NSString *name in [NSFileManager.defaultManager contentsOfDirectoryAtPath:dir error:nil]) {
    NSString *old = [dir stringByAppendingPathComponent:name];
    struct stat staged;
    if (lstat(old.fileSystemRepresentation, &staged) == 0 && S_ISREG(staged.st_mode) &&
        staged.st_mtimespec.tv_sec < (time_t)stale.timeIntervalSince1970)
      unlink(old.fileSystemRepresentation);
  }
  NSString *file = [dir stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
  const int fd = open(file.fileSystemRepresentation, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0600);
  if (fd < 0) return nil;
  const uint8_t *bytes = (const uint8_t *)image.bytes;
  size_t left = image.length;
  bool written = true;
  while (left > 0) {
    const ssize_t wrote = write(fd, bytes, left);
    if (wrote < 0) {
      if (errno == EINTR) continue;
      written = false;
      break;
    }
    bytes += wrote;
    left -= (size_t)wrote;
  }
  if (close(fd) != 0) written = false;
  if (!written) {
    unlink(file.fileSystemRepresentation);
    return nil;
  }
  return file;
}

@interface ABShareDelegate : NSObject <NSSharingServicePickerDelegate, NSSharingServiceDelegate>
@property(nonatomic, copy) NSString *file;
@end

@implementation ABShareDelegate

- (void)removeFile {
  NSString *file = self.file;
  self.file = nil;
  RemoveSharedFile(file);
}

- (id<NSSharingServiceDelegate>)sharingServicePicker:(NSSharingServicePicker *)picker delegateForSharingService:(NSSharingService *)service {
  return self;
}

- (void)sharingServicePicker:(NSSharingServicePicker *)picker didChooseSharingService:(NSSharingService *)service {
  if (!service) [self removeFile];
}

- (void)sharingService:(NSSharingService *)service didShareItems:(NSArray *)items {
  [self removeFile];
}

- (void)sharingService:(NSSharingService *)service didFailToShareItems:(NSArray *)items error:(NSError *)error {
  [self removeFile];
}

@end

@interface ABHostAppDelegate : NSObject <NSApplicationDelegate>
@end

@implementation ABHostAppDelegate

- (BOOL)validateUserInterfaceItem:(id<NSValidatedUserInterfaceItem>)item {
  return NO;
}

- (BOOL)applicationSupportsSecureRestorableState:(NSApplication *)app {
  return YES;
}

@end

namespace {
const void *const kPageFullscreenKey = &kPageFullscreenKey;
void ReplyForDelegateAttempt(uint64_t attempt, BOOL quit);
}

@interface ABExpiredDelegateAttempt : NSObject
@property(nonatomic, assign) uint64_t attempt;
@property(nonatomic, weak) id delegate;
@end

@implementation ABExpiredDelegateAttempt
@end

@interface ABTerminateAppProxy : NSProxy
@property(nonatomic, assign) uint64_t attempt;
@property(nonatomic, strong) NSApplication *target;
@end

@implementation ABTerminateAppProxy

- (void)replyToApplicationShouldTerminate:(BOOL)shouldTerminate {
  ReplyForDelegateAttempt(self.attempt, shouldTerminate);
}

- (BOOL)respondsToSelector:(SEL)aSelector {
  if (aSelector == @selector(replyToApplicationShouldTerminate:)) return YES;
  return [self.target respondsToSelector:aSelector];
}

- (BOOL)isKindOfClass:(Class)aClass {
  return [self.target isKindOfClass:aClass];
}

- (NSMethodSignature *)methodSignatureForSelector:(SEL)sel {
  return [self.target methodSignatureForSelector:sel];
}

- (void)forwardInvocation:(NSInvocation *)invocation {
  [invocation invokeWithTarget:self.target];
}

@end

namespace {

ArdiaBridgeHost gHost = {};
std::atomic<bool> gHostInstalled{false};
bool gRunning = false;
bool gStarted = false;
int32_t (*gProfileAcquired)(const char *user_data_dir) = nullptr;
void (*gWillShutDown)(bool session_ending) = nullptr;
void (*gShutdownWillBegin)(bool session_ending) = nullptr;
NSString *gPageScript = nil;
bool gPageScriptPending = false;
bool gScrollObserverWanted = false;
std::atomic<bool> gGuardInstalled{false};

NSString *const kBadArgument = @"ArdiaBadArgument";
NSString *const kUnknownProfile = @"ArdiaUnknownProfile";
NSString *const kUnsupported = @"ArdiaUnsupported";

[[noreturn]] void Bad(NSString *what) {
  @throw [NSException exceptionWithName:kBadArgument reason:what userInfo:nil];
}

NSString *ContainerOf(NSDictionary *args) {
  NSString *container = args[@"container"];
  return [container isKindOfClass:NSString.class] && container.length ? container : nil;
}

void NeedContainers(id target, SEL selector) {
  if (![target respondsToSelector:selector]) {
    @throw [NSException exceptionWithName:kUnsupported reason:@"this engine build has no tab containers" userInfo:nil];
  }
}

NSString *Text(const char *text) {
  return text ? [NSString stringWithUTF8String:text] : nil;
}

char *Copy(NSString *text) {
  const char *utf8 = text.UTF8String;
  return utf8 ? strdup(utf8) : nullptr;
}

id Plain(id value, int depth) {
  if (!value || value == NSNull.null || depth > 32) return NSNull.null;
  if ([value isKindOfClass:NSString.class]) return value;
  if ([value isKindOfClass:NSNumber.class]) return std::isfinite([value doubleValue]) ? value : NSNull.null;
  if ([value isKindOfClass:NSArray.class]) {
    NSMutableArray *out = [NSMutableArray arrayWithCapacity:[value count]];
    for (id item in (NSArray *)value) [out addObject:Plain(item, depth + 1)];
    return out;
  }
  if ([value isKindOfClass:NSDictionary.class]) {
    NSMutableDictionary *out = [NSMutableDictionary dictionaryWithCapacity:[value count]];
    [(NSDictionary *)value enumerateKeysAndObjectsUsingBlock:^(id key, id object, BOOL *) {
      if ([key isKindOfClass:NSString.class]) out[key] = Plain(object, depth + 1);
    }];
    return out;
  }
  if ([value isKindOfClass:NSURL.class]) return [(NSURL *)value absoluteString] ?: NSNull.null;
  if ([value isKindOfClass:NSDate.class]) return @([(NSDate *)value timeIntervalSince1970] * 1000);
  if ([value isKindOfClass:NSData.class]) return [(NSData *)value base64EncodedStringWithOptions:0];
  return NSNull.null;
}

NSString *JSONText(id object) {
  id plain = Plain(object, 0);
  if (![plain isKindOfClass:NSDictionary.class] && ![plain isKindOfClass:NSArray.class]) return nil;
  NSData *data = [NSJSONSerialization dataWithJSONObject:plain options:0 error:nil];
  return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
}

NSDictionary *Parse(const char *json) {
  if (!json) return @{};
  NSData *data = [NSData dataWithBytesNoCopy:(void *)json length:strlen(json) freeWhenDone:NO];
  id parsed = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
  if (![parsed isKindOfClass:NSDictionary.class]) Bad(@"arguments must be a JSON object");
  return parsed;
}

NSString *Str(NSDictionary *args, NSString *key) {
  id value = args[key];
  if ([value isKindOfClass:NSString.class]) return value;
  Bad([NSString stringWithFormat:@"%@ must be text", key]);
}

NSString *OptStr(NSDictionary *args, NSString *key) {
  id value = args[key];
  return [value isKindOfClass:NSString.class] ? value : nil;
}

double Num(NSDictionary *args, NSString *key) {
  id value = args[key];
  if ([value isKindOfClass:NSNumber.class] && std::isfinite([value doubleValue])) return [value doubleValue];
  Bad([NSString stringWithFormat:@"%@ must be a number", key]);
}

double OptNum(NSDictionary *args, NSString *key, double fallback) {
  id value = args[key];
  return [value isKindOfClass:NSNumber.class] && std::isfinite([value doubleValue]) ? [value doubleValue] : fallback;
}

bool IntegerValue(id value, int64_t low, int64_t high, int64_t *out) {
  if (![value isKindOfClass:NSNumber.class] || CFGetTypeID((__bridge CFTypeRef)value) == CFBooleanGetTypeID()) return false;
  NSNumber *number = value;
  int64_t whole = 0;
  if (CFNumberIsFloatType((__bridge CFNumberRef)number)) {
    const double real = number.doubleValue;
    if (!std::isfinite(real) || real != std::floor(real) || real < -0x1p63 || real >= 0x1p63) return false;
    whole = (int64_t)real;
  } else if (strcmp(number.objCType, @encode(unsigned long long)) == 0 || strcmp(number.objCType, @encode(unsigned long)) == 0) {
    const unsigned long long big = number.unsignedLongLongValue;
    if (big > (unsigned long long)INT64_MAX) return false;
    whole = (int64_t)big;
  } else {
    whole = number.longLongValue;
  }
  if (whole < low || whole > high) return false;
  *out = whole;
  return true;
}

int64_t Integer(NSDictionary *args, NSString *key, int64_t low, int64_t high) {
  int64_t whole = 0;
  if (!IntegerValue(args[key], low, high, &whole)) Bad([NSString stringWithFormat:@"%@ must be a whole number in range", key]);
  return whole;
}

int Int(NSDictionary *args, NSString *key) {
  return (int)Integer(args, key, INT_MIN, INT_MAX);
}

bool Flag(NSDictionary *args, NSString *key) {
  id value = args[key];
  return [value isKindOfClass:NSNumber.class] && [value boolValue];
}

bool Absent(NSDictionary *args, NSString *key) {
  id value = args[key];
  return value == nil || value == NSNull.null;
}

uint64_t Ident(NSDictionary *args, NSString *key) {
  int64_t whole = 0;
  return IntegerValue(args[key], 1, INT64_MAX, &whole) ? (uint64_t)whole : 0;
}

NSArray *List(NSDictionary *args, NSString *key) {
  id value = args[key];
  return [value isKindOfClass:NSArray.class] ? value : @[];
}

NSArray<NSString *> *Strings(NSDictionary *args, NSString *key) {
  NSMutableArray<NSString *> *out = [NSMutableArray array];
  for (id item in List(args, key))
    if ([item isKindOfClass:NSString.class]) [out addObject:item];
  return out;
}

void SetOut(char **out, id value) {
  if (out) *out = Copy(JSONText(@{@"value" : value ?: NSNull.null}));
}

bool Hosted() {
  return gHostInstalled.load(std::memory_order_acquire);
}

void Emit(NSDictionary *event) {
  if (!Hosted() || !gHost.event) return;
  @try {
    NSString *json = JSONText(event);
    if (json) gHost.event(gHost.context, json.UTF8String);
  } @catch (NSException *exception) {
    NSLog(@"[ardia-engine] dropped an event: %@", exception.reason);
  }
}

bool Decide(NSDictionary *question, bool fallback) {
  if (!Hosted() || !gHost.decide) return fallback;
  NSString *json = JSONText(question);
  if (!json) return fallback;
  const int32_t answer = gHost.decide(gHost.context, json.UTF8String);
  return answer < 0 ? fallback : answer != 0;
}

uint64_t gTerminateAsked = 0;
uint64_t gTerminateAsks = 0;
double gTerminateCheckSeconds = 30;

using TerminateReply = NSApplicationTerminateReply (*)(id, SEL, NSApplication *);

std::set<IMP> &TerminateWrappers() {
  static std::set<IMP> wrappers;
  return wrappers;
}

id gTerminateDelegate = nil;
IMP gTerminateDelegateAnswer = nullptr;
bool gAnsweringTerminate = false;
uint64_t gDelegateTerminateAsked = 0;
id gDelegateTerminateWaiting = nil;
IMP gReplyToTerminate = nullptr;
bool gBridgeReplyingTerminate = false;

NSMutableArray<ABExpiredDelegateAttempt *> *ExpiredAsyncDelegates() {
  static NSMutableArray<ABExpiredDelegateAttempt *> *expired = [NSMutableArray array];
  return expired;
}

void PruneExpiredAsyncDelegates() {
  NSMutableArray<ABExpiredDelegateAttempt *> *expired = ExpiredAsyncDelegates();
  for (NSInteger i = (NSInteger)expired.count - 1; i >= 0; --i) {
    if (!expired[(NSUInteger)i].delegate) [expired removeObjectAtIndex:(NSUInteger)i];
  }
}

void RetireExpiredAsyncAttempt(uint64_t attempt) {
  if (attempt == 0) return;
  NSMutableArray<ABExpiredDelegateAttempt *> *expired = ExpiredAsyncDelegates();
  for (NSInteger i = (NSInteger)expired.count - 1; i >= 0; --i) {
    if (expired[(NSUInteger)i].attempt == attempt) [expired removeObjectAtIndex:(NSUInteger)i];
  }
}

bool HasLiveExpiredAsyncDelegate() {
  PruneExpiredAsyncDelegates();
  return ExpiredAsyncDelegates().count > 0;
}

NSString *NativeQuit(uint64_t asked) {
  return [NSString stringWithFormat:@"%llu", (unsigned long long)asked];
}

bool ParseTerminateAttempt(NSDictionary *args, uint64_t *out) {
  id value = args[@"attempt"];
  if (!value || value == NSNull.null) {
    *out = 0;
    return true;
  }
  if (![value isKindOfClass:NSString.class]) return false;
  NSString *text = (NSString *)value;
  const NSUInteger len = text.length;
  if (len == 0 || (len > 1 && [text characterAtIndex:0] == '0')) return false;
  uint64_t parsed = 0;
  for (NSUInteger i = 0; i < len; ++i) {
    const unichar c = [text characterAtIndex:i];
    if (c < '0' || c > '9') return false;
    const uint64_t digit = (uint64_t)(c - '0');
    if (parsed > (UINT64_MAX - digit) / 10) return false;
    parsed = parsed * 10 + digit;
  }
  if (parsed == 0) return false;
  *out = parsed;
  return true;
}

void CallOriginalReplyToTerminate(id app, SEL cmd, BOOL quit) {
  if (gReplyToTerminate) {
    reinterpret_cast<void (*)(id, SEL, BOOL)>(gReplyToTerminate)(app, cmd, quit);
  } else {
    [app replyToApplicationShouldTerminate:quit];
  }
}

void ReplyToTerminate(bool quit) {
  gBridgeReplyingTerminate = true;
  @try {
    [NSApp replyToApplicationShouldTerminate:quit ? YES : NO];
  } @finally {
    gBridgeReplyingTerminate = false;
  }
}

void ReplyForDelegateAttempt(uint64_t attempt, BOOL quit) {
  if (attempt == 0 || attempt != gDelegateTerminateAsked) {
    RetireExpiredAsyncAttempt(attempt);
    NSLog(@"[ardia-engine] a late delegate reply for an ended system quit was ignored");
    return;
  }
  gDelegateTerminateAsked = 0;
  gDelegateTerminateWaiting = nil;
  ReplyToTerminate(quit ? true : false);
}

void ReplyToTerminateGuarded(id app, SEL cmd, BOOL quit) {
  if (gBridgeReplyingTerminate) {
    CallOriginalReplyToTerminate(app, cmd, quit);
    return;
  }
  if (gDelegateTerminateAsked != 0) {
    if (HasLiveExpiredAsyncDelegate()) {
      [ExpiredAsyncDelegates() removeObjectAtIndex:0];
      NSLog(@"[ardia-engine] an untagged delegate reply while a timed-out delegate is still live was ignored");
      return;
    }
    gDelegateTerminateAsked = 0;
    gDelegateTerminateWaiting = nil;
    CallOriginalReplyToTerminate(app, cmd, quit);
    return;
  }
  if (HasLiveExpiredAsyncDelegate()) {
    [ExpiredAsyncDelegates() removeObjectAtIndex:0];
    NSLog(@"[ardia-engine] a late delegate reply for an ended system quit was ignored");
    return;
  }
  if (gTerminateAsked != 0) {
    NSLog(@"[ardia-engine] a late delegate reply for an ended system quit was ignored");
    return;
  }
  CallOriginalReplyToTerminate(app, cmd, quit);
}

void InstallReplyToTerminateHook() {
  if (!NSApp) return;
  Class app = [NSApp class];
  const SEL cmd = @selector(replyToApplicationShouldTerminate:);
  Method method = class_getInstanceMethod(app, cmd);
  if (!method) return;
  const IMP current = method_getImplementation(method);
  const IMP guarded = reinterpret_cast<IMP>(ReplyToTerminateGuarded);
  if (current == guarded) return;
  gReplyToTerminate = current;
  class_replaceMethod(app, cmd, guarded, method_getTypeEncoding(method));
}

void CheckDelegateTerminate(uint64_t asked) {
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(gTerminateCheckSeconds * NSEC_PER_SEC)),
                 dispatch_get_main_queue(), ^{
                   if (gDelegateTerminateAsked != asked) return;
                   NSLog(@"[ardia-engine] the app delegate didn't finish answering the system quit in time, so it is cancelled");
                   id expired = gDelegateTerminateWaiting;
                   gDelegateTerminateAsked = 0;
                   gDelegateTerminateWaiting = nil;
                   if (expired) {
                     ABExpiredDelegateAttempt *entry = [ABExpiredDelegateAttempt new];
                     entry.attempt = asked;
                     entry.delegate = expired;
                     [ExpiredAsyncDelegates() addObject:entry];
                   }
                   ReplyToTerminate(false);
                 });
}

NSApplicationTerminateReply DelegateAnswer(IMP own, id delegate, uint64_t answering) {
  ABTerminateAppProxy *proxy = [ABTerminateAppProxy alloc];
  proxy.attempt = answering;
  proxy.target = NSApp;
  gAnsweringTerminate = true;
  @try {
    const NSApplicationTerminateReply reply = reinterpret_cast<TerminateReply>(own)(
        delegate, @selector(applicationShouldTerminate:), reinterpret_cast<NSApplication *>(proxy));
    gAnsweringTerminate = false;
    return reply;
  } @catch (NSException *exception) {
    gAnsweringTerminate = false;
    gDelegateTerminateAsked = 0;
    gDelegateTerminateWaiting = nil;
    NSLog(@"[ardia-engine] the app delegate failed answering the system quit, so it is cancelled: %@",
          exception.reason);
    ReplyToTerminate(false);
    @throw;
  }
}

bool AnswerTerminate(bool quit, uint64_t asked) {
  if (gTerminateAsked == 0 || (asked != 0 && asked != gTerminateAsked)) {
    NSLog(@"[ardia-engine] an answer for a system quit that already ended was ignored");
    return false;
  }
  const uint64_t answering = gTerminateAsked;
  gTerminateAsked = 0;
  id delegate = gTerminateDelegate;
  IMP own = gTerminateDelegateAnswer;
  gTerminateDelegate = nil;
  gTerminateDelegateAnswer = nullptr;
  if (quit && delegate && own) {
    InstallReplyToTerminateHook();
    gDelegateTerminateAsked = answering;
    gDelegateTerminateWaiting = delegate;
    const NSApplicationTerminateReply reply = DelegateAnswer(own, delegate, answering);
    if (reply == NSTerminateLater) {
      if (gDelegateTerminateAsked == answering) CheckDelegateTerminate(answering);
      return true;
    }
    gDelegateTerminateAsked = 0;
    gDelegateTerminateWaiting = nil;
    ReplyToTerminate(reply == NSTerminateNow);
    return true;
  }
  ReplyToTerminate(quit);
  return true;
}

void CheckTerminateHeld(uint64_t asked) {
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(gTerminateCheckSeconds * NSEC_PER_SEC)),
                 dispatch_get_main_queue(), ^{
                   if (gTerminateAsked != asked) return;
                   if (Decide(@{@"question" : @"holdsTerminate"}, false)) return CheckTerminateHeld(asked);
                   NSLog(@"[ardia-engine] nothing is answering the system quit, so it is cancelled");
                   if (AnswerTerminate(false, asked))
                     Emit(@{@"event" : @"menuCommand", @"command" : @"terminateUnanswered", @"arg" : NativeQuit(asked)});
                 });
}

NSApplicationTerminateReply BeginTerminateAsk(id delegate, IMP own) {
  gDelegateTerminateAsked = 0;
  gDelegateTerminateWaiting = nil;
  gTerminateDelegate = delegate;
  gTerminateDelegateAnswer = own;
  const uint64_t asked = ++gTerminateAsks;
  gTerminateAsked = asked;
  Emit(@{@"event" : @"menuCommand", @"command" : @"terminateRequested", @"arg" : NativeQuit(asked)});
  CheckTerminateHeld(asked);
  return NSTerminateLater;
}

NSApplicationTerminateReply AskHostBeforeTerminating(id, SEL, NSApplication *) {
  if (gAnsweringTerminate || !Hosted() || !gHost.event) return NSTerminateNow;
  return BeginTerminateAsk(nil, nullptr);
}

IMP AskHostBefore(IMP own) {
  const IMP wrapper = imp_implementationWithBlock(^NSApplicationTerminateReply(id delegate, NSApplication *app) {
    const SEL cmd = @selector(applicationShouldTerminate:);
    if (gAnsweringTerminate || !Hosted() || !gHost.event)
      return reinterpret_cast<TerminateReply>(own)(delegate, cmd, app);
    return BeginTerminateAsk(delegate, own);
  });
  TerminateWrappers().insert(wrapper);
  return wrapper;
}

IMP gSetAppDelegate = nullptr;
bool gAskHostBeforeTerminating = false;

bool AsksHostBeforeTerminating(id delegate) {
  if (!delegate) return false;
  const IMP asks = reinterpret_cast<IMP>(AskHostBeforeTerminating);
  const SEL cmd = @selector(applicationShouldTerminate:);
  Class cls = object_getClass(delegate);
  Method method = class_getInstanceMethod(cls, cmd);
  if (!method) return class_addMethod(cls, cmd, asks, "Q@:@");
  const IMP current = method_getImplementation(method);
  if (current == asks || TerminateWrappers().count(current)) return true;
  const IMP wrapper = AskHostBefore(current);
  if (!class_addMethod(cls, cmd, wrapper, method_getTypeEncoding(method)))
    method_setImplementation(class_getInstanceMethod(cls, cmd), wrapper);
  return true;
}

id HostAppDelegate() {
  static ABHostAppDelegate *delegate = [ABHostAppDelegate new];
  return delegate;
}

void SetAppDelegateAskingHost(id app, SEL cmd, id delegate) {
  if (!delegate && gAskHostBeforeTerminating) delegate = HostAppDelegate();
  const bool asks = AsksHostBeforeTerminating(delegate);
  reinterpret_cast<void (*)(id, SEL, id)>(gSetAppDelegate)(app, cmd, delegate);
  if (gAskHostBeforeTerminating && !asks)
    NSLog(@"[ardia-engine] the new app delegate couldn't be made to ask Ardia before a system quit");
}

bool AskBeforeTerminating() {
  InstallReplyToTerminateHook();
  if (!gSetAppDelegate) {
    Class app = [NSApp class];
    gSetAppDelegate = class_getMethodImplementation(app, @selector(setDelegate:));
    if (!gSetAppDelegate) return false;
    class_replaceMethod(app, @selector(setDelegate:), reinterpret_cast<IMP>(SetAppDelegateAskingHost), "v@:@");
  }
  gAskHostBeforeTerminating = true;
  if (!NSApp.delegate) NSApp.delegate = HostAppDelegate();
  return AsksHostBeforeTerminating(NSApp.delegate);
}


id Answer(NSDictionary *question) {
  if (!Hosted() || !gHost.answer) return nil;
  NSString *json = JSONText(question);
  if (!json) return nil;
  char *reply = gHost.answer(gHost.context, json.UTF8String);
  if (!reply) return nil;
  id parsed = ardia_answers::ParseAnswer(reply);
  if (gHost.release_answer) gHost.release_answer(gHost.context, reply);
  return parsed;
}

void Complete(uint64_t request, int32_t status, NSDictionary *payload, NSData *bytes) {
  if (!Hosted() || !gHost.complete || !request) return;
  NSString *json = payload ? JSONText(payload) : nil;
  gHost.complete(gHost.context, request, status, json.UTF8String, (const uint8_t *)bytes.bytes, bytes.length);
}

Class EngineClass() {
  return NSClassFromString(@"ArdiaCoreEngine");
}

Class WindowClass() {
  return NSClassFromString(@"ArdiaCoreWindow");
}

Class PageViewClass() {
  return NSClassFromString(@"ArdiaCorePageView");
}

NSView *RenderViewIn(Class pageView, NSView *view) {
  if (!pageView || !view) return nil;
  if ([pageView isPageView:view]) return view;
  NSMutableArray<NSView *> *queue = [NSMutableArray arrayWithArray:view.subviews];
  for (NSUInteger seen = 0; queue.count && seen < 256; seen++) {
    NSView *next = queue.firstObject;
    [queue removeObjectAtIndex:0];
    if ([pageView isPageView:next]) return next;
    [queue addObjectsFromArray:next.subviews];
  }
  return nil;
}

NSView *TabViewAround(NSView *renderView) {
  Class contents = NSClassFromString(@"WebContentsViewCocoa");
  for (NSView *view = renderView.superview; view && contents; view = view.superview)
    if ([view isKindOfClass:contents]) return view;
  return renderView;
}

ArdiaCoreEngine *SharedEngine() {
  Class engine = EngineClass();
  return engine ? [engine sharedEngine] : nil;
}

}

namespace guard {
bool Owns(Class cls, SEL selector);

Method DisabledOcclusionChecker(int32_t argc, const char *const *argv) {
  if (!gGuardInstalled.load()) return nullptr;
  for (int32_t i = 1; i < argc && argv[i] && strcmp(argv[i], "--") != 0; ++i) {
    if (strcmp(argv[i], "--disable-backgrounding-occluded-windows") != 0) continue;
    Class checker = NSClassFromString(@"WindowOcclusionCheckerMac");
    SEL selector = @selector(sharedInstance);
    if (checker && Owns(object_getClass(checker), selector)) return class_getClassMethod(checker, selector);
    break;
  }
  return nullptr;
}

id NoOcclusionChecker(id, SEL) {
  return nil;
}
}

namespace hosted {

const void *const kHostedClassKey = &kHostedClassKey;
ArdiaHostedWindowHooks gHooks = {};
std::atomic<bool> gActive{false};

struct Patch {
  IMP ours = nullptr;
  IMP original = nullptr;
  bool added = false;
  bool live = false;
  std::atomic<uint64_t> generation{0};
};

using PatchKey = std::pair<uintptr_t, uintptr_t>;

std::map<PatchKey, Patch> &Patches() {
  static std::map<PatchKey, Patch> patches;
  return patches;
}

PatchKey KeyOf(Class cls, SEL selector) {
  return {reinterpret_cast<uintptr_t>((__bridge void *)cls), reinterpret_cast<uintptr_t>(selector)};
}

NSHashTable<NSWindow *> *Attached() {
  static NSHashTable *attached = [NSHashTable weakObjectsHashTable];
  return attached;
}

bool Active() {
  return gActive.load(std::memory_order_acquire);
}

bool Routes(id window, Class cls) {
  return window && Active() && pthread_main_np() != 0 &&
         (__bridge void *)objc_getAssociatedObject(window, kHostedClassKey) == (__bridge void *)cls;
}

IMP Next(Class cls, SEL selector, IMP original) {
  return original ?: class_getMethodImplementation(class_getSuperclass(cls), selector);
}

struct VoidCall {
  IMP imp;
  __unsafe_unretained id target;
  SEL selector;
  __unsafe_unretained id argument;
  bool called;
  __strong id thrown;
};

struct BoolCall {
  IMP imp;
  __unsafe_unretained id target;
  SEL selector;
  __unsafe_unretained id argument;
  bool called;
  bool result;
  __strong id thrown;
};

void CallVoid(void *thunk) {
  VoidCall *call = static_cast<VoidCall *>(thunk);
  if (!call || call->called) return;
  call->called = true;
  @try {
    reinterpret_cast<void (*)(id, SEL, id)>(call->imp)(call->target, call->selector, call->argument);
  } @catch (id thrown) {
    call->thrown = thrown;
  }
}

bool CallBool(void *thunk) {
  BoolCall *call = static_cast<BoolCall *>(thunk);
  if (!call) return false;
  if (call->called) return call->result;
  call->called = true;
  @try {
    call->result = reinterpret_cast<BOOL (*)(id, SEL, id)>(call->imp)(call->target, call->selector, call->argument);
  } @catch (id thrown) {
    call->thrown = thrown;
  }
  return call->result;
}

using VoidHook = void (*)(void *, void *, void *, ArdiaHostedVoidSuper, void *);
using BoolHook = bool (*)(void *, void *, void *, ArdiaHostedBoolSuper, void *);

using Generation = const std::atomic<uint64_t> *;

bool Current(Generation current, uint64_t generation) {
  return current->load(std::memory_order_acquire) == generation;
}

IMP VoidBlock(Class cls, SEL selector, IMP original, Generation current, uint64_t generation,
              VoidHook ArdiaHostedWindowHooks::*slot) {
  return imp_implementationWithBlock(^(NSWindow *window, NSEvent *event) {
    IMP next = Next(cls, selector, original);
    const bool routes = event && Current(current, generation) && Routes(window, cls);
    const ArdiaHostedWindowHooks hooks = routes ? gHooks : ArdiaHostedWindowHooks{};
    VoidHook hook = hooks.*slot;
    if (!hook) {
      reinterpret_cast<void (*)(id, SEL, id)>(next)(window, selector, event);
      return;
    }
    VoidCall call{next, window, selector, event, false, nil};
    hook(hooks.context, (__bridge void *)window, (__bridge void *)event, CallVoid, &call);
    if (call.thrown) @throw call.thrown;
  });
}

IMP BoolBlock(Class cls, SEL selector, IMP original, Generation current, uint64_t generation,
              BoolHook ArdiaHostedWindowHooks::*slot, bool needsArgument) {
  return imp_implementationWithBlock(^BOOL(NSWindow *window, id argument) {
    IMP next = Next(cls, selector, original);
    const bool routes = (argument || !needsArgument) && Current(current, generation) && Routes(window, cls);
    const ArdiaHostedWindowHooks hooks = routes ? gHooks : ArdiaHostedWindowHooks{};
    BoolHook hook = hooks.*slot;
    if (!hook) {
      return reinterpret_cast<BOOL (*)(id, SEL, id)>(next)(window, selector, argument);
    }
    BoolCall call{next, window, selector, argument, false, false, nil};
    const bool answer = hook(hooks.context, (__bridge void *)window, (__bridge void *)argument, CallBool, &call);
    if (call.thrown) @throw call.thrown;
    return answer ? YES : NO;
  });
}

IMP MakeHook(Class cls, SEL selector, IMP original, Generation current, uint64_t generation) {
  if (selector == @selector(sendEvent:))
    return VoidBlock(cls, selector, original, current, generation, &ArdiaHostedWindowHooks::send_event);
  if (selector == @selector(keyDown:))
    return VoidBlock(cls, selector, original, current, generation, &ArdiaHostedWindowHooks::key_down);
  if (selector == @selector(makeFirstResponder:))
    return BoolBlock(cls, selector, original, current, generation, &ArdiaHostedWindowHooks::make_first_responder,
                     false);
  return BoolBlock(cls, selector, original, current, generation, &ArdiaHostedWindowHooks::perform_key_equivalent,
                   true);
}

const SEL *Selectors(size_t *count) {
  static const SEL selectors[] = {@selector(sendEvent:), @selector(keyDown:), @selector(makeFirstResponder:),
                                  @selector(performKeyEquivalent:)};
  *count = sizeof(selectors) / sizeof(selectors[0]);
  return selectors;
}

bool Install(Class cls, SEL selector) {
  Method inherited = class_getInstanceMethod(cls, selector);
  if (!inherited) return false;
  Patch &patch = Patches()[KeyOf(cls, selector)];
  const bool owns = guard::Owns(cls, selector);
  IMP current = method_getImplementation(inherited);
  if (owns && patch.ours && current == patch.ours) {
    patch.live = true;
    return true;
  }
  const uint64_t generation = patch.generation.load(std::memory_order_relaxed) + 1;
  IMP ours = MakeHook(cls, selector, owns ? current : nullptr, &patch.generation, generation);
  if (owns) {
    method_setImplementation(inherited, ours);
  } else if (!class_addMethod(cls, selector, ours, method_getTypeEncoding(inherited))) {
    imp_removeBlock(ours);
    return false;
  }
  patch.generation.store(generation, std::memory_order_release);
  patch.ours = ours;
  patch.original = owns ? current : nullptr;
  patch.added = !owns;
  patch.live = true;
  return true;
}

uint64_t RestoreAll() {
  uint64_t restored = 0;
  for (auto &entry : Patches()) {
    Patch &patch = entry.second;
    if (!patch.live) continue;
    patch.live = false;
    if (patch.added) continue;
    Class cls = (__bridge Class)reinterpret_cast<void *>(entry.first.first);
    SEL selector = reinterpret_cast<SEL>(entry.first.second);
    Method method = guard::Owns(cls, selector) ? class_getInstanceMethod(cls, selector) : nullptr;
    if (method && method_getImplementation(method) == patch.ours) {
      method_setImplementation(method, patch.original);
      restored++;
    }
  }
  return restored;
}

ArdiaBridgeStatus Attach(NSWindow *window) {
  if (!Active()) return ARDIA_BRIDGE_NO_HOST;
  if (![window isKindOfClass:NSWindow.class]) return ARDIA_BRIDGE_BAD_ARGUMENT;
  Class cls = [window class];
  size_t count = 0;
  const SEL *selectors = Selectors(&count);
  for (size_t i = 0; i < count; i++)
    if (!Install(cls, selectors[i])) return ARDIA_BRIDGE_FAILED;
  objc_setAssociatedObject(window, kHostedClassKey, cls, OBJC_ASSOCIATION_ASSIGN);
  [Attached() addObject:window];
  return ARDIA_BRIDGE_OK;
}

void Detach(NSWindow *window) {
  objc_setAssociatedObject(window, kHostedClassKey, nil, OBJC_ASSOCIATION_ASSIGN);
  [Attached() removeObject:window];
}

void AttachIfActive(NSWindow *window) {
  if (window && Active() && Attach(window) != ARDIA_BRIDGE_OK)
    NSLog(@"[ardia-engine] couldn't route input for window %ld", (long)window.windowNumber);
}

bool SameHooks(const ArdiaHostedWindowHooks &a, const ArdiaHostedWindowHooks &b) {
  return a.context == b.context && a.send_event == b.send_event && a.key_down == b.key_down &&
         a.make_first_responder == b.make_first_responder && a.perform_key_equivalent == b.perform_key_equivalent;
}

}

@interface ABCompletion : NSObject
- (instancetype)initWithRequest:(uint64_t)request;
- (void)finish:(nullable NSDictionary *)payload;
- (void)finishBytes:(nullable NSData *)bytes;
- (void)finish:(nullable NSDictionary *)payload bytes:(nullable NSData *)bytes;
- (void)fail:(NSString *)message;
@end

@implementation ABCompletion {
  std::atomic<bool> _done;
  uint64_t _request;
}

- (instancetype)initWithRequest:(uint64_t)request {
  if ((self = [super init])) {
    _request = request;
    _done.store(false);
  }
  return self;
}

- (bool)claim {
  bool expected = false;
  return _done.compare_exchange_strong(expected, true);
}

- (void)finish:(NSDictionary *)payload {
  if ([self claim]) Complete(_request, ARDIA_COMPLETION_OK, payload ?: @{}, nil);
}

- (void)finishBytes:(NSData *)bytes {
  if ([self claim]) Complete(_request, ARDIA_COMPLETION_OK, @{@"bytes" : @(bytes != nil)}, bytes);
}

- (void)finish:(NSDictionary *)payload bytes:(NSData *)bytes {
  if ([self claim]) Complete(_request, ARDIA_COMPLETION_OK, payload ?: @{}, bytes);
}

- (void)fail:(NSString *)message {
  if ([self claim]) Complete(_request, ARDIA_COMPLETION_ERROR, @{@"error" : message ?: @"failed"}, nil);
}

- (void)dealloc {
  if ([self claim]) Complete(_request, ARDIA_COMPLETION_CANCELLED, nil, nil);
}

@end

@interface ABRegistry : NSObject
- (uint64_t)idFor:(nullable id)object;
- (uint64_t)knownIdFor:(nullable id)object;
- (nullable id)objectFor:(uint64_t)ident;
- (void)hold:(uint64_t)ident;
- (void)drop:(uint64_t)ident;
- (NSArray *)liveObjects;
@end

@implementation ABRegistry {
  NSMapTable *_ids;
  NSMapTable *_objects;
  NSMutableDictionary<NSNumber *, id> *_strong;
  uint64_t _next;
}

- (instancetype)init {
  if ((self = [super init])) {
    _ids = [NSMapTable mapTableWithKeyOptions:NSPointerFunctionsWeakMemory | NSPointerFunctionsObjectPointerPersonality
                                 valueOptions:NSPointerFunctionsStrongMemory];
    _objects = [NSMapTable strongToWeakObjectsMapTable];
    _strong = [NSMutableDictionary dictionary];
  }
  return self;
}

- (uint64_t)idFor:(id)object {
  if (!object) return 0;
  NSNumber *known = [_ids objectForKey:object];
  if (known) return known.unsignedLongLongValue;
  const uint64_t ident = ++_next;
  [_ids setObject:@(ident) forKey:object];
  [_objects setObject:object forKey:@(ident)];
  return ident;
}

- (uint64_t)knownIdFor:(id)object {
  NSNumber *known = object ? [_ids objectForKey:object] : nil;
  return known.unsignedLongLongValue;
}

- (id)objectFor:(uint64_t)ident {
  return ident ? [_objects objectForKey:@(ident)] : nil;
}

- (void)hold:(uint64_t)ident {
  if (id object = [self objectFor:ident]) _strong[@(ident)] = object;
}

- (void)drop:(uint64_t)ident {
  [_strong removeObjectForKey:@(ident)];
}

- (NSArray *)liveObjects {
  return _objects.objectEnumerator.allObjects;
}

@end

namespace {

ABRegistry *Windows() {
  static ABRegistry *registry = [ABRegistry new];
  return registry;
}

ABRegistry *Tabs() {
  static ABRegistry *registry = [ABRegistry new];
  return registry;
}

ABRegistry *Profiles() {
  static ABRegistry *registry = [ABRegistry new];
  return registry;
}

NSMutableDictionary<NSNumber *, void (^)(BOOL)> *DownloadConfirms() {
  static NSMutableDictionary *confirms = [NSMutableDictionary dictionary];
  return confirms;
}

NSUInteger ReleaseConfirms(BOOL close_anyway) {
  NSDictionary *pending = [DownloadConfirms() copy];
  [DownloadConfirms() removeAllObjects];
  for (void (^confirm)(BOOL) in pending.allValues) confirm(close_anyway);
  return pending.count;
}

uint64_t gNextConfirm = 0;

}

@interface ABEngineDelegate : NSObject <ArdiaCoreEngineDelegate>
@end

@interface ABWindowDelegate : NSObject <ArdiaCoreWindowDelegate>
@end

@interface ABTabDelegate : NSObject <ArdiaCoreTabDelegate>
@end

@interface ABScrollObserver : NSObject <ArdiaCorePageScrollObserver>
@end

@interface ABPopupWindow : NSObject <ArdiaCoreWindowDelegate>
+ (BOOL)openTab:(ArdiaCoreTab *)tab home:(ArdiaCoreWindow *)home opener:(ArdiaCoreTab *)opener;
+ (void)tabChanged:(ArdiaCoreTab *)tab;
+ (NSUInteger)openCount;
+ (BOOL)askExternalApp:(NSDictionary<NSString *, id> *)request forTab:(ArdiaCoreTab *)tab;
+ (void)dismissExternalAsksForTab:(ArdiaCoreTab *)tab;
@end

namespace {

ABEngineDelegate *EngineDelegate() {
  static ABEngineDelegate *delegate = [ABEngineDelegate new];
  return delegate;
}

ABWindowDelegate *WindowDelegate() {
  static ABWindowDelegate *delegate = [ABWindowDelegate new];
  return delegate;
}

ABTabDelegate *TabDelegate() {
  static ABTabDelegate *delegate = [ABTabDelegate new];
  return delegate;
}

ABScrollObserver *ScrollObserver() {
  static ABScrollObserver *observer = [ABScrollObserver new];
  return observer;
}

uint64_t TabIdent(ArdiaCoreTab *tab) {
  if (!tab) return 0;
  const uint64_t ident = [Tabs() idFor:tab];
  ardia_tab_adopt::Adopt(tab, TabDelegate());
  return ident;
}

constexpr NSUInteger kUnclaimedExternalAsksKept = 8;

NSMapTable<ArdiaCoreTab *, NSMutableArray<NSDictionary *> *> *UnclaimedExternalAsks() {
  static NSMapTable *asks = [NSMapTable weakToStrongObjectsMapTable];
  return asks;
}

struct PopupExternalAppTestHooks {
  id (*begin_sheet)(NSDictionary<NSString *, id> *request, id window, void (^completion)(BOOL open, BOOL remember));
  void (*end_sheet)(id sheet, id window);
  void (*resolve)(NSString *requestId, BOOL open, BOOL remember);
};

PopupExternalAppTestHooks *g_popup_external_app_test_hooks = nullptr;

void ForgetUnclaimedExternalAsk(NSString *requestId) {
  if (!requestId.length) return;
  NSMapTable<ArdiaCoreTab *, NSMutableArray<NSDictionary *> *> *table = UnclaimedExternalAsks();
  NSArray<ArdiaCoreTab *> *tabs = [[table keyEnumerator] allObjects];
  for (ArdiaCoreTab *tab in tabs) {
    NSMutableArray<NSDictionary *> *held = [table objectForKey:tab];
    for (NSInteger i = (NSInteger)held.count - 1; i >= 0; --i) {
      if ([OptStr(held[i], @"id") isEqualToString:requestId]) [held removeObjectAtIndex:i];
    }
    if (!held.count) [table removeObjectForKey:tab];
  }
}

void ResolveExternalAppInEngine(NSString *requestId, BOOL open, BOOL remember) {
  if (!requestId.length) return;
  ForgetUnclaimedExternalAsk(requestId);
  if (g_popup_external_app_test_hooks && g_popup_external_app_test_hooks->resolve) {
    g_popup_external_app_test_hooks->resolve(requestId, open, remember);
    return;
  }
  [EngineClass() resolveExternalApp:requestId open:open remember:remember];
}

void DropUnclaimedExternalAsks(ArdiaCoreTab *tab) {
  if (!tab) return;
  NSArray<NSDictionary *> *stale = [[UnclaimedExternalAsks() objectForKey:tab] copy];
  [UnclaimedExternalAsks() removeObjectForKey:tab];
  for (NSDictionary *request in stale) {
    NSString *requestId = OptStr(request, @"id");
    if (requestId.length) ResolveExternalAppInEngine(requestId, NO, NO);
  }
}

void EmitPopupExternalAsk(ArdiaCoreTab *tab, NSDictionary<NSString *, id> *request) {
  NSMutableDictionary *sent = [request mutableCopy];
  sent[@"askedInPopupWindow"] = @YES;
  Emit(@{@"event" : @"externalApp", @"tab" : @(TabIdent(tab)), @"request" : sent});
}

uint64_t ProfileIdent(ArdiaCoreProfile *profile) {
  return [Profiles() idFor:profile];
}

uint64_t HeldProfileIdent(ArdiaCoreProfile *profile) {
  const uint64_t ident = ProfileIdent(profile);
  [Profiles() hold:ident];
  return ident;
}

uint64_t WindowIdent(ArdiaCoreWindow *window) {
  return [Windows() knownIdFor:window];
}

void ObserveClose(ArdiaCoreWindow *coreWindow, uint64_t ident) {
  NSWindow *window = coreWindow.window;
  if (!window) return;
  __block id observer = [NSNotificationCenter.defaultCenter addObserverForName:NSWindowWillCloseNotification
                                                                       object:window
                                                                        queue:nil
                                                                   usingBlock:^(NSNotification *) {
                                                                     [NSNotificationCenter.defaultCenter removeObserver:observer];
                                                                     observer = nil;
                                                                     Emit(@{@"event" : @"windowClosed", @"window" : @(ident)});
                                                                     dispatch_async(dispatch_get_main_queue(), ^{
                                                                       [Windows() drop:ident];
                                                                     });
                                                                   }];
}

void StyleBrowserWindow(NSWindow *window) {
  const NSRect frame = window.frame;
  window.styleMask |= NSWindowStyleMaskFullSizeContentView;
  if (!NSEqualRects(window.frame, frame)) [window setFrame:frame display:NO];
  window.titlebarAppearsTransparent = YES;
  window.titleVisibility = NSWindowTitleHidden;
  window.title = @"Ardia";
  window.contentMinSize = NSMakeSize(500, 460);
  window.releasedWhenClosed = NO;
  window.restorable = NO;
  window.tabbingMode = NSWindowTabbingModeDisallowed;
}

ArdiaCoreWindow *MakeWindow(NSRect rect) {
  Class windowClass = WindowClass();
  if (!windowClass) return nil;
  ArdiaCoreWindow *window = [[windowClass alloc] initWithContentRect:rect];
  if (!window || !window.window) return nil;
  StyleBrowserWindow(window.window);
  window.delegate = WindowDelegate();
  const uint64_t ident = [Windows() idFor:window];
  [Windows() hold:ident];
  ObserveClose(window, ident);
  hosted::AttachIfActive(window.window);
  return window;
}

ArdiaCoreTab *TabFor(uint64_t ident) {
  ArdiaCoreTab *tab = [Tabs() objectFor:ident];
  return tab.closed ? nil : tab;
}

ArdiaCoreProfile *ProfileFor(uint64_t ident) {
  ArdiaCoreProfile *profile = [Profiles() objectFor:ident];
  return profile.destroyed ? nil : profile;
}

ArdiaCoreTab *NeedTab(NSDictionary *args, NSString *key) {
  ArdiaCoreTab *tab = TabFor(Ident(args, key));
  if (!tab) Bad([NSString stringWithFormat:@"%@ is not an open tab", key]);
  return tab;
}

ArdiaCoreProfile *NeedProfile(NSDictionary *args, NSString *key) {
  const uint64_t ident = Ident(args, key);
  if (!ident) Bad([NSString stringWithFormat:@"%@ must be a profile id", key]);
  ArdiaCoreProfile *profile = ProfileFor(ident);
  if (!profile) {
    @throw [NSException exceptionWithName:kUnknownProfile
                                   reason:[NSString stringWithFormat:@"%@ is not a loaded profile", key]
                                 userInfo:nil];
  }
  return profile;
}

NSDictionary *KeyEventDict(NSEvent *event) {
  const bool key = event.type == NSEventTypeKeyDown || event.type == NSEventTypeKeyUp;
  const bool flags = event.type == NSEventTypeFlagsChanged;
  return @{
    @"kind" : event.type == NSEventTypeKeyDown ? @"down" : event.type == NSEventTypeKeyUp ? @"up" : @"flagsChanged",
    @"keyCode" : @(key || flags ? event.keyCode : 0),
    @"characters" : key ? (event.characters ?: @"") : @"",
    @"charactersIgnoringModifiers" : key ? (event.charactersIgnoringModifiers ?: @"") : @"",
    @"modifiers" : @(event.modifierFlags & NSEventModifierFlagDeviceIndependentFlagsMask),
    @"isRepeat" : @(key && event.isARepeat),
  };
}

NSDictionary *WithKeyEvent(NSDictionary *base, NSEvent *event) {
  NSMutableDictionary *question = [base mutableCopy];
  question[@"event"] = KeyEventDict(event);
  return question;
}

NSColor *ColorFrom(id value) {
  if (![value isKindOfClass:NSDictionary.class]) return nil;
  NSDictionary *color = value;
  return [NSColor colorWithSRGBRed:OptNum(color, @"r", 0) green:OptNum(color, @"g", 0) blue:OptNum(color, @"b", 0) alpha:OptNum(color, @"a", 1)];
}

void ApplyPageScript() {
  ArdiaCoreEngine *engine = SharedEngine();
  if (!engine) return;
  engine.pageScript = gPageScript;
  gPageScriptPending = false;
}

bool Listening() {
  return Decide(@{@"question" : @"listening"}, false);
}

}

@implementation ABEngineDelegate

- (void)engineDidStart {
  gStarted = true;
  ardia_pip::Install();
  if (gPageScriptPending) ApplyPageScript();
  if (gScrollObserverWanted) [PageViewClass() setScrollObserver:ScrollObserver()];
  if (gGuardInstalled.load() && NSApp) [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
  if (ArdiaCoreProfile *profile = SharedEngine().defaultProfile) HeldProfileIdent(profile);
  Emit(@{@"event" : @"started"});
}

- (int)engineDidAcquireProfileAtPath:(NSString *)userDataDir {
  int32_t (*acquired)(const char *) = gProfileAcquired;
  gProfileAcquired = nullptr;
  return acquired ? acquired(userDataDir.fileSystemRepresentation) : 0;
}

- (void)engineShutdownWillBegin:(BOOL)sessionEnding {
  void (*shutdownWillBegin)(bool) = gShutdownWillBegin;
  gShutdownWillBegin = nullptr;
  if (shutdownWillBegin) shutdownWillBegin(sessionEnding);
}

- (void)engineSessionWillEnd {
  void (*willShutDown)(bool) = gWillShutDown;
  gWillShutDown = nullptr;
  if (willShutDown) willShutDown(true);
  [self engineWillShutDown];
}

- (void)engineWillShutDown {
  void (*willShutDown)(bool) = gWillShutDown;
  gWillShutDown = nullptr;
  if (willShutDown) willShutDown(false);
  gStarted = false;
  Emit(@{@"event" : @"willShutDown"});
  ReleaseConfirms(YES);
}

- (void)engineQuitCancelled {
  Emit(@{@"event" : @"quitCancelled"});
}

- (ArdiaCoreWindow *)engineWindowForNewBrowserOfProfile:(ArdiaCoreProfile *)profile type:(NSString *)type {
  const uint64_t profileId = ProfileIdent(profile);
  const uint64_t answer = Hosted() && gHost.new_window ? gHost.new_window(gHost.context, profileId, type.UTF8String ?: "") : 0;
  if (!answer && [type isEqualToString:@"app"] && Hosted()) {
    NSWindow *opener = nil;
    for (ArdiaCoreWindow *core in [Windows() liveObjects]) {
      if (core.window.isKeyWindow && core.activeProfile == profile) {
        opener = core.window;
        break;
      }
    }
    ardia_host::ChromeAppWindowFrom(opener);
  }
  if (!answer) return nil;
  if (answer != ARDIA_BRIDGE_CREATE_WINDOW) {
    ArdiaCoreWindow *existing = [Windows() objectFor:answer];
    return existing.window ? existing : nil;
  }
  ArdiaCoreWindow *window = MakeWindow(NSMakeRect(0, 0, 1360, 860));
  if (!window) return nil;
  Emit(@{@"event" : @"windowCreatedByEngine", @"window" : @(WindowIdent(window)), @"profile" : @(profileId), @"kind" : type ?: @""});
  return window;
}

- (void)engine:(ArdiaCoreEngine *)engine permissionRequest:(NSDictionary<NSString *, id> *)request tab:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"permissionRequest", @"tab" : @(TabIdent(tab)), @"request" : request ?: @{}});
}

- (void)engine:(ArdiaCoreEngine *)engine permissionRequestDismissed:(NSString *)requestId {
  Emit(@{@"event" : @"permissionDismissed", @"requestId" : requestId ?: @""});
}

- (void)engine:(ArdiaCoreEngine *)engine extensionSidePanel:(NSDictionary<NSString *, id> *)panel tab:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"extensionSidePanel", @"tab" : @(TabIdent(tab)), @"panel" : panel ?: @{}});
}

- (BOOL)engine:(ArdiaCoreEngine *)engine extensionActionPopup:(NSDictionary<NSString *, id> *)popup tab:(ArdiaCoreTab *)tab {
  const uint64_t tabId = TabIdent(tab);
  NSDictionary *payload = popup ?: @{};
  if (!Decide(@{@"question" : @"extensionActionPopup", @"tab" : @(tabId), @"payload" : payload}, false)) return NO;
  Emit(@{@"event" : @"extensionActionPopup", @"tab" : @(tabId), @"popup" : payload});
  return YES;
}

- (BOOL)engine:(ArdiaCoreEngine *)engine extensionActionShortcut:(NSDictionary<NSString *, id> *)shortcut tab:(ArdiaCoreTab *)tab {
  const uint64_t tabId = TabIdent(tab);
  NSDictionary *payload = shortcut ?: @{};
  if (!Decide(@{@"question" : @"extensionActionShortcut", @"tab" : @(tabId), @"payload" : payload}, false)) return NO;
  Emit(@{@"event" : @"extensionActionShortcut", @"tab" : @(tabId), @"shortcut" : payload});
  return YES;
}

- (BOOL)engineIsReservedKeyEvent:(NSEvent *)event {
  if (event.type != NSEventTypeKeyDown) return NO;
  return Decide(WithKeyEvent(@{@"question" : @"reservedKeyEvent"}, event), false);
}

- (BOOL)engineIsReservedKey:(NSString *)key unshiftedKey:(NSString *)unshiftedKey modifiers:(NSEventModifierFlags)modifiers {
  return Decide(@{
    @"question" : @"reservedKey",
    @"key" : key ?: @"",
    @"unshiftedKey" : unshiftedKey ?: @"",
    @"modifiers" : @(modifiers & NSEventModifierFlagDeviceIndependentFlagsMask)
  },
                false);
}

- (void)engine:(ArdiaCoreEngine *)engine
    extensionInstallPrompt:(NSDictionary<NSString *, id> *)prompt
                   profile:(ArdiaCoreProfile *)profile
                       tab:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"extensionInstallPrompt", @"profile" : @(ProfileIdent(profile)), @"tab" : @(TabIdent(tab)), @"prompt" : prompt ?: @{}});
}

- (void)engine:(ArdiaCoreEngine *)engine extensionInstallFailed:(NSString *)message tab:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"extensionInstallFailed", @"tab" : @(TabIdent(tab)), @"message" : message ?: @""});
}

- (void)engine:(ArdiaCoreEngine *)engine extensionFilesDropped:(NSArray<NSString *> *)paths tab:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"extensionFilesDropped", @"tab" : @(TabIdent(tab)), @"paths" : paths ?: @[]});
}

- (void)engine:(ArdiaCoreEngine *)engine deviceChooser:(NSDictionary<NSString *, id> *)chooser tab:(ArdiaCoreTab *)tab {
  if (!Listening()) {
    if ([chooser[@"open"] boolValue]) [EngineClass() cancelDeviceChooser:[chooser[@"id"] intValue]];
    return;
  }
  Emit(@{@"event" : @"deviceChooser", @"tab" : @(TabIdent(tab)), @"chooser" : chooser ?: @{}});
}

- (void)engine:(ArdiaCoreEngine *)engine castDialog:(NSDictionary<NSString *, id> *)dialog tab:(ArdiaCoreTab *)tab {
  if (!Listening()) {
    if ([dialog[@"open"] boolValue]) [EngineClass() closeCastDialog:[dialog[@"id"] intValue]];
    return;
  }
  Emit(@{@"event" : @"castDialog", @"tab" : @(TabIdent(tab)), @"dialog" : dialog ?: @{}});
}

- (void)engine:(ArdiaCoreEngine *)engine castRoutes:(NSArray<NSDictionary<NSString *, NSString *> *> *)routes profile:(ArdiaCoreProfile *)profile {
  Emit(@{@"event" : @"castRoutes", @"profile" : @(ProfileIdent(profile)), @"routes" : routes ?: @[]});
}

@end

@interface ABEarlyReveal : NSView
@end

@implementation ABEarlyReveal

- (NSView *)hitTest:(NSPoint)point {
  return nil;
}

- (BOOL)isAccessibilityElement {
  return NO;
}

- (NSArray *)accessibilityChildren {
  return @[];
}

- (void)willRemoveSubview:(NSView *)subview {
  [super willRemoveSubview:subview];
  __weak ABEarlyReveal *weakSelf = self;
  dispatch_async(dispatch_get_main_queue(), ^{
    ABEarlyReveal *reveal = weakSelf;
    if (reveal && reveal.subviews.count == 0) [reveal removeFromSuperview];
  });
}

@end

static constexpr int64_t kEarlyRevealUnclaimedAfterMs = 500;

@protocol ABPendingNativeViewContainers
+ (nullable NSView *)gpui_v1_pendingContainerForPage:(NSView *)page host:(NSView *)host frame:(NSRect)frame token:(NSObject *)token;
+ (BOOL)gpui_v1_isPending:(NSView *)container;
+ (BOOL)gpui_v1_cancelIfPending:(NSView *)container token:(NSObject *)token;
@end

@interface ABPendingReveal : NSObject
@property(nonatomic, weak) NSView *container;
@property(nonatomic, strong) NSObject *token;
@end

@implementation ABPendingReveal
@end

static Class GpuiViewClass() {
  static Class found;
  if (!found) found = NSClassFromString(@"GPUIView");
  return found;
}

static Class GpuiContainerClass() {
  static Class found;
  if (!found) found = NSClassFromString(@"GPUINativeViewContainer");
  return found;
}

static Class<ABPendingNativeViewContainers> PendingContainers() {
  Class container = GpuiContainerClass();
  if (!container) return nil;
  if (![container respondsToSelector:@selector(gpui_v1_pendingContainerForPage:host:frame:token:)] ||
      ![container respondsToSelector:@selector(gpui_v1_isPending:)] ||
      ![container respondsToSelector:@selector(gpui_v1_cancelIfPending:token:)])
    return nil;
  return (Class<ABPendingNativeViewContainers>)container;
}

static NSMapTable<ArdiaCoreTab *, ABPendingReveal *> *PendingReveals() {
  static NSMapTable<ArdiaCoreTab *, ABPendingReveal *> *reveals;
  if (!reveals) reveals = [NSMapTable weakToStrongObjectsMapTable];
  return reveals;
}

static void CancelPendingReveal(ArdiaCoreTab *tab, ABPendingReveal *expected) {
  if (!tab) return;
  ABPendingReveal *pending = [PendingReveals() objectForKey:tab];
  if (!pending || (expected && pending != expected)) return;
  [PendingReveals() removeObjectForKey:tab];
  NSView *container = pending.container;
  Class<ABPendingNativeViewContainers> containers = PendingContainers();
  if (container && containers) [containers gpui_v1_cancelIfPending:container token:pending.token];
}

static bool IsPendingContainer(NSView *view) {
  Class container = GpuiContainerClass();
  if (!container || ![view isKindOfClass:container]) return false;
  Class<ABPendingNativeViewContainers> containers = PendingContainers();
  return containers && [containers gpui_v1_isPending:view];
}

static bool InEarlyReveal(NSView *view) {
  for (NSView *ancestor = view.superview; ancestor; ancestor = ancestor.superview)
    if ([ancestor isKindOfClass:ABEarlyReveal.class] || IsPendingContainer(ancestor)) return true;
  return false;
}

static bool HostsGpui(NSView *host) {
  Class gpuiView = GpuiViewClass();
  if (!gpuiView) return false;
  for (NSView *subview in host.subviews)
    if ([subview isKindOfClass:gpuiView]) return true;
  return false;
}

static NSView *SoleShownPageContainer(NSView *host) {
  Class container = GpuiContainerClass();
  if (!container || !HostsGpui(host)) return nil;
  NSView *shown = nil;
  for (NSView *subview in host.subviews) {
    if (![subview isKindOfClass:container] || subview.hidden || subview.alphaValue <= 0) continue;
    if (shown) return nil;
    shown = subview;
  }
  return shown;
}

static void MountPendingContainer(Class<ABPendingNativeViewContainers> containers, ArdiaCoreTab *tab, NSView *page, NSView *host, NSRect frame) {
  CancelPendingReveal(tab, nil);
  NSObject *token = [NSObject new];
  NSView *container = [containers gpui_v1_pendingContainerForPage:page host:host frame:frame token:token];
  if (!container) return;
  ABPendingReveal *pending = [ABPendingReveal new];
  pending.container = container;
  pending.token = token;
  [PendingReveals() setObject:pending forKey:tab];
  __weak ArdiaCoreTab *weakTab = tab;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, kEarlyRevealUnclaimedAfterMs * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
    ArdiaCoreTab *owner = weakTab;
    if (owner) {
      CancelPendingReveal(owner, pending);
      return;
    }
    NSView *orphan = pending.container;
    Class<ABPendingNativeViewContainers> still = PendingContainers();
    if (orphan && still) [still gpui_v1_cancelIfPending:orphan token:pending.token];
  });
}

static bool CanStageFromOpener(ArdiaCoreWindow *window, ArdiaCoreTab *tab, ArdiaCoreTab *opener, NSView *outgoing) {
  if (window.internal || window.automation || window.actedFullScreen || (window.window.styleMask & NSWindowStyleMaskFullScreen)) return false;
  if (opener.view.superview != outgoing || opener.temporary || tab.temporary || tab.popupFeatures) return false;
  ArdiaCoreProfile *profile = tab.profile;
  if (!profile || profile.offTheRecord || profile.destroyed || profile != opener.profile || profile != window.activeProfile) return false;
  if (!tab.committedInitial || tab.initialDocumentAccessed) return false;
  NSString *url = tab.url;
  return [url hasPrefix:@"https://"] || [url hasPrefix:@"http://"];
}

static void RevealInsertedTab(ArdiaCoreWindow *window, ArdiaCoreTab *tab, ArdiaCoreTab *opener, NSString *disposition) {
  if (!Hosted() || ![disposition isEqualToString:@"foreground_tab"]) return;
  NSView *page = tab.view, *host = window.hostView;
  if (!page || page.superview || page.window || !host.window.visible) return;
  NSView *outgoing = SoleShownPageContainer(host);
  if (!outgoing) return;
  if (Class<ABPendingNativeViewContainers> containers = PendingContainers()) {
    if (opener && !CanStageFromOpener(window, tab, opener, outgoing)) return;
    MountPendingContainer(containers, tab, page, host, outgoing.frame);
    return;
  }
  if (opener) return;
  ABEarlyReveal *reveal = [[ABEarlyReveal alloc] initWithFrame:outgoing.frame];
  reveal.wantsLayer = YES;
  reveal.alphaValue = 0;
  page.frame = reveal.bounds;
  [reveal addSubview:page];
  [host addSubview:reveal positioned:NSWindowBelow relativeTo:nil];
  __weak ABEarlyReveal *weakReveal = reveal;
  __weak NSView *weakPage = page;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, kEarlyRevealUnclaimedAfterMs * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
    ABEarlyReveal *unclaimed = weakReveal;
    if (!unclaimed) return;
    NSView *stillHere = weakPage;
    if (stillHere && stillHere.superview == unclaimed) [stillHere removeFromSuperview];
    [unclaimed removeFromSuperview];
  });
}

@implementation ABWindowDelegate

- (void)window:(ArdiaCoreWindow *)window didInsertTab:(ArdiaCoreTab *)tab opener:(ArdiaCoreTab *)opener disposition:(NSString *)disposition {
  RevealInsertedTab(window, tab, opener, disposition);
  Emit(@{
    @"event" : @"tabInserted",
    @"window" : @(WindowIdent(window)),
    @"tab" : @(TabIdent(tab)),
    @"opener" : @(TabIdent(opener)),
    @"disposition" : disposition ?: @""
  });
}

- (void)window:(ArdiaCoreWindow *)window didRemoveTab:(ArdiaCoreTab *)tab {
  CancelPendingReveal(tab, nil);
  Emit(@{@"event" : @"tabRemoved", @"window" : @(WindowIdent(window)), @"tab" : @(TabIdent(tab))});
}

- (void)window:(ArdiaCoreWindow *)window didActivateTab:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"tabActivated", @"window" : @(WindowIdent(window)), @"tab" : @(TabIdent(tab))});
}

- (void)window:(ArdiaCoreWindow *)window devToolsDidChangeForTab:(ArdiaCoreTab *)tab view:(NSView *)devToolsView {
  Emit(@{@"event" : @"devToolsChanged", @"window" : @(WindowIdent(window)), @"tab" : @(TabIdent(tab)), @"open" : @(devToolsView != nil)});
}

- (void)window:(ArdiaCoreWindow *)window tab:(ArdiaCoreTab *)tab didChangeFullscreen:(BOOL)fullscreen {
  objc_setAssociatedObject(tab, kPageFullscreenKey, @(fullscreen), OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  Emit(@{@"event" : @"fullscreen", @"window" : @(WindowIdent(window)), @"tab" : @(TabIdent(tab)), @"fullscreen" : @(fullscreen)});
}

- (void)window:(ArdiaCoreWindow *)window passwordPrompt:(NSDictionary<NSString *, id> *)prompt forTab:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"passwordPrompt", @"window" : @(WindowIdent(window)), @"tab" : @(TabIdent(tab)), @"prompt" : prompt ?: @{}});
}

- (void)window:(ArdiaCoreWindow *)window autofillPrompt:(NSDictionary<NSString *, id> *)prompt forTab:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"autofillPrompt", @"window" : @(WindowIdent(window)), @"tab" : @(TabIdent(tab)), @"prompt" : prompt ?: @{}});
}

- (void)window:(ArdiaCoreWindow *)window showRequestedActive:(BOOL)active {
  Emit(@{@"event" : @"showRequested", @"window" : @(WindowIdent(window)), @"active" : @(active)});
}

- (BOOL)windowShouldClose:(ArdiaCoreWindow *)window {
  return Decide(@{@"question" : @"windowShouldClose", @"window" : @(WindowIdent(window))}, true);
}

- (void)windowDidCancelClose:(ArdiaCoreWindow *)window {
  Emit(@{@"event" : @"closeCancelled", @"window" : @(WindowIdent(window))});
}

- (void)windowCanTakeTabs:(ArdiaCoreWindow *)window {
  Emit(@{@"event" : @"canTakeTabs", @"window" : @(WindowIdent(window))});
}

- (void)window:(ArdiaCoreWindow *)window confirmCloseWithDownloads:(int)count completion:(void (^)(BOOL))completion {
  if (!completion) return;
  if (!Listening()) return completion(YES);
  const uint64_t request = ++gNextConfirm;
  DownloadConfirms()[@(request)] = [completion copy];
  Emit(@{@"event" : @"confirmCloseWithDownloads", @"window" : @(WindowIdent(window)), @"count" : @(count), @"request" : @(request)});
}

- (BOOL)window:(ArdiaCoreWindow *)window preHandleKeyEvent:(NSEvent *)event {
  return Decide(WithKeyEvent(@{@"question" : @"preHandleKey", @"window" : @(WindowIdent(window))}, event), false);
}

- (BOOL)window:(ArdiaCoreWindow *)window handleKeyEvent:(NSEvent *)event {
  const NSEventModifierFlags chord = event.modifierFlags &
      (NSEventModifierFlagCommand | NSEventModifierFlagControl | NSEventModifierFlagOption);
  if (chord == NSEventModifierFlagCommand) {
    NSString *key = event.charactersIgnoringModifiers;
    if (key.length == 1) {
      const unichar character = [key characterAtIndex:0];
      if (character == NSLeftArrowFunctionKey || character == NSRightArrowFunctionKey) {
        NSResponder *responder = window.window.firstResponder;
        if ([responder isKindOfClass:NSText.class] ||
            [PageViewClass() isEditingText:(NSView *)responder]) return YES;
      }
    }
  }
  return Decide(WithKeyEvent(@{@"question" : @"handleKey", @"window" : @(WindowIdent(window))}, event), false);
}

@end

static void EmitTitle(ArdiaCoreTab *tab, NSString *event) {
  Emit(@{@"event" : event, @"tab" : @(TabIdent(tab)), @"title" : tab.title ?: @"", @"url" : tab.url ?: @"", @"loading" : @(tab.loading)});
}

@implementation ABTabDelegate

- (void)tabDidChangeTitle:(ArdiaCoreTab *)tab {
  EmitTitle(tab, @"title");
  [ABPopupWindow tabChanged:tab];
}

- (void)tabDidChangeURL:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"url", @"tab" : @(TabIdent(tab)), @"url" : tab.url ?: @""});
  EmitTitle(tab, @"shownTitle");
  [ABPopupWindow tabChanged:tab];
}

- (void)tabDidChangeLoading:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"loading", @"tab" : @(TabIdent(tab)), @"loading" : @(tab.loading)});
  EmitTitle(tab, @"shownTitle");
}

- (void)tabDidChangeProgress:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"progress", @"tab" : @(TabIdent(tab)), @"progress" : @(tab.progress)});
}

- (void)tabDidChangeFavicon:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"favicon", @"tab" : @(TabIdent(tab)), @"url" : tab.faviconURL ?: NSNull.null});
}

- (void)tabDidChangeNavigationState:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"navigationState", @"tab" : @(TabIdent(tab)), @"canGoBack" : @(tab.canGoBack), @"canGoForward" : @(tab.canGoForward)});
}

- (void)tab:(ArdiaCoreTab *)tab didFindMatches:(int)count active:(int)active final:(BOOL)final {
  Emit(@{@"event" : @"findMatches", @"tab" : @(TabIdent(tab)), @"count" : @(count), @"active" : @(active), @"final" : @(final)});
}

- (void)tab:(ArdiaCoreTab *)tab
    didReceivePageMessage:(NSString *)kind
                     json:(NSString *)json
                    frame:(NSString *)frameId
                     main:(BOOL)main
                   origin:(NSString *)origin {
  if ([kind isEqualToString:@"pipCaptions"]) {
    [[ACPiPSource existingForTab:tab] receiveCaptions:json frame:frameId ?: @"" main:main];
    return;
  }
  if ([kind isEqualToString:@"nowPlaying"]) ardia_pip::NoteMediaFrame(tab, frameId ?: @"", main);
  Emit(@{
    @"event" : @"pageMessage",
    @"tab" : @(TabIdent(tab)),
    @"kind" : kind ?: @"",
    @"json" : json ?: @"",
    @"frame" : frameId ?: @"",
    @"main" : @(main),
    @"origin" : origin.length ? origin : NSNull.null
  });
}

- (void)tabWillClose:(ArdiaCoreTab *)tab {
  ACNotePageShown(tab, NO);
  ACCaptureTabMoved(TabIdent(tab));
  DropUnclaimedExternalAsks(tab);
  [ABPopupWindow dismissExternalAsksForTab:tab];
  Emit(@{@"event" : @"willClose", @"tab" : @(TabIdent(tab))});
}

- (void)tab:(ArdiaCoreTab *)tab rendererGone:(NSString *)status code:(int)code {
  ACClearPageFrame(tab);
  Emit(@{@"event" : @"rendererGone", @"tab" : @(TabIdent(tab)), @"status" : status ?: @"", @"code" : @(code)});
}

- (void)tab:(ArdiaCoreTab *)tab didFailLoad:(NSString *)url code:(int)code description:(NSString *)text {
  Emit(@{@"event" : @"failLoad", @"tab" : @(TabIdent(tab)), @"url" : url ?: @"", @"code" : @(code), @"description" : text ?: @""});
}

- (void)tab:(ArdiaCoreTab *)tab didChangeStatusText:(NSString *)text {
  Emit(@{@"event" : @"statusText", @"tab" : @(TabIdent(tab)), @"text" : text ?: @""});
}

- (void)tab:(ArdiaCoreTab *)tab didRequestAppURL:(NSString *)url userGesture:(BOOL)userGesture {
  Emit(@{@"event" : @"appUrl", @"tab" : @(TabIdent(tab)), @"url" : url ?: @"", @"userGesture" : @(userGesture)});
}

- (void)tabDidChangeThemeColor:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"themeColor", @"tab" : @(TabIdent(tab)), @"color" : tab.themeColor ?: NSNull.null});
}

- (void)tabDidCommitDocument:(ArdiaCoreTab *)tab {
  ACPageDocumentCommitted(tab);
  ACCaptureTabMoved(TabIdent(tab));
  DropUnclaimedExternalAsks(tab);
  [ABPopupWindow dismissExternalAsksForTab:tab];
  Emit(@{@"event" : @"committed", @"tab" : @(TabIdent(tab))});
}

- (void)tabDidGainFocus:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"focus", @"tab" : @(TabIdent(tab))});
}

- (void)tabDidChangeAudio:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"audio", @"tab" : @(TabIdent(tab)), @"audible" : @(tab.audible), @"muted" : @(tab.muted)});
}

- (void)tabDidChangeSecurity:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"security", @"tab" : @(TabIdent(tab))});
  [ABPopupWindow tabChanged:tab];
}

- (void)tabDidChangeZoom:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"zoom", @"tab" : @(TabIdent(tab)), @"zoom" : @(tab.zoomFactor)});
}

- (void)tab:(ArdiaCoreTab *)tab didBlockPopup:(NSDictionary<NSString *, NSString *> *)popup {
  Emit(@{@"event" : @"popupBlocked", @"tab" : @(TabIdent(tab)), @"popup" : popup ?: @{}});
}

- (void)tab:(ArdiaCoreTab *)tab preferredSizeDidChange:(NSSize)size {
  Emit(@{@"event" : @"preferredSize", @"tab" : @(TabIdent(tab)), @"width" : @(size.width), @"height" : @(size.height)});
}

- (void)tab:(ArdiaCoreTab *)tab resizeAcknowledgedAfter:(double)milliseconds {
  Emit(@{@"event" : @"resizeAck", @"tab" : @(TabIdent(tab)), @"ms" : @(milliseconds)});
}

- (void)tab:(ArdiaCoreTab *)tab externalAppRequest:(NSDictionary<NSString *, id> *)request {
  if ([ABPopupWindow askExternalApp:request forTab:tab]) return;
  if (OptStr(request, @"id").length && OptStr(request, @"app").length) {
    NSMutableArray *held = [UnclaimedExternalAsks() objectForKey:tab];
    if (!held) [UnclaimedExternalAsks() setObject:(held = [NSMutableArray array]) forKey:tab];
    [held addObject:request];
    if (held.count > kUnclaimedExternalAsksKept) [held removeObjectAtIndex:0];
  }
  Emit(@{@"event" : @"externalApp", @"tab" : @(TabIdent(tab)), @"request" : request ?: @{}});
}

- (void)tab:(ArdiaCoreTab *)tab requestsActivation:(NSString *)reason {
  BOOL fromOtherApp = NO;
  const BOOL backToTab = ardia_pip::TabRequestedActivationFor(tab, [reason isEqualToString:@"pictureInPicture"], &fromOtherApp);
  Emit(@{@"event" : @"activation", @"tab" : @(TabIdent(tab)), @"reason" : backToTab ? @"pictureInPicture" : reason ?: @"", @"fromOtherApp" : @(backToTab && fromOtherApp)});
}

- (void)tab:(ArdiaCoreTab *)tab didChangePictureInPicture:(NSDictionary<NSString *, id> *)state {
  Emit(@{@"event" : @"pip", @"tab" : @(TabIdent(tab)), @"state" : state ?: @{}});
  ardia_pip::TabChangedPictureInPicture(tab, state ?: @{});
}

- (void)tab:(ArdiaCoreTab *)tab didShowAutofillSuggestions:(NSArray<NSDictionary<NSString *, NSString *> *> *)items {
  Emit(@{@"event" : @"autofillSuggestions", @"tab" : @(TabIdent(tab)), @"items" : items ?: @[]});
}

- (void)tab:(ArdiaCoreTab *)tab didBlockRequests:(int)count lastURL:(NSString *)url {
  Emit(@{@"event" : @"blockedRequests", @"tab" : @(TabIdent(tab)), @"count" : @(count), @"url" : url ?: @""});
}

- (NSArray<NSDictionary<NSString *, NSString *> *> *)tab:(ArdiaCoreTab *)tab contextMenuItemsForSelection:(NSString *)text {
  return ardia_answers::MenuItems(Answer(@{@"question" : @"contextMenuItems", @"tab" : @(TabIdent(tab)), @"on" : @"selection", @"value" : text ?: @""}));
}

- (NSArray<NSDictionary<NSString *, NSString *> *> *)tab:(ArdiaCoreTab *)tab contextMenuItemsForPage:(NSString *)url {
  return ardia_answers::MenuItems(Answer(@{@"question" : @"contextMenuItems", @"tab" : @(TabIdent(tab)), @"on" : @"page", @"value" : url ?: @""}));
}

- (void)tab:(ArdiaCoreTab *)tab
    contextMenuCommand:(NSString *)itemId
                  text:(NSString *)selection
             modifiers:(NSDictionary<NSString *, NSNumber *> *)modifiers {
  Emit(@{
    @"event" : @"contextMenuCommand",
    @"tab" : @(TabIdent(tab)),
    @"item" : itemId ?: @"",
    @"text" : selection ?: @"",
    @"modifiers" : modifiers ?: @{}
  });
}

- (NSString *)tab:(ArdiaCoreTab *)tab linkToCopy:(NSString *)url {
  id link = Answer(@{@"question" : @"linkToCopy", @"tab" : @(TabIdent(tab)), @"value" : url ?: @""});
  return [link isKindOfClass:NSString.class] && [link length] ? link : nil;
}

- (void)tab:(ArdiaCoreTab *)tab shareFromContextMenu:(NSDictionary<NSString *, id> *)share {
  NSMutableDictionary *item = [(share ?: @{}) mutableCopy];
  id image = item[@"image"];
  [item removeObjectsForKeys:@[ @"image", @"imageFile" ]];
  if ([image isKindOfClass:NSData.class])
    if (NSString *file = StageSharedImage(image)) item[@"imageFile"] = file;
  Emit(@{@"event" : @"shareFromContextMenu", @"tab" : @(TabIdent(tab)), @"share" : item});
}

- (void)tab:(ArdiaCoreTab *)tab didShowContextMenu:(NSArray<NSDictionary *> *)items {
  Emit(@{@"event" : @"contextMenuShown", @"tab" : @(TabIdent(tab)), @"items" : items ?: @[]});
}

- (NSDictionary<NSString *, id> *)tab:(ArdiaCoreTab *)tab runContextMenu:(NSDictionary<NSString *, id> *)menu {
  return ardia_answers::ContextMenuRun(Answer(@{@"question" : @"runContextMenu", @"tab" : @(TabIdent(tab)), @"menu" : menu ?: @{}}));
}

static uint64_t OwnerWindowIdent(ArdiaCoreTab *tab) {
  ArdiaCoreProfile *profile = tab.profile;
  if (!profile) return 0;
  for (ArdiaCoreWindow *core in [Windows() liveObjects])
    if ([[core tabsForProfile:profile] containsObject:tab]) return WindowIdent(core);
  return 0;
}

- (NSArray<NSString *> *)tab:(ArdiaCoreTab *)tab answerFileChooser:(NSDictionary<NSString *, id> *)chooser {
  if (![chooser isKindOfClass:NSDictionary.class]) return nil;
  NSMutableDictionary *question = [chooser mutableCopy];
  question[@"question"] = @"armedFileChooser";
  question[@"tab"] = @(TabIdent(tab));
  const uint64_t window = OwnerWindowIdent(tab);
  if (window) question[@"window"] = @(window);
  NSArray<NSString *> *picks = ardia_answers::ChosenPaths(Answer(question));
  if (!picks) return nil;
  NSLog(@"[ardia-engine] file chooser answered for the ardia command: %@",
        picks.count ? [NSString stringWithFormat:@"chose %lu", (unsigned long)picks.count] : @"cancelled");
  return picks;
}

- (void)tab:(ArdiaCoreTab *)tab navigationBecameDownload:(NSString *)url {
  Emit(@{@"event" : @"becameDownload", @"tab" : @(TabIdent(tab)), @"url" : url ?: @""});
}

- (void)tabDidChangeDiscarded:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"discarded", @"tab" : @(TabIdent(tab)), @"discarded" : @(tab.discarded), @"reason" : tab.discardReason ?: NSNull.null});
}

- (void)tabBecameUnresponsive:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"unresponsive", @"tab" : @(TabIdent(tab))});
}

- (void)tabBecameResponsive:(ArdiaCoreTab *)tab {
  Emit(@{@"event" : @"responsive", @"tab" : @(TabIdent(tab))});
}

- (void)tab:(ArdiaCoreTab *)tab didChangeMediaAccess:(NSDictionary<NSString *, NSNumber *> *)access {
  Emit(@{@"event" : @"mediaAccess", @"tab" : @(TabIdent(tab)), @"access" : access ?: @{}});
}

@end

namespace {

constexpr CGFloat kPopupOriginStripHeight = 28;

NSString *PopupHostAndPort(NSURLComponents *parts) {
  NSString *host = parts.encodedHost.lowercaseString ?: @"";
  return parts.port ? [NSString stringWithFormat:@"%@:%@", host, parts.port] : host;
}

NSString *PopupOriginText(NSString *url) {
  if (!url.length) return @"about:blank";
  NSURLComponents *parts = [NSURLComponents componentsWithString:url];
  NSString *scheme = parts.scheme.lowercaseString;
  if (!scheme.length) {
    const NSRange colon = [url rangeOfString:@":"];
    return colon.location == NSNotFound ? url : [url substringToIndex:colon.location + 1];
  }
  if ([scheme isEqualToString:@"blob"] || [scheme isEqualToString:@"filesystem"]) {
    NSURLComponents *inner = [NSURLComponents componentsWithString:parts.percentEncodedPath ?: @""];
    NSString *origin = inner.scheme.length && inner.encodedHost.length
                           ? [NSString stringWithFormat:@"%@://%@", inner.scheme.lowercaseString, PopupHostAndPort(inner)]
                           : @"";
    return [NSString stringWithFormat:@"%@:%@", scheme, origin];
  }
  if (parts.encodedHost.length) {
    NSString *hostAndPort = PopupHostAndPort(parts);
    return [scheme isEqualToString:@"https"] ? hostAndPort : [NSString stringWithFormat:@"%@://%@", scheme, hostAndPort];
  }
  if ([scheme isEqualToString:@"about"]) return [@"about:" stringByAppendingString:parts.path ?: @""];
  if ([scheme isEqualToString:@"file"]) return [@"file://" stringByAppendingString:parts.path ?: @""];
  return [scheme stringByAppendingString:@":"];
}

NSMutableSet<ABPopupWindow *> *PopupWindows() {
  static NSMutableSet *windows = [NSMutableSet set];
  return windows;
}

}

@interface ABPopupOriginStrip : NSView
- (void)showURL:(NSString *)url security:(NSString *)level;
@end

@implementation ABPopupOriginStrip {
  NSImageView *_glyph;
  NSTextField *_origin;
}

- (instancetype)initWithFrame:(NSRect)frame {
  if (!(self = [super initWithFrame:frame])) return nil;
  self.clipsToBounds = YES;
  _glyph = [[NSImageView alloc] initWithFrame:NSZeroRect];
  _glyph.symbolConfiguration = [NSImageSymbolConfiguration configurationWithPointSize:11 weight:NSFontWeightMedium];
  _origin = [NSTextField labelWithString:@""];
  _origin.font = [NSFont systemFontOfSize:12];
  _origin.textColor = NSColor.labelColor;
  _origin.lineBreakMode = NSLineBreakByTruncatingHead;
  [self addSubview:_glyph];
  [self addSubview:_origin];
  self.needsLayout = YES;
  return self;
}

- (BOOL)isOpaque {
  return YES;
}

- (BOOL)mouseDownCanMoveWindow {
  return YES;
}

- (void)setFrameSize:(NSSize)newSize {
  [super setFrameSize:newSize];
  [self setNeedsLayout:YES];
}

- (void)layout {
  [super layout];
  const NSSize size = self.bounds.size;
  const CGFloat inset = 10, glyph = 16, gap = 5;
  const CGFloat text = ceil(_origin.intrinsicContentSize.height);
  NSRect glyphTarget = NSMakeRect(inset, floor((size.height - glyph) / 2), glyph, glyph);
  if (!NSEqualRects(_glyph.frame, glyphTarget)) {
    _glyph.frame = glyphTarget;
  }
  const CGFloat left = inset + glyph + gap;
  NSRect originTarget = NSMakeRect(left, floor((size.height - text) / 2), MAX(size.width - left - inset, 0), text);
  if (!NSEqualRects(_origin.frame, originTarget)) {
    _origin.frame = originTarget;
  }
}

- (void)drawRect:(NSRect)dirtyRect {
  [NSColor.windowBackgroundColor setFill];
  NSRectFill(NSIntersectionRect(dirtyRect, self.bounds));
  [NSColor.separatorColor setFill];
  NSRectFillUsingOperation(NSMakeRect(0, 0, NSWidth(self.bounds), 1 / MAX(self.window.backingScaleFactor, 1)),
                           NSCompositingOperationSourceOver);
}

- (void)showURL:(NSString *)url security:(NSString *)level {
  _origin.stringValue = PopupOriginText(url);
  NSString *scheme = [NSURLComponents componentsWithString:url].scheme.lowercaseString;
  if (!level) level = [scheme isEqualToString:@"http"] || [scheme isEqualToString:@"ws"] ? @"insecure" : @"none";
  const bool secureScheme = [scheme isEqualToString:@"https"] || [scheme isEqualToString:@"wss"];
  NSString *symbol = @"info.circle", *description = secureScheme ? @"Connection security unknown" : @"Local or internal page";
  NSColor *tint = NSColor.secondaryLabelColor;
  if ([level isEqualToString:@"secure"]) {
    symbol = @"lock.fill";
    description = @"Connection is secure";
  } else if ([level isEqualToString:@"insecure"] || [level isEqualToString:@"mixed"] || [level isEqualToString:@"certificateError"]) {
    symbol = @"lock.open.trianglebadge.exclamationmark.fill";
    description = @"Connection is not secure";
    if ([level isEqualToString:@"certificateError"]) tint = [NSColor colorWithSRGBRed:1 green:0x5F / 255.0 blue:0x57 / 255.0 alpha:1];
  }
  _glyph.image = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:description];
  _glyph.contentTintColor = tint;
  self.needsLayout = YES;
}

@end

@implementation ABPopupWindow {
  ArdiaCoreWindow *_coreWindow;
  ArdiaCoreTab *_tab;
  __weak ArdiaCoreWindow *_home;
  __weak ArdiaCoreTab *_opener;
  ABPopupOriginStrip *_strip;
  NSString *_activeExternalAskId;
  id _activeExternalSheet;
  NSMutableArray<NSDictionary<NSString *, id> *> *_pendingExternalAsks;
  id _closeObserver;
  BOOL _adopting;
  BOOL _showInactive;
  BOOL _shown;
}

+ (BOOL)openTab:(ArdiaCoreTab *)tab home:(ArdiaCoreWindow *)home opener:(ArdiaCoreTab *)opener {
  if (!tab || tab.closed) return NO;
  ABPopupWindow *popup = [[ABPopupWindow alloc] initWithTab:tab home:home opener:opener];
  if (!popup) return NO;
  [PopupWindows() addObject:popup];
  __weak ABPopupWindow *weakPopup = popup;
  dispatch_async(dispatch_get_main_queue(), ^{
    [weakPopup takeTab];
  });
  return YES;
}

+ (void)tabChanged:(ArdiaCoreTab *)tab {
  for (ABPopupWindow *popup in PopupWindows())
    if (popup->_tab == tab) {
      [popup updateTitle];
      [popup updateOrigin];
    }
}

+ (NSUInteger)openCount {
  return PopupWindows().count;
}

+ (void)dismissExternalAsksForTab:(ArdiaCoreTab *)tab {
  for (ABPopupWindow *popup in [PopupWindows() copy])
    if (popup->_tab == tab) [popup dismissExternalAsks];
}

+ (BOOL)askExternalApp:(NSDictionary<NSString *, id> *)request forTab:(ArdiaCoreTab *)tab {
  for (ABPopupWindow *popup in PopupWindows())
    if (popup->_tab == tab && popup->_shown) return [popup askExternalApp:request];
  return NO;
}

- (BOOL)askExternalApp:(NSDictionary<NSString *, id> *)request {
  NSString *requestId = OptStr(request, @"id");
  NSWindow *window = _coreWindow.window;
  if (!requestId.length || !OptStr(request, @"app").length || !window) return NO;
  EmitPopupExternalAsk(_tab, request);
  if (_activeExternalSheet) {
    if (!_pendingExternalAsks) _pendingExternalAsks = [NSMutableArray array];
    [_pendingExternalAsks addObject:request];
    return YES;
  }
  [self presentExternalAppSheet:request onWindow:window];
  return YES;
}

- (void)presentExternalAppSheet:(NSDictionary<NSString *, id> *)request onWindow:(NSWindow *)window {
  NSString *requestId = OptStr(request, @"id");
  if (!requestId.length || !window) return;
  __weak ABPopupWindow *weakSelf = self;
  void (^finish)(BOOL, BOOL) = ^(BOOL open, BOOL remember) {
    ABPopupWindow *popup = weakSelf;
    if (!popup || ![popup->_activeExternalAskId isEqualToString:requestId]) return;
    popup->_activeExternalAskId = nil;
    popup->_activeExternalSheet = nil;
    ResolveExternalAppInEngine(requestId, open, remember);
    [popup presentNextExternalAsk];
  };
  _activeExternalAskId = requestId;
  if (g_popup_external_app_test_hooks && g_popup_external_app_test_hooks->begin_sheet) {
    _activeExternalSheet = g_popup_external_app_test_hooks->begin_sheet(request, window, finish);
    return;
  }
  NSAlert *alert = [NSAlert new];
  alert.messageText = OptStr(request, @"title") ?: @"";
  alert.informativeText = OptStr(request, @"message") ?: @"";
  [alert addButtonWithTitle:@"Open"];
  [alert addButtonWithTitle:@"Cancel"].keyEquivalent = @"\e";
  if (NSString *remember = OptStr(request, @"remember")) {
    alert.showsSuppressionButton = YES;
    alert.suppressionButton.title = remember;
  }
  _activeExternalSheet = alert;
  [alert beginSheetModalForWindow:window
                completionHandler:^(NSModalResponse response) {
                  const BOOL open = response == NSAlertFirstButtonReturn;
                  const BOOL remember = open && alert.showsSuppressionButton && alert.suppressionButton.state == NSControlStateValueOn;
                  finish(open, remember);
                }];
}

- (void)presentNextExternalAsk {
  NSWindow *window = _coreWindow.window;
  while (!_activeExternalSheet && _pendingExternalAsks.count) {
    NSDictionary<NSString *, id> *next = _pendingExternalAsks.firstObject;
    [_pendingExternalAsks removeObjectAtIndex:0];
    NSString *requestId = OptStr(next, @"id");
    if (!requestId.length) continue;
    if (!window) {
      ResolveExternalAppInEngine(requestId, NO, NO);
      continue;
    }
    [self presentExternalAppSheet:next onWindow:window];
  }
}

- (void)dismissExternalAsks {
  NSString *activeId = _activeExternalAskId;
  id activeSheet = _activeExternalSheet;
  NSArray<NSDictionary<NSString *, id> *> *queued = [_pendingExternalAsks copy];
  _activeExternalAskId = nil;
  _activeExternalSheet = nil;
  [_pendingExternalAsks removeAllObjects];
  if (activeSheet) {
    NSWindow *window = _coreWindow.window;
    if (g_popup_external_app_test_hooks && g_popup_external_app_test_hooks->end_sheet) {
      g_popup_external_app_test_hooks->end_sheet(activeSheet, window);
    } else if ([activeSheet isKindOfClass:NSAlert.class]) {
      NSWindow *sheet = ((NSAlert *)activeSheet).window;
      NSWindow *parent = sheet.sheetParent;
      if (!parent && window && sheet && [window.sheets containsObject:sheet]) parent = window;
      if (parent && sheet) [parent endSheet:sheet returnCode:NSModalResponseCancel];
    }
  }
  if (activeId.length) ResolveExternalAppInEngine(activeId, NO, NO);
  for (NSDictionary<NSString *, id> *request in queued) {
    NSString *requestId = OptStr(request, @"id");
    if (requestId.length) ResolveExternalAppInEngine(requestId, NO, NO);
  }
}

- (instancetype)initWithTab:(ArdiaCoreTab *)tab home:(ArdiaCoreWindow *)home opener:(ArdiaCoreTab *)opener {
  if (!(self = [super init])) return nil;
  Class windowClass = WindowClass();
  if (!windowClass) return nil;
  _tab = tab;
  _home = home;
  _opener = opener;
  NSDictionary<NSString *, NSNumber *> *features = tab.popupFeatures ?: @{};
  const NSSize size = NSMakeSize(MAX(features[@"width"] ? features[@"width"].doubleValue : 500, 200),
                                 MAX(features[@"height"] ? features[@"height"].doubleValue : 600, 150) + kPopupOriginStripHeight);
  _coreWindow = [[windowClass alloc] initWithContentRect:NSMakeRect(0, 0, size.width, size.height)];
  NSWindow *window = _coreWindow.window;
  if (!window) return nil;
  _coreWindow.delegate = self;
  window.styleMask |= NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskMiniaturizable | NSWindowStyleMaskResizable;
  window.releasedWhenClosed = NO;
  window.restorable = NO;
  window.tabbingMode = NSWindowTabbingModeDisallowed;
  window.minSize = NSMakeSize(200, 150);
  [window setContentSize:size];
  [self placeWithFeatures:features];
  __weak ABPopupWindow *weakSelf = self;
  _closeObserver = [NSNotificationCenter.defaultCenter addObserverForName:NSWindowWillCloseNotification
                                                                   object:window
                                                                    queue:nil
                                                               usingBlock:^(NSNotification *) {
                                                                 [weakSelf windowWillClose];
                                                               }];
  return self;
}

- (void)placeWithFeatures:(NSDictionary<NSString *, NSNumber *> *)features {
  NSWindow *window = _coreWindow.window;
  NSWindow *parent = _home.window;
  NSScreen *screen = parent.screen ?: NSScreen.mainScreen;
  const NSRect visible = screen.visibleFrame;
  NSRect frame = window.frame;
  if (!NSIsEmptyRect(visible)) frame.size = NSMakeSize(MIN(NSWidth(frame), NSWidth(visible)), MIN(NSHeight(frame), NSHeight(visible)));
  if (features[@"x"] || features[@"y"]) {
    const NSRect primary = NSScreen.screens.firstObject.frame;
    const NSRect content = [window contentRectForFrameRect:frame];
    const CGFloat left = features[@"x"] ? features[@"x"].doubleValue : NSMidX(parent.frame) - NSWidth(frame) / 2;
    const CGFloat top = features[@"y"] ? features[@"y"].doubleValue : NSMaxY(primary) - NSMaxY(parent.frame) + 60;
    frame.origin = NSMakePoint(left, NSMaxY(primary) - top - NSHeight(content));
  } else if (parent) {
    frame.origin = NSMakePoint(NSMidX(parent.frame) - NSWidth(frame) / 2, NSMaxY(parent.frame) - NSHeight(frame) - 60);
  } else {
    [window center];
    frame.origin = window.frame.origin;
  }
  frame.origin.x = MAX(NSMinX(visible), MIN(NSMinX(frame), NSMaxX(visible) - NSWidth(frame)));
  frame.origin.y = MAX(NSMinY(visible), MIN(NSMinY(frame), NSMaxY(visible) - NSHeight(frame)));
  [window setFrame:frame display:NO];
}

- (void)takeTab {
  if (!_tab || _tab.closed) return [_coreWindow close];
  _adopting = YES;
  const ArdiaCoreAdoption adoption = [_coreWindow adoptTab:_tab];
  _adopting = NO;
  if (adoption == ArdiaCoreAdoptionBusy) {
    __weak ABPopupWindow *weakSelf = self;
    dispatch_async(dispatch_get_main_queue(), ^{
      [weakSelf takeTab];
    });
    return;
  }
  if (adoption == ArdiaCoreAdoptionRefused) return [_coreWindow close];
  [self showTab];
}

- (void)showTab {
  if (!_tab || _tab.closed) return [_coreWindow close];
  if (ArdiaCoreProfile *profile = _tab.profile) _coreWindow.activeProfile = profile;
  NSView *page = _tab.view, *host = _coreWindow.hostView;
  [page removeFromSuperview];
  const NSRect bounds = host.bounds;
  const CGFloat pageHeight = MAX(NSHeight(bounds) - kPopupOriginStripHeight, 0);
  const BOOL flipped = host.isFlipped;
  page.frame = NSMakeRect(0, flipped ? kPopupOriginStripHeight : 0, NSWidth(bounds), pageHeight);
  page.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
  [_tab noteInShownSlot];
  [host addSubview:page];
  _strip = [[ABPopupOriginStrip alloc] initWithFrame:NSMakeRect(0, flipped ? 0 : pageHeight, NSWidth(bounds), kPopupOriginStripHeight)];
  _strip.autoresizingMask = NSViewWidthSizable | (flipped ? NSViewMaxYMargin : NSViewMinYMargin);
  [host addSubview:_strip positioned:NSWindowAbove relativeTo:page];
  [self updateTitle];
  [self updateOrigin];
  _shown = YES;
  NSArray<NSDictionary *> *early = [[UnclaimedExternalAsks() objectForKey:_tab] copy];
  [UnclaimedExternalAsks() removeObjectForKey:_tab];
  NSWindow *window = _coreWindow.window;
  NSWindow *parent = _home.window;
  if (parent && ((parent.styleMask & NSWindowStyleMaskFullScreen) || _home.actedFullScreen))
    window.collectionBehavior = (window.collectionBehavior & ~NSWindowCollectionBehaviorFullScreenPrimary) | NSWindowCollectionBehaviorFullScreenAuxiliary;
  NSWindow *opener = _opener.view.window ?: parent;
  ardia_host::PreparePagePopup(window, opener);
  if (ardia_host::Background() || _showInactive) {
    [_coreWindow showInactive];
    if (opener.visible && opener.level >= NSFloatingWindowLevel)
      [window orderWindow:NSWindowAbove relativeTo:opener.windowNumber];
  } else {
    [window makeKeyAndOrderFront:nil];
  }
  [_tab focus];
  for (NSDictionary *request in early) [self askExternalApp:request];
}

- (void)updateTitle {
  NSString *url = _tab.url ?: @"", *title = _tab.title;
  _coreWindow.window.title = title.length && ![title isEqualToString:url] ? title : PopupOriginText(url);
}

- (void)updateOrigin {
  id level = _tab.securityInfo[@"level"];
  [_strip showURL:_tab.url ?: @"" security:[level isKindOfClass:NSString.class] ? level : nil];
}

- (void)windowWillClose {
  [self dismissExternalAsks];
  if (_closeObserver) [NSNotificationCenter.defaultCenter removeObserver:_closeObserver];
  _closeObserver = nil;
  __weak NSWindow *parent = _home.window;
  __weak ArdiaCoreTab *opener = _opener;
  if (_shown) {
    dispatch_async(dispatch_get_main_queue(), ^{
      ArdiaCoreTab *back = opener;
      NSWindow *home = parent;
      if (back && !back.closed && home.visible && (home.isKeyWindow || ardia_host::Background()) && back.view.window == home) [back focus];
    });
  }
  ABPopupWindow *me = self;
  dispatch_async(dispatch_get_main_queue(), ^{
    [PopupWindows() removeObject:me];
  });
}

- (void)window:(ArdiaCoreWindow *)window showRequestedActive:(BOOL)active {
  if (!_shown) _showInactive = !active;
}

- (void)window:(ArdiaCoreWindow *)window didInsertTab:(ArdiaCoreTab *)tab opener:(ArdiaCoreTab *)opener disposition:(NSString *)disposition {
  if (_adopting || tab == _tab) return;
  ArdiaCoreWindow *home = _home;
  if ([disposition isEqualToString:@"popup"] && [ABPopupWindow openTab:tab home:home ?: _coreWindow opener:opener ?: _tab]) {
    if (home) [WindowDelegate() window:home didInsertTab:tab opener:opener ?: _tab disposition:@"popup_window"];
    return;
  }
  if (!home || [home adoptTab:tab] != ArdiaCoreAdoptionAdopted) return [tab closeNow];
  [WindowDelegate() window:home didInsertTab:tab opener:_tab disposition:disposition ?: @"foreground_tab"];
}

- (void)window:(ArdiaCoreWindow *)window didRemoveTab:(ArdiaCoreTab *)tab {
  if (tab != _tab) return;
  __weak ArdiaCoreWindow *coreWindow = _coreWindow;
  dispatch_async(dispatch_get_main_queue(), ^{
    [coreWindow close];
  });
}

- (BOOL)window:(ArdiaCoreWindow *)window preHandleKeyEvent:(NSEvent *)event {
  const NSEventModifierFlags chord = event.modifierFlags & (NSEventModifierFlagCommand | NSEventModifierFlagControl | NSEventModifierFlagOption | NSEventModifierFlagShift);
  if (event.type == NSEventTypeKeyDown && chord == NSEventModifierFlagCommand && [event.charactersIgnoringModifiers isEqualToString:@"w"]) {
    [_coreWindow close];
    return YES;
  }
  return NO;
}

@end

@implementation ABScrollObserver

- (void)pageView:(NSView *)view ackedScroll:(ArdiaCorePageScrollAck)ack consumed:(BOOL)consumed {
  NSView *tabView = TabViewAround(view);
  Emit(@{@"event" : @"scrollAck", @"view" : @((uint64_t)(uintptr_t)(__bridge void *)tabView), @"ack" : @((int)ack), @"consumed" : @(consumed)});
}

- (void)pageView:(NSView *)view overscrolledAllowingHorizontal:(BOOL)allowed {
  NSView *tabView = TabViewAround(view);
  Emit(@{@"event" : @"overscroll", @"view" : @((uint64_t)(uintptr_t)(__bridge void *)tabView), @"allowed" : @(allowed)});
}

@end

namespace {

void ShowWindowInactive(ArdiaCoreWindow *window);

template <typename Body>
ArdiaBridgeStatus Guarded(Body body) {
  if (!NSThread.isMainThread) return ARDIA_BRIDGE_WRONG_THREAD;
  @autoreleasepool {
    @try {
      return body();
    } @catch (NSException *exception) {
      if ([exception.name isEqualToString:kUnknownProfile]) {
        NSLog(@"[ardia-engine] unknown profile: %@", exception.reason);
        return ARDIA_BRIDGE_UNKNOWN_PROFILE;
      }
      if ([exception.name isEqualToString:kBadArgument]) {
        NSLog(@"[ardia-engine] bad argument: %@", exception.reason);
        return ARDIA_BRIDGE_BAD_ARGUMENT;
      }
      if ([exception.name isEqualToString:kUnsupported]) {
        NSLog(@"[ardia-engine] unsupported: %@", exception.reason);
        return ARDIA_BRIDGE_UNSUPPORTED;
      }
      NSLog(@"[ardia-engine] %@: %@", exception.name, exception.reason);
      return ARDIA_BRIDGE_FAILED;
    }
  }
}

typedef id (^EngineOp)(ArdiaCoreEngine *engine, NSDictionary *args);
typedef id (^ProfileOp)(ArdiaCoreEngine *engine, ArdiaCoreProfile *profile, NSDictionary *args);
typedef id (^WindowOp)(ArdiaCoreWindow *window, NSDictionary *args);
typedef id (^TabOp)(ArdiaCoreTab *tab, NSDictionary *args);

NSArray<NSNumber *> *SleepIfUnused(ArdiaCoreTab *tab, NSTimeInterval seconds) {
  if (!tab || tab.closed || tab.discarded) return @[ @-1 ];
  SEL unused = NSSelectorFromString(@"sleepIfUnusedFor:");
  NSArray<NSNumber *> *kept = [tab respondsToSelector:unused]
                                  ? ((NSArray<NSNumber *> * (*)(id, SEL, NSTimeInterval))objc_msgSend)(tab, unused, seconds)
                                  : [tab sleepIfHiddenFor:seconds];
  return kept ?: @[];
}

BOOL WakeIfSleeping(ArdiaCoreTab *tab) {
  if (!tab || tab.closed || !tab.discarded) return NO;
  [tab loadIfNeeded];
  return YES;
}

NSInteger TabIndexAt(NSView *content, NSPoint inWindow, NSArray<ArdiaCoreTab *> *tabs) {
  if (!content) return -1;
  NSView *frame = content.superview;
  NSView *hit = [content hitTest:frame ? [frame convertPoint:inWindow fromView:nil] : inWindow];
  if (!hit) return -1;
  NSMapTable<NSView *, NSNumber *> *pages = [NSMapTable strongToStrongObjectsMapTable];
  [tabs enumerateObjectsUsingBlock:^(ArdiaCoreTab *tab, NSUInteger index, BOOL *) {
    NSView *page = tab.closed ? nil : tab.view;
    if (page) [pages setObject:@(index) forKey:page];
  }];
  for (NSView *view = hit; view; view = view.superview)
    if (NSNumber *index = [pages objectForKey:view]) return index.integerValue;
  return -1;
}

BOOL SleepsUnusedNatively(Class tabClass) {
  return [tabClass instancesRespondToSelector:NSSelectorFromString(@"sleepIfUnusedFor:")];
}

NSDictionary<NSString *, EngineOp> *EngineOps() {
  static NSDictionary *ops;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    Class E = EngineClass();
#define ENGINE_VOID(CALL) \
  ^id(ArdiaCoreEngine *engine __attribute__((unused)), \
      NSDictionary *a __attribute__((unused))) { CALL; return nil; }
#define ENGINE_BOOL(CALL) \
  ^id(ArdiaCoreEngine *engine __attribute__((unused)), \
      NSDictionary *a __attribute__((unused))) { return @(CALL); }
    ops = @{
      @"chromiumVersion" : ^id(ArdiaCoreEngine *engine, NSDictionary *) { return engine.chromiumVersion ?: @""; },
      @"keepAliveState" : ^id(ArdiaCoreEngine *engine, NSDictionary *) { return engine.keepAliveState ?: @""; },
      @"pictureInPictureCloses" : ^id(ArdiaCoreEngine *engine, NSDictionary *) { return engine.pictureInPictureCloses ?: @""; },
      @"videoUpscalingState" : ^id(ArdiaCoreEngine *, NSDictionary *) { return [E videoUpscalingState] ?: @{}; },
      @"desktopCaptureAudio" : ^id(ArdiaCoreEngine *, NSDictionary *) { return [E desktopCaptureAudio] ?: @{}; },
      @"pagesPickDisplayMedia" : ENGINE_BOOL([E pagesPickDisplayMedia]),
      @"nativeDisplayPicker" : ^id(ArdiaCoreEngine *, NSDictionary *) {
        return [E respondsToSelector:@selector(nativeDisplayPicker)] ? @([E nativeDisplayPicker]) : @NO;
      },
      @"isTracing" : ENGINE_BOOL([E isTracing]),
      @"holdTabsForCli" : ^id(ArdiaCoreEngine *, NSDictionary *a) {
        NSMutableArray<ArdiaCoreTab *> *tabs = [NSMutableArray array];
        NSMutableArray<NSNumber *> *until = [NSMutableArray array];
        NSMutableArray<NSNumber *> *live = [NSMutableArray array];
        NSMutableArray<NSNumber *> *idents = [NSMutableArray array];
        for (id hold in List(a, @"holds")) {
          if (![hold isKindOfClass:NSDictionary.class]) Bad(@"holds must be objects");
          const uint64_t ident = Ident(hold, @"tab");
          const double ends = OptNum(hold, @"until", NAN);
          if (!ident || !std::isfinite(ends)) Bad(@"a hold needs a tab and an end time");
          ArdiaCoreTab *tab = TabFor(ident);
          if (!tab || tab.closed) continue;
          [tabs addObject:tab];
          [until addObject:@(ends)];
          [live addObject:@(Flag(hold, @"live"))];
          [idents addObject:@(ident)];
        }
        NSMutableIndexSet *marked = [NSMutableIndexSet indexSet];
        const NSInteger kept = [E holdTabsForCli:tabs until:until live:live marked:marked];
        return @{@"kept" : @(kept), @"marked" : [idents objectsAtIndexes:marked]};
      },
      @"testExternalLaunches" : ^id(ArdiaCoreEngine *, NSDictionary *) { return [E testExternalLaunches] ?: @[]; },
      @"testChooserEvents" : ^id(ArdiaCoreEngine *, NSDictionary *) { return [E testChooserEvents] ?: @[]; },
      @"quit" : ENGINE_VOID([engine quit]),
      @"defaultProfile" : ^id(ArdiaCoreEngine *engine, NSDictionary *) { return @(HeldProfileIdent(engine.defaultProfile)); },
      @"resolvePermission" : ENGINE_VOID(
          [E resolvePermission:Str(a, @"requestId") result:Str(a, @"result") remember:Flag(a, @"remember")]),
      @"resolveExtensionInstall" : ENGINE_VOID(
          [E resolveExtensionInstallPrompt:Str(a, @"requestId") accepted:Flag(a, @"accepted")]),
      @"resolveExternalApp" : ^id(ArdiaCoreEngine *, NSDictionary *a) {
        NSString *requestId = Str(a, @"requestId");
        ForgetUnclaimedExternalAsk(requestId);
        [E resolveExternalApp:requestId open:Flag(a, @"open") remember:Flag(a, @"remember")];
        return nil;
      },
      @"selectDevice" : ENGINE_VOID([E selectDevice:Int(a, @"chooserId") index:Int(a, @"index")]),
      @"deviceChooserAction" : ^id(ArdiaCoreEngine *, NSDictionary *a) {
        NSString *action = Str(a, @"action");
        const int chooser = Int(a, @"chooserId");
        if ([action isEqualToString:@"cancel"]) [E cancelDeviceChooser:chooser];
        else if ([action isEqualToString:@"refresh"]) [E refreshDeviceChooser:chooser];
        else if ([action isEqualToString:@"settings"]) [E openDeviceChooserSettings:chooser];
        else Bad(@"unknown device chooser action");
        return nil;
      },
      @"startCasting" : ENGINE_VOID([E startCasting:Int(a, @"dialogId") sink:Str(a, @"sinkId") mode:Int(a, @"mode")]),
      @"stopCasting" : ENGINE_VOID([E stopCasting:Int(a, @"dialogId") route:Str(a, @"routeId")]),
      @"closeCastDialog" : ENGINE_VOID([E closeCastDialog:Int(a, @"dialogId")]),
      @"terminateCastRoute" : ENGINE_VOID([E terminateCastRoute:Str(a, @"routeId")]),
      @"allowDesktopCapture" : ENGINE_VOID(
          [E allowDesktopCapture:Str(a, @"sourceId") tab:NeedTab(a, @"tab") frame:OptStr(a, @"frame")
                                    origin:OptStr(a, @"origin") audio:OptStr(a, @"audio")]),
      @"closeNativeDisplaySource" : ^id(ArdiaCoreEngine *, NSDictionary *a) {
        if ([E respondsToSelector:@selector(closeNativeDisplaySource:)]) {
          [E closeNativeDisplaySource:Str(a, @"sourceId")];
        }
        return nil;
      },
      @"setPagesPickDisplayMedia" : ENGINE_VOID([E setPagesPickDisplayMedia:Flag(a, @"enabled")]),
      @"setAutoPictureInPicture" : ENGINE_VOID(ardia_pip::NoteAutoPictureInPicture(Flag(a, @"enabled"));
                                               [E setAutoPictureInPicture:Flag(a, @"enabled")]),
      @"setPictureInPictureClosePausesVideo" : ENGINE_VOID([E setPictureInPictureClosePausesVideo:Flag(a, @"pauses")]),
      @"setPictureInPictureGlass" : ^id(ArdiaCoreEngine *, NSDictionary *a) {
        if ([E respondsToSelector:@selector(setPictureInPictureGlass:)]) {
          [E setPictureInPictureGlass:Flag(a, @"glass")];
        }
        return nil;
      },
      @"setPipCaptionStyle" : ENGINE_VOID(ardia_pip::SetCaptionPreferences(a)),
      @"setVideoUpscaling" : ENGINE_VOID([E setVideoUpscaling:Flag(a, @"enabled")]),
      @"setVideoUpscalingTestConditions" : ^id(ArdiaCoreEngine *, NSDictionary *a) {
        NSMutableDictionary<NSString *, NSNumber *> *conditions = [NSMutableDictionary dictionary];
        id given = a[@"conditions"];
        if ([given isKindOfClass:NSDictionary.class])
          [(NSDictionary *)given enumerateKeysAndObjectsUsingBlock:^(id key, id value, BOOL *) {
            if ([key isKindOfClass:NSString.class] && [value isKindOfClass:NSNumber.class]) conditions[key] = value;
          }];
        [E setVideoUpscalingTestConditions:conditions];
        return nil;
      },
      @"reservedShortcutsChanged" : ENGINE_VOID([E reservedShortcutsChanged]),
      @"answerTerminate" : ^id(ArdiaCoreEngine *, NSDictionary *a) {
        id quitVal = a[@"quit"];
        if (![quitVal isKindOfClass:NSNumber.class] ||
            CFGetTypeID((__bridge CFTypeRef)quitVal) != CFBooleanGetTypeID())
          Bad(@"quit must be a boolean");
        uint64_t asked = 0;
        if (!ParseTerminateAttempt(a, &asked)) return @NO;
        return @(AnswerTerminate([quitVal boolValue], asked));
      },
      @"resolveCloseWithDownloads" : ^id(ArdiaCoreEngine *, NSDictionary *a) {
        NSNumber *request = @(Ident(a, @"request"));
        void (^confirm)(BOOL) = DownloadConfirms()[request];
        [DownloadConfirms() removeObjectForKey:request];
        if (confirm) confirm(Flag(a, @"closeAnyway"));
        return @(confirm != nil);
      },
    };
#undef ENGINE_VOID
#undef ENGINE_BOOL
  });
  return ops;
}

NSArray<ArdiaCoreTab *> *TabsNamed(NSArray *identifiers) {
  NSMutableArray<ArdiaCoreTab *> *tabs = [NSMutableArray array];
  for (id ident in identifiers) {
    int64_t whole = 0;
    if (!IntegerValue(ident, 1, INT64_MAX, &whole)) Bad(@"tabs must be tab ids");
    if (ArdiaCoreTab *tab = TabFor((uint64_t)whole)) [tabs addObject:tab];
  }
  return tabs;
}

NSDictionary *ProfileInfo(ArdiaCoreProfile *profile) {
  return @{
    @"name" : profile.name ?: @"",
    @"path" : profile.path ?: @"",
    @"offTheRecord" : @(profile.offTheRecord),
    @"destroyed" : @(profile.destroyed),
    @"passwordsOffered" : @(profile.passwordsOffered),
    @"addressesAutofilled" : @(profile.addressesAutofilled),
    @"cardsAutofilled" : @(profile.cardsAutofilled),
    @"preloadPages" : @(profile.preloadPages),
  };
}

NSDictionary<NSString *, ProfileOp> *ProfileOps() {
  static NSDictionary *ops;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
#define PROFILE_VOID(CALL) \
  ^id(ArdiaCoreEngine *engine __attribute__((unused)), \
      ArdiaCoreProfile *profile __attribute__((unused)), \
      NSDictionary *a __attribute__((unused))) { CALL; return nil; }
    ops = @{
      @"info" : ^id(ArdiaCoreEngine *, ArdiaCoreProfile *profile, NSDictionary *) { return ProfileInfo(profile); },
      @"release" : ^id(ArdiaCoreEngine *engine, ArdiaCoreProfile *profile, NSDictionary *) {
        const uint64_t ident = ProfileIdent(profile);
        [engine releaseProfile:profile];
        [Profiles() drop:ident];
        return nil;
      },
      @"setFlag" : ^id(ArdiaCoreEngine *, ArdiaCoreProfile *profile, NSDictionary *a) {
        NSString *flag = Str(a, @"flag");
        const BOOL on = Flag(a, @"on");
        if ([flag isEqualToString:@"passwordsOffered"]) profile.passwordsOffered = on;
        else if ([flag isEqualToString:@"addressesAutofilled"]) profile.addressesAutofilled = on;
        else if ([flag isEqualToString:@"cardsAutofilled"]) profile.cardsAutofilled = on;
        else if ([flag isEqualToString:@"preloadPages"]) profile.preloadPages = on;
        else Bad(@"unknown profile flag");
        return nil;
      },
      @"loadComponentExtension" : ^id(ArdiaCoreEngine *, ArdiaCoreProfile *profile, NSDictionary *a) {
        return [profile loadComponentExtension:Str(a, @"path")];
      },
      @"warmSpareRenderer" : PROFILE_VOID([profile warmSpareRenderer]),
      @"holdNavigationsUntilRulesetsOf" : PROFILE_VOID([profile holdNavigationsUntilRulesetsOf:Str(a, @"extensionId")]),
      @"releaseNavigationHold" : PROFILE_VOID([profile releaseNavigationHold:Str(a, @"reason")]),
      @"releaseNavigationHoldReady" : PROFILE_VOID([profile releaseNavigationHoldReady]),
      @"watchCastRoutes" : PROFILE_VOID([profile watchCastRoutes]),
      @"sleepIdleProfile" : ^id(ArdiaCoreEngine *engine, ArdiaCoreProfile *profile, NSDictionary *a) {
        return [engine sleepIdleProfile:profile hostedTabs:TabsNamed(List(a, @"tabs"))];
      },
      @"unloadIdleProfile" : ^id(ArdiaCoreEngine *engine, ArdiaCoreProfile *profile, NSDictionary *) {
        return [engine unloadIdleProfile:profile] ?: @"";
      },
    };
#undef PROFILE_VOID
  });
  return ops;
}

NSDictionary *RectDict(NSRect rect) {
  return @{@"x" : @(rect.origin.x), @"y" : @(rect.origin.y), @"width" : @(rect.size.width), @"height" : @(rect.size.height)};
}

NSDictionary *WindowInfo(ArdiaCoreWindow *window) {
  NSWindow *ns = window.window;
  return @{
    @"frame" : RectDict(ns ? ns.frame : NSZeroRect),
    @"activeProfile" : window.activeProfile ? @(ProfileIdent(window.activeProfile)) : NSNull.null,
    @"actedFullScreen" : @(window.actedFullScreen),
    @"internal" : @(window.internal),
    @"automation" : @(window.automation),
    @"visible" : @(ns.isVisible),
    @"windowNumber" : @(ns.windowNumber),
  };
}

NSDictionary<NSString *, WindowOp> *WindowOps() {
  static NSDictionary *ops;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
#define WINDOW_VOID(CALL) \
  ^id(ArdiaCoreWindow *window __attribute__((unused)), \
      NSDictionary *a __attribute__((unused))) { CALL; return nil; }
    ops = @{
      @"info" : ^id(ArdiaCoreWindow *window, NSDictionary *) { return WindowInfo(window); },
      @"activateTab" : WINDOW_VOID([window activateTab:NeedTab(a, @"tab")]),
      @"placeTab" : WINDOW_VOID([window placeTab:NeedTab(a, @"tab") index:Int(a, @"index") pinned:Flag(a, @"pinned")]),
      @"setActiveProfile" : WINDOW_VOID(window.activeProfile = Absent(a, @"profile") ? nil : NeedProfile(a, @"profile")),
      @"prepareProfile" : WINDOW_VOID([window prepareProfile:NeedProfile(a, @"profile")]),
      @"showInactive" : WINDOW_VOID(ShowWindowInactive(window)),
      @"setActedFullScreen" : WINDOW_VOID(window.actedFullScreen = Flag(a, @"on")),
      @"setInternal" : WINDOW_VOID(window.internal = Flag(a, @"on")),
      @"setAutomation" : WINDOW_VOID(window.automation = Flag(a, @"on")),
      @"close" : WINDOW_VOID([window close]),
      @"openTab" : ^id(ArdiaCoreWindow *window, NSDictionary *a) {
        NSString *container = ContainerOf(a);
        if (!container) {
          return @(TabIdent([window openTab:Str(a, @"url") profile:NeedProfile(a, @"profile") foreground:Flag(a, @"foreground")]));
        }
        NeedContainers(window, @selector(openTab:profile:foreground:container:));
        return @(TabIdent([window openTab:Str(a, @"url") profile:NeedProfile(a, @"profile") foreground:Flag(a, @"foreground") container:container]));
      },
      @"openExtensionView" : ^id(ArdiaCoreWindow *window, NSDictionary *a) {
        ArdiaCoreTab *tab = [window openExtensionView:Str(a, @"url") profile:NeedProfile(a, @"profile") kind:Str(a, @"kind")];
        return tab ? @(TabIdent(tab)) : nil;
      },
      @"restoreTab" : ^id(ArdiaCoreWindow *window, NSDictionary *a) {
        NSString *container = ContainerOf(a);
        if (container) NeedContainers(window, @selector(restoreTab:profile:foreground:container:));
        ArdiaCoreTab *tab = container
            ? [window restoreTab:OptStr(a, @"state") profile:NeedProfile(a, @"profile") foreground:Flag(a, @"foreground") container:container]
            : [window restoreTab:OptStr(a, @"state") profile:NeedProfile(a, @"profile") foreground:Flag(a, @"foreground")];
        return tab ? @(TabIdent(tab)) : nil;
      },
      @"duplicateTab" : ^id(ArdiaCoreWindow *window, NSDictionary *a) {
        NSString *container = ContainerOf(a);
        if (container) NeedContainers(window, @selector(duplicateTab:profile:foreground:container:));
        ArdiaCoreTab *tab = container
            ? [window duplicateTab:NeedTab(a, @"source") profile:NeedProfile(a, @"profile") foreground:Flag(a, @"foreground") container:container]
            : [window duplicateTab:NeedTab(a, @"source") profile:NeedProfile(a, @"profile") foreground:Flag(a, @"foreground")];
        return tab ? @(TabIdent(tab)) : nil;
      },
      @"adoptTab" : ^id(ArdiaCoreWindow *window, NSDictionary *a) { return @((NSInteger)[window adoptTab:NeedTab(a, @"tab")]); },
      @"canAdoptTab" : ^id(ArdiaCoreWindow *window, NSDictionary *a) { return @((NSInteger)[window canAdoptTab:NeedTab(a, @"tab")]); },
      @"tabsForProfile" : ^id(ArdiaCoreWindow *window, NSDictionary *a) {
        NSMutableArray *ids = [NSMutableArray array];
        for (ArdiaCoreTab *tab in [window tabsForProfile:NeedProfile(a, @"profile")]) [ids addObject:@(TabIdent(tab))];
        return ids;
      },
      @"chromeWindowId" : ^id(ArdiaCoreWindow *window, NSDictionary *a) {
        return @([window chromeWindowIdForProfile:NeedProfile(a, @"profile")]);
      },
      @"executeChromeCommand" : ^id(ArdiaCoreWindow *window, NSDictionary *a) {
        return @([window executeChromeCommand:Int(a, @"command") profile:NeedProfile(a, @"profile")]);
      },
    };
#undef WINDOW_VOID
  });
  return ops;
}

static NSString *CommittedURL(ArdiaCoreTab *tab) {
  for (NSDictionary *entry in tab.navigationEntries) {
    if ([entry[@"committed"] boolValue]) {
      NSString *url = entry[@"url"];
      return [url isKindOfClass:NSString.class] ? url : @"";
    }
  }
  return @"";
}

NSDictionary *TabInfo(ArdiaCoreTab *tab) {
  const NSSize preferred = tab.preferredSize;
  return @{
    @"tabId" : @(tab.tabId),
    @"browserId" : @(tab.browserId),
    @"profile" : tab.profile ? @(ProfileIdent(tab.profile)) : NSNull.null,
    @"url" : tab.url ?: @"",
    @"title" : tab.title ?: @"",
    @"loading" : @(tab.loading),
    @"progress" : @(tab.progress),
    @"canGoBack" : @(tab.canGoBack),
    @"canGoForward" : @(tab.canGoForward),
    @"closed" : @(tab.closed),
    @"audible" : @(tab.audible),
    @"muted" : @(tab.muted),
    @"discarded" : @(tab.discarded),
    @"discardReason" : tab.discardReason ?: NSNull.null,
    @"frozen" : @(tab.frozen),
    @"temporary" : @(tab.temporary),
    @"faviconUrl" : tab.faviconURL ?: NSNull.null,
    @"themeColor" : tab.themeColor ?: NSNull.null,
    @"committedUrl" : CommittedURL(tab),
    @"committedOrigin" : tab.committedOrigin ?: NSNull.null,
    @"documentOrigin" : tab.documentOrigin ?: NSNull.null,
    @"committedHttpStatus" : @(tab.committedHTTPStatus),
    @"committedDocumentCount" : @(tab.committedDocumentCount),
    @"initialDocumentAccessed" : @(tab.initialDocumentAccessed),
    @"committedInitial" : @(tab.committedInitial),
    @"asksBeforeLeaving" : @(tab.asksBeforeLeaving),
    @"zoomFactor" : @(tab.zoomFactor),
    @"pinchScale" : @(tab.pinchScale),
    @"preferredSize" : @{@"width" : @(preferred.width), @"height" : @(preferred.height)},
    @"mediaCaptureSourceId" : tab.mediaCaptureSourceId ?: NSNull.null,
    @"hasDevTools" : @(tab.devToolsView != nil),
    @"fullscreen" : objc_getAssociatedObject(tab, kPageFullscreenKey) ?: @NO,
  };
}

NSDictionary<NSString *, TabOp> *TabOps() {
  static NSDictionary *ops;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
#define TAB_VOID(CALL) \
  ^id(ArdiaCoreTab *tab __attribute__((unused)), \
      NSDictionary *a __attribute__((unused))) { CALL; return nil; }
#define TAB_BOOL(CALL) \
  ^id(ArdiaCoreTab *tab __attribute__((unused)), \
      NSDictionary *a __attribute__((unused))) { return @(CALL); }
    ops = @{
      @"info" : ^id(ArdiaCoreTab *tab, NSDictionary *) { return TabInfo(tab); },
      @"pageWindowDragDocumentCurrent" : ^id(ArdiaCoreTab *tab, NSDictionary *a) {
        return @([tab respondsToSelector:@selector(pageWindowDragDocumentCurrentAt:)] &&
                 [tab pageWindowDragDocumentCurrentAt:Num(a, @"press")]);
      },
      @"navigationEntries" : ^id(ArdiaCoreTab *tab, NSDictionary *) { return tab.navigationEntries ?: @[]; },
      @"securityInfo" : ^id(ArdiaCoreTab *tab, NSDictionary *) { return tab.securityInfo ?: @{}; },
      @"passwordPrompt" : ^id(ArdiaCoreTab *tab, NSDictionary *) { return tab.passwordPrompt; },
      @"autofillPrompt" : ^id(ArdiaCoreTab *tab, NSDictionary *) { return tab.autofillPrompt; },
      @"popupFeatures" : ^id(ArdiaCoreTab *tab, NSDictionary *) { return tab.popupFeatures; },
      @"loadUrl" : TAB_VOID([tab loadURL:Str(a, @"url") userInitiated:Flag(a, @"userInitiated")]),
      @"goBack" : TAB_VOID([tab goBack]),
      @"goForward" : TAB_VOID([tab goForward]),
      @"reload" : TAB_VOID([tab reload]),
      @"reloadIgnoringCache" : TAB_VOID([tab reloadIgnoringCache]),
      @"stop" : TAB_VOID([tab stop]),
      @"goToOffset" : TAB_VOID([tab goToOffset:Int(a, @"offset")]),
      @"loadIfNeeded" : TAB_VOID([tab loadIfNeeded]),
      @"focus" : TAB_VOID([tab focus]),
      @"close" : TAB_VOID([tab close]),
      @"closeNow" : TAB_VOID([tab closeNow]),
      @"find" : TAB_VOID([tab find:Str(a, @"text") forward:Flag(a, @"forward")]),
      @"stopFinding" : TAB_VOID([tab stopFinding]),
      @"setMuted" : TAB_VOID(tab.muted = Flag(a, @"muted")),
      @"setZoom" : TAB_VOID(tab.zoomFactor = Num(a, @"factor")),
      @"zoomStep" : TAB_VOID([tab zoomStep:Int(a, @"direction")]),
      @"resolveUnresponsive" : TAB_VOID([tab resolveUnresponsive:Flag(a, @"terminate")]),
      @"showDevTools" : TAB_VOID([tab showDevTools]),
      @"showDevToolsPanel" : TAB_VOID([tab showDevToolsPanel:Str(a, @"panel")]),
      @"closeDevTools" : TAB_VOID([tab closeDevTools]),
      @"executeJavaScript" : TAB_VOID([tab executeJavaScript:Str(a, @"code") frame:OptStr(a, @"frame")]),
      @"callPage" : TAB_VOID([tab callPage:Str(a, @"kind") json:Str(a, @"json")]),
      @"callFrame" : TAB_VOID([tab callFrame:Str(a, @"frame") kind:Str(a, @"kind") json:Str(a, @"json")]),
      @"grantUserActivation" : TAB_VOID([tab grantUserActivationToFrame:Str(a, @"frame")]),
      @"deliverHeldPageMessages" : TAB_VOID([tab deliverHeldPageMessages]),
      @"openPopupWindow" : ^id(ArdiaCoreTab *tab, NSDictionary *a) {
        ArdiaCoreWindow *home = [Windows() objectFor:Ident(a, @"home")];
        ArdiaCoreTab *opener = TabFor(Ident(a, @"opener"));
        return @([ABPopupWindow openTab:tab home:home opener:opener]);
      },
      @"exitPictureInPicture" : TAB_VOID([tab exitPictureInPicture]),
      @"uncoverPage" : ^id(ArdiaCoreTab *tab, NSDictionary *a) {
        const uint64_t only = [a[@"cover"] isKindOfClass:NSNumber.class] ? [a[@"cover"] unsignedLongLongValue] : 0;
        for (NSView *view in tab.view.subviews.copy)
          if ([view isKindOfClass:ACPageCover.class] && (!only || ((ACPageCover *)view).serial == only))
            [(ACPageCover *)view uncover:Flag(a, @"fade")];
        return nil;
      },
      @"exitFullscreen" : TAB_VOID([tab exitFullscreen]),
      @"exitExclusiveAccess" : TAB_VOID([tab exitExclusiveAccess]),
      @"openBlockedPopup" : TAB_VOID([tab openBlockedPopup:Str(a, @"popupId") always:Flag(a, @"always")]),
      @"resolveAutofillPrompt" : TAB_VOID(
          [tab resolveAutofillPrompt:(NSInteger)Integer(a, @"promptId", NSIntegerMin, NSIntegerMax)
                              action:Str(a, @"action")]),
      @"setPageColor" : TAB_VOID(tab.pageColor = OptStr(a, @"color")),
      @"setContentsBackgroundColor" : TAB_VOID(tab.contentsBackgroundColor = ColorFrom(a[@"color"])),
      @"noteShown" : TAB_VOID({
        BOOL shown = Flag(a, @"shown");
        ACNotePageShown(tab, shown);
        ardia_pip::NoteHostShown(tab, shown);
      }),
      @"noteInShownSlot" : TAB_VOID([tab noteInShownSlot]),
      @"setTemporary" : TAB_VOID(tab.temporary = Flag(a, @"temporary")),
      @"setTemporarySource" : TAB_VOID([tab setTemporarySource:Absent(a, @"source") ? nil : NeedTab(a, @"source")]),
      @"discard" : TAB_BOOL([tab discard]),
      @"unloadKeepingHistory" : TAB_BOOL([tab unloadKeepingHistory]),
      @"showCastDialog" : TAB_BOOL([tab showCastDialog]),
      @"showAutofillSuggestions" : TAB_BOOL([tab showAutofillSuggestions:Flag(a, @"passwords")]),
      @"stopCapture" : TAB_BOOL([tab stopCapture]),
      @"hasLiveFrame" : TAB_BOOL([tab hasLiveFrame:Str(a, @"frame")]),
      @"executeChromeCommand" : TAB_BOOL([tab executeChromeCommand:Int(a, @"command")]),
      @"shareThisTabInsteadFor" : TAB_BOOL([tab shareThisTabInsteadFor:NeedTab(a, @"capturer")]),
      @"sleepIfHidden" : ^id(ArdiaCoreTab *tab, NSDictionary *a) { return [tab sleepIfHiddenFor:Num(a, @"seconds")] ?: @[]; },
      @"sleepIfUnused" : ^id(ArdiaCoreTab *tab, NSDictionary *a) { return SleepIfUnused(tab, Num(a, @"seconds")); },
      @"wakeIfSleeping" : TAB_BOOL(WakeIfSleeping(tab)),
      @"executeExtensionAction" : ^id(ArdiaCoreTab *tab, NSDictionary *a) { return [tab executeExtensionAction:Str(a, @"extensionId")] ?: @"none"; },
      @"actionStates" : ^id(ArdiaCoreTab *tab, NSDictionary *a) { return [tab actionStatesForExtensions:Strings(a, @"ids")] ?: @{}; },
      @"sidePanelUrl" : ^id(ArdiaCoreTab *tab, NSDictionary *a) { return [tab sidePanelURLForExtension:Str(a, @"extensionId")]; },
      @"devToolsLayout" : ^id(ArdiaCoreTab *tab, NSDictionary *a) {
        NSRect devtools = NSZeroRect;
        NSRect page = NSZeroRect;
        [tab devToolsLayoutForSize:NSMakeSize(Num(a, @"width"), Num(a, @"height")) devTools:&devtools page:&page];
        return @{@"devTools" : RectDict(devtools), @"page" : RectDict(page)};
      },
    };
#undef TAB_VOID
#undef TAB_BOOL
  });
  return ops;
}

template <typename Op>
Op LookUp(NSDictionary *ops, NSDictionary *args) {
  NSString *name = OptStr(args, @"op");
  Op op = name ? ops[name] : nil;
  if (!op) Bad([NSString stringWithFormat:@"unknown operation %@", name ?: @"(none)"]);
  return op;
}

}

void ACPiPEmit(NSDictionary *event) {
  Emit(event);
}

uint64_t ACPiPTabIdent(ArdiaCoreTab *tab) {
  return TabIdent(tab);
}

namespace armed_panels {
void Install();
bool Answered(NSSavePanel *panel, NSWindow *parent, NSModalResponse *response);
}

extern "C" ArdiaBridgeStatus ardia_bridge_install(const ArdiaBridgeHost *host) {
  if (!NSThread.isMainThread) return ARDIA_BRIDGE_WRONG_THREAD;
  if (!host || host->size < sizeof(ArdiaBridgeHost) || !host->event || !host->decide || !host->new_window || !host->answer ||
      !host->release_answer || !host->complete)
    return ARDIA_BRIDGE_BAD_ARGUMENT;
  if (Hosted()) return memcmp(&gHost, host, sizeof(ArdiaBridgeHost)) == 0 ? ARDIA_BRIDGE_OK : ARDIA_BRIDGE_ALREADY_RUNNING;
  gHost = *host;
  gHostInstalled.store(true, std::memory_order_release);
  instant_sheets::Install();
  armed_panels::Install();
  return ARDIA_BRIDGE_OK;
}

extern "C" bool ardia_bridge_is_main_thread(void) {
  return NSThread.isMainThread;
}

namespace {

NSString *RealPathOf(const char *path) {
  if (!path) return nil;
  char resolved[PATH_MAX];
  return @(realpath(path, resolved) ? resolved : path);
}

}

extern "C" char *ardia_bridge_check_classes(const char *image) {
  @autoreleasepool {
    NSString *expected = RealPathOf(image);
    NSMutableArray<NSString *> *missing = [NSMutableArray array];
    NSMutableArray<NSString *> *foreign = [NSMutableArray array];
    for (NSString *name in @[ @"ArdiaCoreEngine", @"ArdiaCoreProfile", @"ArdiaCoreWindow", @"ArdiaCoreTab", @"ArdiaCorePageView" ]) {
      Class cls = NSClassFromString(name);
      if (!cls) {
        [missing addObject:name];
      } else if (expected && ![RealPathOf(class_getImageName(cls)) isEqualToString:expected]) {
        [foreign addObject:name];
      }
    }
    Class tabClass = NSClassFromString(@"ArdiaCoreTab");
    NSMutableArray<NSString *> *optional = [NSMutableArray array];
    if (tabClass && SleepsUnusedNatively(tabClass)) [optional addObject:@"sleepIfUnused"];
    return Copy(JSONText(@{@"missing" : missing, @"foreign" : foreign, @"optional" : optional}));
  }
}

extern "C" ArdiaBridgeStatus ardia_bridge_tab_object_sleep_if_unused(void *tab, double seconds, char **out_json) {
  if (!tab || !out_json) return ARDIA_BRIDGE_BAD_ARGUMENT;
  @autoreleasepool {
    SetOut(out_json, SleepIfUnused((__bridge ArdiaCoreTab *)tab, seconds));
  }
  return ARDIA_BRIDGE_OK;
}

extern "C" ArdiaBridgeStatus ardia_bridge_tab_at(void *window, double x, double y, uint64_t *out_tab) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!out_tab) return ARDIA_BRIDGE_BAD_ARGUMENT;
    *out_tab = 0;
    if (!window) return ARDIA_BRIDGE_OK;
    NSWindow *target = (__bridge NSWindow *)window;
    if (![target isKindOfClass:NSWindow.class]) return ARDIA_BRIDGE_BAD_ARGUMENT;
    NSArray<ArdiaCoreTab *> *tabs = [Tabs() liveObjects];
    const NSInteger index = TabIndexAt(target.contentView, NSMakePoint(x, y), tabs);
    if (index >= 0) *out_tab = [Tabs() knownIdFor:tabs[(NSUInteger)index]];
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_tab_object_at(void *window, double x, double y, void *const *tabs, size_t count,
                                                        int64_t *out_index) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!out_index || (count && !tabs)) return ARDIA_BRIDGE_BAD_ARGUMENT;
    *out_index = -1;
    if (!window) return ARDIA_BRIDGE_OK;
    NSWindow *target = (__bridge NSWindow *)window;
    if (![target isKindOfClass:NSWindow.class]) return ARDIA_BRIDGE_BAD_ARGUMENT;
    NSMutableArray<ArdiaCoreTab *> *objects = [NSMutableArray arrayWithCapacity:count];
    for (size_t i = 0; i < count; i++) {
      if (!tabs[i]) return ARDIA_BRIDGE_BAD_ARGUMENT;
      [objects addObject:(__bridge ArdiaCoreTab *)tabs[i]];
    }
    *out_index = TabIndexAt(target.contentView, NSMakePoint(x, y), objects);
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" bool ardia_bridge_tab_object_wake_if_sleeping(void *tab) {
  @autoreleasepool {
    return tab && WakeIfSleeping((__bridge ArdiaCoreTab *)tab);
  }
}

extern "C" bool ardia_bridge_engine_started(void) {
  return gStarted && SharedEngine() != nil;
}

extern "C" bool ardia_bridge_reports_profile_acquisition(void) {
  Class engine = EngineClass();
  return engine && [engine respondsToSelector:@selector(reportsProfileAcquisition)] &&
         [engine reportsProfileAcquisition] &&
         [ABEngineDelegate instancesRespondToSelector:@selector(engineDidAcquireProfileAtPath:)];
}

extern "C" bool ardia_bridge_supports_native_display_picker(void) {
  Class engine = EngineClass();
  return engine && [engine respondsToSelector:@selector(nativeDisplayPicker)] &&
         [engine respondsToSelector:@selector(pickNativeDisplaySource:completion:)] &&
         [engine respondsToSelector:@selector(closeNativeDisplaySource:)];
}

extern "C" void ardia_bridge_set_profile_acquired(int32_t (*acquired)(const char *user_data_dir)) {
  gProfileAcquired = acquired;
}

extern "C" void ardia_bridge_set_shutdown_will_begin(void (*shutdown_will_begin)(bool session_ending)) {
  gShutdownWillBegin = shutdown_will_begin;
}

extern "C" void ardia_bridge_set_will_shut_down(void (*will_shut_down)(bool session_ending)) {
  gWillShutDown = will_shut_down;
}

extern "C" ArdiaBridgeStatus ardia_bridge_release_confirms(bool close_anyway, uint64_t *released) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    const NSUInteger count = ReleaseConfirms(close_anyway);
    if (released) *released = count;
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_run(int32_t argc, const char *const *argv, int32_t *exit_code) {
  if (!NSThread.isMainThread) return ARDIA_BRIDGE_WRONG_THREAD;
  if (!Hosted()) return ARDIA_BRIDGE_NO_HOST;
  if (argc < 1 || !argv) return ARDIA_BRIDGE_BAD_ARGUMENT;
  Class engine = EngineClass();
  if (!engine) return ARDIA_BRIDGE_NOT_LOADED;
  if (gRunning) return ARDIA_BRIDGE_ALREADY_RUNNING;
  Method checker = guard::DisabledOcclusionChecker(argc, argv);
  IMP original = checker ? method_setImplementation(checker, reinterpret_cast<IMP>(guard::NoOcclusionChecker)) : nullptr;
  gRunning = true;
  @try {
    const int code = [engine runWithArgc:argc argv:(const char **)argv delegate:EngineDelegate()];
    if (exit_code) *exit_code = code;
  } @catch (NSException *exception) {
    NSLog(@"[ardia-engine] the engine threw at run: %@", exception.reason);
    gRunning = false;
    gStarted = false;
    return ARDIA_BRIDGE_FAILED;
  } @finally {
    if (original) method_setImplementation(checker, original);
  }
  gRunning = false;
  gStarted = false;
  return ARDIA_BRIDGE_OK;
}

extern "C" ArdiaBridgeStatus ardia_bridge_engine_call(const char *json, char **out_json) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSDictionary *args = Parse(json);
    NSString *op = OptStr(args, @"op");
    if ([op isEqualToString:@"setPageScript"]) {
      gPageScript = [OptStr(args, @"script") copy];
      gPageScriptPending = true;
      if (gStarted) ApplyPageScript();
      SetOut(out_json, nil);
      return ARDIA_BRIDGE_OK;
    }
    if (!EngineClass()) return ARDIA_BRIDGE_NOT_LOADED;
    ArdiaCoreEngine *engine = SharedEngine();
    if (!gStarted || !engine) return ARDIA_BRIDGE_NOT_STARTED;
    SetOut(out_json, LookUp<EngineOp>(EngineOps(), args)(engine, args));
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_engine_async(const char *json, uint64_t request) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSDictionary *args = Parse(json);
    NSString *op = OptStr(args, @"op");
    if (!EngineClass()) return ARDIA_BRIDGE_NOT_LOADED;
    ArdiaCoreEngine *engine = SharedEngine();
    if (!gStarted || !engine) return ARDIA_BRIDGE_NOT_STARTED;
    ABCompletion *done = [[ABCompletion alloc] initWithRequest:request];
    if ([op isEqualToString:@"loadProfile"]) {
      [engine loadProfile:Str(args, @"directory")
               completion:^(ArdiaCoreProfile *profile) {
                 if (profile) [done finish:@{@"profile" : @(HeldProfileIdent(profile))}];
                 else [done fail:@"the profile didn't load"];
               }];
    } else if ([op isEqualToString:@"beginTracing"]) {
      [EngineClass() beginTracing:^(BOOL started) { [done finish:@{@"started" : @(started)}]; }];
    } else if ([op isEqualToString:@"pickNativeDisplaySource"]) {
      Class engineClass = EngineClass();
      if ([engineClass respondsToSelector:@selector(pickNativeDisplaySource:completion:)]) {
        [engineClass pickNativeDisplaySource:Flag(args, @"window")
                                  completion:^(NSString *source) { [done finish:@{@"source" : source ?: NSNull.null}]; }];
      } else {
        [done finish:@{@"source" : NSNull.null}];
      }
    } else if ([op isEqualToString:@"endTracing"]) {
      [EngineClass() endTracing:Flag(args, @"keep")
                     completion:^(NSString *path) { [done finish:@{@"path" : path ?: NSNull.null}]; }];
    } else {
      Bad(@"unknown engine request");
    }
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_profile_call(uint64_t profileId, const char *json, char **out_json) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSDictionary *args = Parse(json);
    ArdiaCoreEngine *engine = SharedEngine();
    if (!gStarted || !engine) return ARDIA_BRIDGE_NOT_STARTED;
    ArdiaCoreProfile *profile = ProfileFor(profileId);
    if (!profile) return ARDIA_BRIDGE_UNKNOWN_PROFILE;
    SetOut(out_json, LookUp<ProfileOp>(ProfileOps(), args)(engine, profile, args));
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_profile_async(uint64_t profileId, const char *json, uint64_t request) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSDictionary *args = Parse(json);
    NSString *op = OptStr(args, @"op");
    ArdiaCoreEngine *engine = SharedEngine();
    if (!gStarted || !engine) return ARDIA_BRIDGE_NOT_STARTED;
    ArdiaCoreProfile *profile = ProfileFor(profileId);
    if (!profile) return ARDIA_BRIDGE_UNKNOWN_PROFILE;
    if ([op isEqualToString:@"container_clear"] || [op isEqualToString:@"container_delete"]) {
      NeedContainers(profile, @selector(deleteContainer:completion:));
    }
    ABCompletion *done = [[ABCompletion alloc] initWithRequest:request];
    if ([op isEqualToString:@"offTheRecord"]) {
      [engine offTheRecordProfileFor:profile
                          completion:^(ArdiaCoreProfile *offTheRecord, NSString *error) {
                            if (offTheRecord) [done finish:@{@"profile" : @(HeldProfileIdent(offTheRecord))}];
                            else [done fail:error ?: @"the private profile didn't open"];
                          }];
    } else if ([op isEqualToString:@"delete"]) {
      [engine deleteProfile:profile
                 completion:^(BOOL deleted) {
                   if (deleted) [Profiles() drop:profileId];
                   [done finish:@{@"deleted" : @(deleted)}];
                 }];
    } else if ([op isEqualToString:@"clearBrowsingData"]) {
      id since = args[@"sinceMs"];
      NSDate *date = [since isKindOfClass:NSNumber.class] ? [NSDate dateWithTimeIntervalSince1970:[since doubleValue] / 1000] : nil;
      [profile clearBrowsingData:Strings(args, @"types")
                           since:date
                      completion:^{ [done finish:@{}]; }];
    } else if ([op isEqualToString:@"container_clear"]) {
      [profile clearContainer:Str(args, @"container")
                        types:Strings(args, @"types")
                      sinceMs:OptNum(args, @"since", 0)
                      untilMs:OptNum(args, @"until", 0)
                       origin:OptStr(args, @"origin")
                   completion:^(BOOL cleared) {
                     if (cleared) [done finish:@{@"ok" : @YES}];
                     else [done fail:@"container data could not be cleared"];
                   }];
    } else if ([op isEqualToString:@"container_delete"]) {
      [profile deleteContainer:Str(args, @"container")
                    completion:^(BOOL deleted) {
                      if (deleted) [done finish:@{@"ok" : @YES}];
                      else [done fail:@"container data could not be removed"];
                    }];
    } else if ([op isEqualToString:@"fetchIcon"]) {
      const int64_t maxBytes = Integer(args, @"maxBytes", 0, 1LL << 40);
      [profile fetchIcon:Str(args, @"url")
                maxBytes:(NSUInteger)maxBytes
              completion:^(NSData *body) { [done finishBytes:body]; }];
    } else {
      Bad(@"unknown profile request");
    }
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_window_create(double x, double y, double width, double height, uint64_t *out_window) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!std::isfinite(x) || !std::isfinite(y) || !std::isfinite(width) || !std::isfinite(height) || width < 0 || height < 0)
      return ARDIA_BRIDGE_BAD_ARGUMENT;
    if (!WindowClass()) return ARDIA_BRIDGE_NOT_LOADED;
    if (!gStarted || !SharedEngine()) return ARDIA_BRIDGE_NOT_STARTED;
    ArdiaCoreWindow *window = MakeWindow(NSMakeRect(x, y, width, height));
    if (!window) return ARDIA_BRIDGE_FAILED;
    if (out_window) *out_window = WindowIdent(window);
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_window_call(uint64_t windowId, const char *json, char **out_json) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!gStarted) return ARDIA_BRIDGE_NOT_STARTED;
    NSDictionary *args = Parse(json);
    ArdiaCoreWindow *window = [Windows() objectFor:windowId];
    if (!window || !window.window) return ARDIA_BRIDGE_UNKNOWN_WINDOW;
    SetOut(out_json, LookUp<WindowOp>(WindowOps(), args)(window, args));
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_window_object(uint64_t windowId, uint32_t which, void **out_object) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!out_object) return ARDIA_BRIDGE_BAD_ARGUMENT;
    *out_object = nullptr;
    if (!gStarted) return ARDIA_BRIDGE_NOT_STARTED;
    ArdiaCoreWindow *window = [Windows() objectFor:windowId];
    if (!window || !window.window) return ARDIA_BRIDGE_UNKNOWN_WINDOW;
    id object = which == 0 ? (id)window.window : which == 1 ? (id)window.hostView : nil;
    if (!object) return ARDIA_BRIDGE_BAD_ARGUMENT;
    *out_object = (__bridge_retained void *)object;
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_tab_call(uint64_t tabId, const char *json, char **out_json) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!gStarted) return ARDIA_BRIDGE_NOT_STARTED;
    NSDictionary *args = Parse(json);
    ArdiaCoreTab *tab = TabFor(tabId);
    if (!tab) return ARDIA_BRIDGE_UNKNOWN_TAB;
    SetOut(out_json, LookUp<TabOp>(TabOps(), args)(tab, args));
    return ARDIA_BRIDGE_OK;
  });
}

static void FinishCapture(
    ABCompletion *done,
    NSDictionary *payload,
    NSData *bytes,
    NSString *error
) {
  if (error) [done fail:error];
  else [done finish:payload bytes:bytes];
}

extern "C" ArdiaBridgeStatus ardia_bridge_tab_async(uint64_t tabId, const char *json, uint64_t request) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!gStarted) return ARDIA_BRIDGE_NOT_STARTED;
    NSDictionary *args = Parse(json);
    NSString *op = OptStr(args, @"op");
    ArdiaCoreTab *tab = TabFor(tabId);
    if (!tab) return ARDIA_BRIDGE_UNKNOWN_TAB;
    ABCompletion *done = [[ABCompletion alloc] initWithRequest:request];
    if ([op isEqualToString:@"evaluate"]) {
      [tab evaluate:Str(args, @"code") completion:^(NSString *result) { [done finish:@{@"json" : result ?: NSNull.null}]; }];
    } else if ([op isEqualToString:@"pageWindowDragHit"]) {
      if (![tab respondsToSelector:@selector(pageWindowDragHit:pressAt:completion:)]) {
        [done finish:@{@"eligible" : @NO}];
      } else {
        [tab pageWindowDragHit:Str(args, @"code")
                      pressAt:Num(args, @"press")
                   completion:^(BOOL eligible) { [done finish:@{@"eligible" : @(eligible)}]; }];
      }
    } else if ([op isEqualToString:@"coverPage"]) {
      [ACPageCover coverTab:tab
               keepingShape:Flag(args, @"keepShape")
                       then:^(uint64_t cover) { [done finish:@{@"covered" : @(cover != 0), @"cover" : @(cover)}]; }];
    } else if ([op isEqualToString:@"captureFrame"]) {
      ACCaptureTakeFrame(tab, ^(NSDictionary *payload, NSData *bytes, NSString *error) {
        FinishCapture(done, payload, bytes, error);
      });
    } else if ([op isEqualToString:@"askBeforeLeaving"]) {
      [tab askBeforeLeaving:^(BOOL leave) { [done finish:@{@"leave" : @(leave)}]; }];
    } else if ([op isEqualToString:@"enterPip"]) {
      if ([[ACPiPSource existingForTab:tab] raisePictureInPicture]) {
        [done finish:@{@"route" : @"session", @"opened" : @YES}];
        return ARDIA_BRIDGE_OK;
      }
      ACPiPStamp *stamp = ardia_pip::BeginPictureInPictureRequest(tab);
      __weak ArdiaCoreTab *weakTab = tab;
      [tab enterPictureInPictureForClickAt:Num(args, @"clickTime")
                                completion:^(NSString *route, BOOL opened) {
                                  if (ArdiaCoreTab *requested = weakTab)
                                    ardia_pip::EndPictureInPictureRequest(requested, stamp, opened || [route isEqualToString:@"session"]);
                                  [done finish:@{@"route" : route ?: @"", @"opened" : @(opened)}];
                                }];
    } else if ([op isEqualToString:@"devToolsCall"]) {
      id params = args[@"params"];
      const double timeout = Num(args, @"timeoutSeconds");
      if (timeout <= 0) Bad(@"timeoutSeconds must be positive");
      [tab devToolsCall:Str(args, @"method")
                 params:[params isKindOfClass:NSDictionary.class] ? params : nil
                timeout:timeout
             completion:^(NSDictionary *result, NSString *error) {
               if (error.length) [done fail:error];
               else [done finish:@{@"result" : result ?: NSNull.null}];
             }];
    } else {
      Bad(@"unknown tab request");
    }
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_capture_copy(uint64_t frame, const char *json, uint64_t request) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSDictionary *args = Parse(json);
    const CGRect pixels = CGRectMake(Num(args, @"x"), Num(args, @"y"), Num(args, @"width"), Num(args, @"height"));
    const CGSize points = CGSizeMake(Num(args, @"pointsWidth"), Num(args, @"pointsHeight"));
    ABCompletion *done = [[ABCompletion alloc] initWithRequest:request];
    ACCaptureCopyArea(frame, pixels, points, ^(NSDictionary *payload, NSData *bytes, NSString *error) {
      FinishCapture(done, payload, bytes, error);
    });
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_capture_copy_image(const uint8_t *bytes, size_t length, double points_width, double points_height, uint64_t job, uint64_t request) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!bytes || length == 0 || !std::isfinite(points_width) || !std::isfinite(points_height)) return ARDIA_BRIDGE_BAD_ARGUMENT;
    NSData *encoded = [NSData dataWithBytes:bytes length:length];
    ABCompletion *done = [[ABCompletion alloc] initWithRequest:request];
    ACCaptureCopyImage(encoded, CGSizeMake(points_width, points_height), job, ^(NSDictionary *payload, NSData *png, NSString *error) {
      FinishCapture(done, payload, png, error);
    });
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_capture_begin_copy(uint64_t tabId, uint64_t job) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!gStarted) return ARDIA_BRIDGE_NOT_STARTED;
    if (!TabFor(tabId) || job == 0) return ARDIA_BRIDGE_UNKNOWN_TAB;
    ACCaptureBeginCopy(tabId, job);
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_capture_cancel_copy(uint64_t job) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    ACCaptureCancelCopy(job);
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_capture_copy_is_live(uint64_t job) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    return ACCaptureCopyIsLive(job) ? ARDIA_BRIDGE_OK : ARDIA_BRIDGE_FAILED;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_capture_release(uint64_t frame) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    ACCaptureRelease(frame);
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_tab_view(uint64_t tabId, uint32_t which, void **out_view) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!out_view) return ARDIA_BRIDGE_BAD_ARGUMENT;
    *out_view = nullptr;
    if (!gStarted) return ARDIA_BRIDGE_NOT_STARTED;
    ArdiaCoreTab *tab = TabFor(tabId);
    if (!tab) return ARDIA_BRIDGE_UNKNOWN_TAB;
    NSView *view = which == 0 ? tab.view : which == 1 ? tab.devToolsView : nil;
    if (!view) return ARDIA_BRIDGE_OK;
    view.hidden = NO;
    *out_view = (__bridge_retained void *)view;
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_tab_password(uint64_t tabId, const char *action, const char *username, const uint8_t *password,
                                                       size_t length) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!gStarted) return ARDIA_BRIDGE_NOT_STARTED;
    NSString *verb = Text(action);
    if (!verb.length) return ARDIA_BRIDGE_BAD_ARGUMENT;
    ArdiaCoreTab *tab = TabFor(tabId);
    if (!tab) return ARDIA_BRIDGE_UNKNOWN_TAB;
    NSString *secret = password ? [[NSString alloc] initWithBytes:password length:length encoding:NSUTF8StringEncoding] : nil;
    if (password && !secret) return ARDIA_BRIDGE_BAD_ARGUMENT;
    [tab resolvePasswordPrompt:verb username:Text(username) password:secret];
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_page_view(void *view, uint32_t query, bool *out_answer) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!out_answer) return ARDIA_BRIDGE_BAD_ARGUMENT;
    *out_answer = false;
    Class pageView = PageViewClass();
    if (!pageView) return ARDIA_BRIDGE_NOT_LOADED;
    if (!view) return ARDIA_BRIDGE_OK;
    NSView *target = (__bridge NSView *)view;
    if (![target isKindOfClass:NSView.class]) return ARDIA_BRIDGE_BAD_ARGUMENT;
    switch (query) {
      case 0:
        *out_answer = [pageView isPageView:target];
        break;
      case 1: {
        NSView *renderView = RenderViewIn(pageView, target);
        *out_answer = renderView && [pageView takeSwipes:renderView];
        break;
      }
      case 2: {
        NSView *renderView = RenderViewIn(pageView, target);
        *out_answer = renderView && [pageView takesSwipes:renderView];
        break;
      }
      case 3: {
        NSView *renderView = RenderViewIn(pageView, target);
        if (!renderView) return ARDIA_BRIDGE_UNSUPPORTED;
        *out_answer = [pageView isEditingText:renderView];
        break;
      }
      default:
        return ARDIA_BRIDGE_BAD_ARGUMENT;
    }
    return ARDIA_BRIDGE_OK;
  });
}

@interface CALayer (ABRemoteFrame)
@property(nonatomic, readonly) uint32_t contextId;
@end

extern "C" ArdiaBridgeStatus ardia_bridge_page_frame(void *view, uint64_t *out_mark, bool *out_widget_hidden) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!out_mark || !out_widget_hidden) return ARDIA_BRIDGE_BAD_ARGUMENT;
    *out_mark = 0;
    *out_widget_hidden = false;
    Class pageView = PageViewClass();
    if (!pageView) return ARDIA_BRIDGE_NOT_LOADED;
    if (!view) return ARDIA_BRIDGE_OK;
    NSView *target = (__bridge NSView *)view;
    if (![target isKindOfClass:NSView.class]) return ARDIA_BRIDGE_BAD_ARGUMENT;
    NSView *widget = RenderViewIn(pageView, target);
    if (!widget) return ARDIA_BRIDGE_OK;
    static Class layerHost = NSClassFromString(@"CALayerHost");
    bool hasContent = false;
    uint64_t mark = 1469598103934665603ULL;
    auto mix = [&mark](const void *pointer) { mark = (mark ^ static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pointer))) * 1099511628211ULL; };
    for (CALayer *tree in widget.layer.sublayers)
      for (CALayer *content in tree.sublayers) {
        mix((__bridge const void *)content);
        id contents = content.contents;
        mix((__bridge const void *)contents);
        if (contents || ([content isKindOfClass:layerHost] && content.contextId != 0)) hasContent = true;
      }
    const bool unowned = !widget.window || InEarlyReveal(widget);
    *out_widget_hidden = widget.hidden || (!hasContent && (widget.hiddenOrHasHiddenAncestor || unowned));
    *out_mark = mark;
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_set_scroll_observer(bool enabled) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    gScrollObserverWanted = enabled;
    Class pageView = PageViewClass();
    if (pageView && gStarted) [pageView setScrollObserver:enabled ? ScrollObserver() : nil];
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" void ardia_bridge_retain(void *object) {
  if (object) CFRetain(object);
}

extern "C" void ardia_bridge_release(void *object) {
  if (!object) return;
  if (NSThread.isMainThread) return CFRelease(object);
  dispatch_async(dispatch_get_main_queue(), ^{
    CFRelease(object);
  });
}

extern "C" void ardia_bridge_free(char *text) {
  free(text);
}

namespace armed_panels {

int gOwnPanels = 0;
const void *const kPicksKey = &kPicksKey;

struct OwnPanel {
  OwnPanel() { gOwnPanels += 1; }
  ~OwnPanel() { gOwnPanels -= 1; }
};

bool FromChromium() {
  static ardia_code_range::CodeRange chromium;
  if (!chromium.end) chromium = ardia_code_range::TextOfImageHolding((__bridge const void *)WindowClass());
  return ardia_code_range::AnyAddressIn(chromium, NSThread.callStackReturnAddresses);
}

uint64_t ParentIdent(NSWindow *parent) {
  NSWindow *w = parent;
  for (int depth = 0; w && depth < 8; depth++, w = w.sheetParent ?: w.parentWindow)
    for (ArdiaCoreWindow *core in [Windows() liveObjects])
      if (core.window == w) return WindowIdent(core);
  return 0;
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

bool Answered(NSSavePanel *panel, NSWindow *parent, NSModalResponse *response) {
  if (gOwnPanels > 0 || !parent || !Hosted()) return false;
  if ([panel isKindOfClass:NSOpenPanel.class]) return false;
  const uint64_t window = ParentIdent(parent);
  if (!window || !FromChromium()) return false;
  NSArray<NSString *> *paths = ardia_answers::ChosenPaths(Answer(@{
    @"question" : @"armedFilePanel",
    @"window" : @(window),
    @"save" : @YES,
    @"multiple" : @NO,
    @"files" : @YES,
    @"message" : @(panel.message.length > 0),
    @"accessory" : @(panel.accessoryView != nil),
    @"name" : panel.nameFieldStringValue ?: @"",
  }));
  if (!paths) return false;
  NSMutableArray<NSURL *> *picks = [NSMutableArray array];
  for (NSString *path in paths) [picks addObject:[NSURL fileURLWithPath:path isDirectory:NO]];
  NSLog(@"[ardia-engine] save panel answered for the ardia command: %@",
        picks.count ? [NSString stringWithFormat:@"chose %lu", (unsigned long)picks.count] : @"cancelled");
  if (picks.count) ReturnPicks(panel, picks);
  *response = picks.count ? NSModalResponseOK : NSModalResponseCancel;
  return true;
}

void Hook(Class cls) {
  SEL sheet = @selector(beginSheetModalForWindow:completionHandler:);
  if (Method method = class_getInstanceMethod(cls, sheet)) {
    auto original = (void (*)(id, SEL, NSWindow *, void (^)(NSModalResponse)))method_getImplementation(method);
    IMP replacement = imp_implementationWithBlock(^(NSSavePanel *panel, NSWindow *window, void (^handler)(NSModalResponse)) {
      NSModalResponse response = NSModalResponseCancel;
      if (!Answered(panel, window, &response)) return original(panel, sheet, window, handler);
      if (handler) dispatch_async(dispatch_get_main_queue(), ^{ handler(response); });
    });
    if (!class_addMethod(cls, sheet, replacement, method_getTypeEncoding(method))) method_setImplementation(method, replacement);
  }
}

void Install() {
  static bool installed = false;
  if (installed) return;
  installed = true;
  Hook(NSSavePanel.class);
}

}

namespace guard {

constexpr NSWindowLevel kLevelBand = 1000000;
NSWindowLevel (*gLevel)(id, SEL) = nullptr;
void (*gSetLevel)(id, SEL, NSWindowLevel) = nullptr;
const void *const kAskedLevelKey = &kAskedLevelKey;
bool gSettingLevel = false;
bool gHideAsked = false;

bool Owns(Class cls, SEL selector) {
  unsigned int count = 0;
  Method *methods = class_copyMethodList(cls, &count);
  bool owns = false;
  for (unsigned int i = 0; i < count && !owns; i++) owns = method_getName(methods[i]) == selector;
  free(methods);
  return owns;
}

IMP Replace(Class cls, SEL selector, id block) {
  Method method = class_getInstanceMethod(cls, selector);
  if (!method) {
    NSLog(@"[ardia-engine] background guard: %@ has no %@", NSStringFromClass(cls), NSStringFromSelector(selector));
    return nullptr;
  }
  IMP original = method_getImplementation(method);
  IMP replacement = imp_implementationWithBlock(block);
  if (Owns(cls, selector)) method_setImplementation(method, replacement);
  else class_addMethod(cls, selector, replacement, method_getTypeEncoding(method));
  return original;
}

NSWindowLevel Lowered(NSWindowLevel level) {
  return level < 0 ? level : level < kLevelBand ? level - kLevelBand : -1;
}

void KeepLowered(NSWindow *window) {
  if (gLevel && gLevel(window, @selector(level)) >= 0) window.level = window.level;
}

NSModalResponse AnswerAlert(NSAlert *alert, NSString *how) {
  NSArray<NSButton *> *buttons = alert.buttons;
  NSUInteger pick = 0;
  for (NSUInteger i = 0; i < buttons.count; i++)
    if ([buttons[i].keyEquivalent isEqualToString:@"\e"]) pick = i;
  NSLog(@"[ardia-engine] background: alert not shown (%@): %@ | chose %@", how, alert.messageText, buttons.count ? buttons[pick].title : @"OK");
  return NSAlertFirstButtonReturn + (NSModalResponse)pick;
}

void InstallWindowLevels() {
  Class window = NSWindow.class;
  gLevel = (NSWindowLevel (*)(id, SEL))method_getImplementation(class_getInstanceMethod(window, @selector(level)));
  gSetLevel = (void (*)(id, SEL, NSWindowLevel))method_getImplementation(class_getInstanceMethod(window, @selector(setLevel:)));
  Replace(window, @selector(setLevel:), ^(NSWindow *self_, NSWindowLevel level) {
    const NSWindowLevel real = Lowered(level);
    objc_setAssociatedObject(self_, kAskedLevelKey, real != level ? @(level) : nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    const bool setting = gSettingLevel;
    gSettingLevel = true;
    gSetLevel(self_, @selector(setLevel:), real);
    gSettingLevel = setting;
  });
  Replace(window, @selector(level), ^NSWindowLevel(NSWindow *self_) {
    NSNumber *asked = gSettingLevel ? nil : objc_getAssociatedObject(self_, kAskedLevelKey);
    return asked ? asked.integerValue : gLevel(self_, @selector(level));
  });
  {
    SEL selector = @selector(initWithContentRect:styleMask:backing:defer:);
    __block IMP original = nullptr;
    original = Replace(window, selector, ^id(NSWindow *self_, NSRect rect, NSWindowStyleMask style, NSBackingStoreType backing, BOOL defer) {
      NSWindow *made = ((id (*)(id, SEL, NSRect, NSWindowStyleMask, NSBackingStoreType, BOOL))original)(self_, selector, rect, style, backing, defer);
      if (made) KeepLowered(made);
      return made;
    });
  }
  {
    SEL selector = @selector(initWithContentRect:styleMask:backing:defer:screen:);
    __block IMP original = nullptr;
    original = Replace(window, selector,
                       ^id(NSWindow *self_, NSRect rect, NSWindowStyleMask style, NSBackingStoreType backing, BOOL defer, NSScreen *screen) {
                         NSWindow *made = ((id (*)(id, SEL, NSRect, NSWindowStyleMask, NSBackingStoreType, BOOL, NSScreen *))original)(
                             self_, selector, rect, style, backing, defer, screen);
                         if (made) KeepLowered(made);
                         return made;
                       });
  }
  {
    SEL selector = @selector(orderWindow:relativeTo:);
    __block IMP original = nullptr;
    original = Replace(window, selector, ^(NSWindow *self_, NSWindowOrderingMode place, NSInteger other) {
      if (place != NSWindowOut) KeepLowered(self_);
      ((void (*)(id, SEL, NSWindowOrderingMode, NSInteger))original)(self_, selector, place, other);
    });
  }
  {
    SEL selector = @selector(orderFrontRegardless);
    __block IMP original = nullptr;
    original = Replace(window, selector, ^(NSWindow *self_) {
      KeepLowered(self_);
      ((void (*)(id, SEL))original)(self_, selector);
    });
  }
  {
    SEL selector = @selector(makeKeyAndOrderFront:);
    __block IMP original = nullptr;
    original = Replace(window, selector, ^(NSWindow *self_, id sender) {
      KeepLowered(self_);
      ((void (*)(id, SEL, id))original)(self_, selector, sender);
    });
  }
}

void InstallActivation() {
  Class app = NSApplication.class;
  {
    SEL selector = @selector(setActivationPolicy:);
    __block IMP original = nullptr;
    original = Replace(app, selector, ^BOOL(NSApplication *self_, NSApplicationActivationPolicy policy) {
      if (policy != NSApplicationActivationPolicyProhibited) NSLog(@"[ardia-engine] background: kept the app prohibited from activating");
      return ((BOOL (*)(id, SEL, NSApplicationActivationPolicy))original)(self_, selector, NSApplicationActivationPolicyProhibited);
    });
  }
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
  Replace(app, @selector(activateIgnoringOtherApps:), ^(NSApplication *, BOOL) {
    NSLog(@"[ardia-engine] background: blocked activateIgnoringOtherApps:");
  });
#pragma clang diagnostic pop
  if ([app instancesRespondToSelector:@selector(activate)])
    Replace(app, @selector(activate), ^(NSApplication *) {
      NSLog(@"[ardia-engine] background: blocked activate");
    });
  Replace(app, @selector(unhide:), ^(NSApplication *self_, id) {
    [self_ unhideWithoutActivation];
  });
  {
    SEL selector = @selector(hide:);
    __block IMP original = nullptr;
    original = Replace(app, selector, ^(NSApplication *self_, id sender) {
      gHideAsked = true;
      ((void (*)(id, SEL, id))original)(self_, selector, sender);
      if (!self_.isHidden) gHideAsked = false;
    });
  }
  [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationDidUnhideNotification
                                                  object:nil
                                                   queue:nil
                                              usingBlock:^(NSNotification *note) {
                                                if (!NSApp || note.object != NSApp) return;
                                                gHideAsked = false;
                                              }];
  [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationDidHideNotification
                                                  object:nil
                                                   queue:nil
                                              usingBlock:^(NSNotification *note) {
                                                if (!NSApp || note.object != NSApp || gHideAsked) return;
                                                dispatch_async(dispatch_get_main_queue(), ^{
                                                  if (gHideAsked || !NSApp.isHidden) return;
                                                  NSLog(@"[ardia-engine] background: macOS hid the app, unhid it without activating");
                                                  [NSApp unhideWithoutActivation];
                                                });
                                              }];
  {
    SEL selector = @selector(activateWithOptions:);
    __block IMP original = nullptr;
    original = Replace(NSRunningApplication.class, selector, ^BOOL(NSRunningApplication *self_, NSApplicationActivationOptions options) {
      if ([self_ isEqual:NSRunningApplication.currentApplication]) {
        NSLog(@"[ardia-engine] background: blocked activateWithOptions:");
        return NO;
      }
      return ((BOOL (*)(id, SEL, NSApplicationActivationOptions))original)(self_, selector, options);
    });
  }
  [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationDidBecomeActiveNotification
                                                  object:nil
                                                   queue:nil
                                              usingBlock:^(NSNotification *) {
                                                if (NSRunningApplication.currentApplication.isActive) [NSApp deactivate];
                                              }];
}

void InstallModals() {
  Replace(NSAlert.class, @selector(runModal), ^NSModalResponse(NSAlert *alert) { return AnswerAlert(alert, @"app-modal"); });
  Replace(NSAlert.class, @selector(beginSheetModalForWindow:completionHandler:), ^(NSAlert *alert, NSWindow *, void (^handler)(NSModalResponse)) {
    const NSModalResponse response = AnswerAlert(alert, @"sheet");
    if (handler) dispatch_async(dispatch_get_main_queue(), ^{ handler(response); });
  });
  for (Class panel : {(Class)NSOpenPanel.class, (Class)NSSavePanel.class}) {
    Replace(panel, @selector(runModal), ^NSModalResponse(NSSavePanel *) {
      NSLog(@"[ardia-engine] background: file panel not shown, cancelled");
      return NSModalResponseCancel;
    });
    Replace(panel, @selector(beginWithCompletionHandler:), ^(NSSavePanel *, void (^handler)(NSModalResponse)) {
      NSLog(@"[ardia-engine] background: file panel not shown, cancelled");
      if (handler) dispatch_async(dispatch_get_main_queue(), ^{ handler(NSModalResponseCancel); });
    });
    Replace(panel, @selector(beginSheetModalForWindow:completionHandler:), ^(NSSavePanel *shown, NSWindow *parent, void (^handler)(NSModalResponse)) {
      NSModalResponse response = NSModalResponseCancel;
      if (!armed_panels::Answered(shown, parent, &response)) NSLog(@"[ardia-engine] background: file panel sheet not shown, cancelled");
      if (handler) dispatch_async(dispatch_get_main_queue(), ^{ handler(response); });
    });
  }
  Class menuMeta = object_getClass(NSMenu.class);
  Replace(menuMeta, @selector(popUpContextMenu:withEvent:forView:), ^(id, NSMenu *menu, NSEvent *, NSView *) {
    NSLog(@"[ardia-engine] background: context menu not shown (%ld items)", (long)menu.numberOfItems);
  });
  Replace(menuMeta, @selector(popUpContextMenu:withEvent:forView:withFont:), ^(id, NSMenu *menu, NSEvent *, NSView *, NSFont *) {
    NSLog(@"[ardia-engine] background: context menu not shown (%ld items)", (long)menu.numberOfItems);
  });
  Replace(NSMenu.class, @selector(popUpMenuPositioningItem:atLocation:inView:), ^BOOL(NSMenu *menu, NSMenuItem *, NSPoint, NSView *) {
    NSLog(@"[ardia-engine] background: pop-up menu not shown (%ld items)", (long)menu.numberOfItems);
    return NO;
  });
}

}

extern "C" ArdiaBridgeStatus ardia_bridge_install_background_guard(void) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    bool expected = false;
    if (!gGuardInstalled.compare_exchange_strong(expected, true)) return ARDIA_BRIDGE_OK;
    guard::InstallWindowLevels();
    guard::InstallActivation();
    guard::InstallModals();
    if (NSApp) [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" bool ardia_bridge_background_guard_installed(void) {
  return gGuardInstalled.load();
}

extern "C" ArdiaBridgeStatus ardia_bridge_window_levels(void *window, int64_t *asked, int64_t *actual) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSWindow *target = (__bridge NSWindow *)window;
    if (!target || !asked || !actual) return ARDIA_BRIDGE_BAD_ARGUMENT;
    *asked = target.level;
    *actual = guard::gLevel ? guard::gLevel(target, @selector(level)) : target.level;
    return ARDIA_BRIDGE_OK;
  });
}

namespace {

void ShowWindowInactive(ArdiaCoreWindow *window) {
  if (gGuardInstalled.load() && NSApp.isHidden && !guard::gHideAsked) [NSApp unhideWithoutActivation];
  [window showInactive];
  NSWindow *ns = window.window;
  if (!ns || window.internal || ns.alphaValue > 0 || !ns.visible || !HostsGpui(window.hostView)) return;
  ns.alphaValue = 1;
}

bool CloseForeignWindow(NSWindow *window) {
  if (!window || window.sheetParent || !(window.styleMask & NSWindowStyleMaskClosable)) return false;
  if ([NSStringFromClass(window.class) containsString:@"FullScreenWindow"]) return false;
  for (id live in [Windows() liveObjects])
    if ([live isKindOfClass:WindowClass()] && ((ArdiaCoreWindow *)live).window == window) return false;
  [window performClose:nil];
  return true;
}

}

extern "C" bool ardia_bridge_close_foreign_window(void *window) {
  if (!window || pthread_main_np() == 0) return false;
  for (NSWindow *listed in NSApp.windows)
    if ((__bridge void *)listed == window) return CloseForeignWindow(listed);
  return false;
}

@interface ABMenuTarget : NSObject <NSMenuItemValidation>
- (void)perform:(NSMenuItem *)item;
@end

@implementation ABMenuTarget

- (void)perform:(NSMenuItem *)item {
  NSDictionary *command = [item.representedObject isKindOfClass:NSDictionary.class] ? item.representedObject : nil;
  if (!command) return;
  if ([@[ @"closeTab", @"closeWindow" ] containsObject:command[@"command"] ?: @""] && CloseForeignWindow(NSApp.keyWindow)) {
    Emit(@{@"event" : @"menuCommand", @"command" : @"closedForeignWindow", @"arg" : command[@"command"]});
    return;
  }
  Emit(@{@"event" : @"menuCommand", @"command" : command[@"command"] ?: @"", @"arg" : command[@"arg"] ?: NSNull.null});
}

- (void)pasteAndMatchStyle:(id)sender {
  if (![NSApp sendAction:@selector(pasteAndMatchStyle:) to:nil from:sender]) [NSApp sendAction:@selector(pasteAsPlainText:) to:nil from:sender];
}

- (BOOL)validateMenuItem:(NSMenuItem *)item {
  if (item.action == @selector(pasteAndMatchStyle:))
    return [NSApp targetForAction:@selector(pasteAndMatchStyle:)] != nil || [NSApp targetForAction:@selector(pasteAsPlainText:)] != nil;
  NSDictionary *command = [item.representedObject isKindOfClass:NSDictionary.class] ? item.representedObject : nil;
  if (!command || [command[@"enabled"] isEqual:@NO]) return NO;
  return Decide(@{@"question" : @"validateMenuItem", @"command" : command[@"command"] ?: @"", @"arg" : command[@"arg"] ?: NSNull.null}, true);
}

@end

namespace {

ABMenuTarget *MenuTarget() {
  static ABMenuTarget *target = [ABMenuTarget new];
  return target;
}

struct MenuRoles {
  NSMenu *edit = nil;
  NSMenu *services = nil;
  NSMenu *windows = nil;
  NSMenu *help = nil;
};

void ApplyShortcut(NSMenuItem *item, NSDictionary *spec) {
  NSString *key = OptStr(spec, @"key");
  NSEventModifierFlags modifiers = (NSEventModifierFlags)OptNum(spec, @"modifiers", 0) & NSEventModifierFlagDeviceIndependentFlagsMask;
  if (!key.length) {
    if (Flag(spec, @"alternate") && modifiers) item.keyEquivalentModifierMask = modifiers;
    return;
  }
  if (modifiers & NSEventModifierFlagShift && key.length == 1) {
    const unichar character = [key characterAtIndex:0];
    if (character >= 'a' && character <= 'z') {
      key = key.uppercaseString;
      modifiers &= ~NSEventModifierFlagShift;
    }
  }
  item.keyEquivalent = key;
  item.keyEquivalentModifierMask = modifiers;
}

NSMenu *BuildMenu(NSDictionary *spec, MenuRoles &roles);

NSMenuItem *BuildItem(NSDictionary *spec, MenuRoles &roles) {
  NSString *kind = OptStr(spec, @"kind") ?: @"command";
  if ([kind isEqualToString:@"separator"]) return NSMenuItem.separatorItem;
  NSString *title = OptStr(spec, @"title") ?: @"";
  NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:nil keyEquivalent:@""];
  if ([kind isEqualToString:@"submenu"]) {
    item.submenu = BuildMenu(spec, roles);
    item.hidden = Flag(spec, @"hidden");
    return item;
  } else if ([kind isEqualToString:@"standard"]) {
    NSString *action = Str(spec, @"action");
    item.action = NSSelectorFromString(action);
    if ([OptStr(spec, @"target") isEqualToString:@"app"]) item.target = NSApp;
    if ([OptStr(spec, @"target") isEqualToString:@"menu"]) item.target = MenuTarget();
  } else if ([kind isEqualToString:@"command"]) {
    item.action = @selector(perform:);
    item.target = MenuTarget();
    NSString *command = Str(spec, @"command");
    item.representedObject = @{@"command" : command, @"arg" : OptStr(spec, @"arg") ?: NSNull.null, @"enabled" : @(![spec[@"enabled"] isEqual:@NO])};
    item.state = Flag(spec, @"checked") ? NSControlStateValueOn : NSControlStateValueOff;
    if (NSNumber *swatch = spec[@"swatch"]) {
      unsigned rgb = swatch.unsignedIntValue;
      NSColor *color = [NSColor colorWithSRGBRed:((rgb >> 16) & 255) / 255.0
                                          green:((rgb >> 8) & 255) / 255.0
                                           blue:(rgb & 255) / 255.0 alpha:1];
      item.image = [NSImage imageWithSize:NSMakeSize(12, 12) flipped:NO drawingHandler:^BOOL(NSRect rect) {
        NSBezierPath *dot = [NSBezierPath bezierPathWithOvalInRect:NSInsetRect(rect, 0.5, 0.5)];
        [color setFill];
        [dot fill];
        [[NSColor colorWithWhite:0 alpha:0.12] setStroke];
        dot.lineWidth = 0.5;
        [dot stroke];
        return YES;
      }];
    }
  } else {
    Bad([NSString stringWithFormat:@"unknown menu item kind %@", kind]);
  }
  ApplyShortcut(item, spec);
  item.hidden = Flag(spec, @"hidden");
  if (item.hidden && [item respondsToSelector:@selector(setAllowsKeyEquivalentWhenHidden:)]) {
    item.allowsKeyEquivalentWhenHidden = YES;
  }
  item.alternate = Flag(spec, @"alternate");
  return item;
}

NSMenu *BuildMenu(NSDictionary *spec, MenuRoles &roles) {
  NSMenu *menu = [[NSMenu alloc] initWithTitle:OptStr(spec, @"title") ?: @""];
  menu.autoenablesItems = YES;
  for (id item in List(spec, @"items"))
    if ([item isKindOfClass:NSDictionary.class]) [menu addItem:BuildItem(item, roles)];
  NSString *role = OptStr(spec, @"role");
  if ([role isEqualToString:@"edit"]) roles.edit = menu;
  else if ([role isEqualToString:@"services"]) roles.services = menu;
  else if ([role isEqualToString:@"windows"]) roles.windows = menu;
  else if ([role isEqualToString:@"help"]) roles.help = menu;
  return menu;
}

const void *const kMenuSpecs = &kMenuSpecs;

NSMenu *BuildMenuBar(NSDictionary *spec, MenuRoles &roles, NSMenu *existing = nil) {
  NSArray *previous = objc_getAssociatedObject(existing, kMenuSpecs);
  NSMenu *source = previous ? existing : nil;
  NSMutableArray<NSDictionary *> *specs = [NSMutableArray array];
  NSMutableArray<NSMenu *> *menus = [NSMutableArray array];
  NSMutableIndexSet *reused = [NSMutableIndexSet indexSet];
  for (id menuSpec in List(spec, @"menus")) {
    if (![menuSpec isKindOfClass:NSDictionary.class]) continue;
    NSUInteger index = specs.count;
    if (index >= previous.count || ![previous[index] isEqual:menuSpec] || [reused containsIndex:index]) {
      index = [previous indexOfObject:menuSpec];
    }
    NSMenu *menu = nil;
    if (index < (NSUInteger)source.numberOfItems && ![reused containsIndex:index]) {
      menu = [source itemAtIndex:index].submenu;
      [reused addIndex:index];
    }
    [menus addObject:menu ?: BuildMenu(menuSpec, roles)];
    [specs addObject:menuSpec];
  }
  NSMenu *bar = source && !roles.edit ? source : [[NSMenu alloc] initWithTitle:@"Main Menu"];
  for (NSUInteger index = 0; index < menus.count; ++index) {
    NSMenuItem *root = index < (NSUInteger)bar.numberOfItems ? [bar itemAtIndex:index] : nil;
    NSMenu *menu = menus[index];
    if (root.submenu == menu) continue;
    if (NSMenu *holder = menu.supermenu) [holder itemAtIndex:[holder indexOfItemWithSubmenu:menu]].submenu = nil;
    if (!root) root = [bar addItemWithTitle:@"" action:nil keyEquivalent:@""];
    root.title = OptStr(specs[index], @"title") ?: @"";
    root.submenu = menu;
    root.hidden = Flag(specs[index], @"hidden");
  }
  while ((NSUInteger)bar.numberOfItems > menus.count) [bar removeItemAtIndex:bar.numberOfItems - 1];
  objc_setAssociatedObject(bar, kMenuSpecs, specs, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  return bar;
}

NSDictionary *DescribeItem(NSMenuItem *item);

NSArray *DescribeMenu(NSMenu *menu) {
  NSMutableArray *items = [NSMutableArray array];
  for (NSMenuItem *item in menu.itemArray) [items addObject:DescribeItem(item)];
  return items;
}

NSDictionary *DescribeItem(NSMenuItem *item) {
  if (item.isSeparatorItem) return @{@"kind" : @"separator"};
  NSMutableDictionary *described = [@{
    @"title" : item.title ?: @"",
    @"key" : item.keyEquivalent ?: @"",
    @"modifiers" : @(item.keyEquivalent.length ? item.keyEquivalentModifierMask : 0),
    @"hidden" : @(item.hidden),
    @"keyWhenHidden" : @([item respondsToSelector:@selector(allowsKeyEquivalentWhenHidden)] && item.allowsKeyEquivalentWhenHidden),
    @"alternate" : @(item.alternate),
    @"checked" : @(item.state == NSControlStateValueOn),
    @"action" : item.action ? NSStringFromSelector(item.action) : NSNull.null,
  } mutableCopy];
  if (NSDictionary *command = [item.representedObject isKindOfClass:NSDictionary.class] ? item.representedObject : nil) {
    described[@"hasImage"] = @(item.image != nil);
    described[@"command"] = command[@"command"];
    described[@"arg"] = command[@"arg"];
    described[@"enabled"] = command[@"enabled"];
  }
  if (item.submenu) {
    described[@"kind"] = @"submenu";
    described[@"items"] = DescribeMenu(item.submenu);
  } else {
    described[@"kind"] = item.target == MenuTarget() && item.action == @selector(perform:) ? @"command" : @"standard";
  }
  return described;
}

}

extern "C" ArdiaBridgeStatus ardia_bridge_menu_install(const char *json) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!NSApp) return ARDIA_BRIDGE_NOT_STARTED;
    MenuRoles roles;
    NSMenu *bar = BuildMenuBar(Parse(json), roles, NSApp.mainMenu);
    if (NSApp.mainMenu != bar) NSApp.mainMenu = bar;
    if (roles.services) NSApp.servicesMenu = roles.services;
    if (roles.windows) NSApp.windowsMenu = roles.windows;
    if (roles.help) NSApp.helpMenu = roles.help;
    return ARDIA_BRIDGE_OK;
  });
}

namespace app_delegate {

NSMenu *gDockMenu = nil;

const char *DelegateTypes(SEL selector) {
  struct objc_method_description described =
      protocol_getMethodDescription(@protocol(NSApplicationDelegate), selector, NO, YES);
  return described.types;
}

void Answer(Class cls, SEL selector, id block) {
  const char *types = DelegateTypes(selector);
  if (!types) return;
  IMP ours = imp_implementationWithBlock(block);
  if (guard::Owns(cls, selector)) method_setImplementation(class_getInstanceMethod(cls, selector), ours);
  else if (!class_addMethod(cls, selector, ours, types)) imp_removeBlock(ours);
}

bool OnTheWeb(NSURL *url) {
  NSString *scheme = url.scheme.lowercaseString;
  return [scheme isEqualToString:@"http"] || [scheme isEqualToString:@"https"];
}

void Install() {
  id delegate = NSApp.delegate;
  if (!delegate) return;
  static Class answered = nil;
  Class cls = [delegate class];
  if (answered == cls) return;
  answered = cls;
  Answer(cls, @selector(applicationDockMenu:), ^NSMenu *(id, NSApplication *) {
    return gDockMenu;
  });
  Answer(cls, @selector(application:willContinueUserActivityWithType:), ^BOOL(id, NSApplication *, NSString *type) {
    return [type isEqualToString:NSUserActivityTypeBrowsingWeb];
  });
  Answer(cls, @selector(application:continueUserActivity:restorationHandler:),
         ^BOOL(id, NSApplication *, NSUserActivity *activity, id) {
           NSURL *page = activity.webpageURL;
           if (![activity.activityType isEqualToString:NSUserActivityTypeBrowsingWeb] || !OnTheWeb(page)) return NO;
           Emit(@{@"event" : @"continueActivity", @"url" : page.absoluteString});
           return YES;
         });
}

}

extern "C" ArdiaBridgeStatus ardia_bridge_dock_menu_install(const char *json) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!NSApp) return ARDIA_BRIDGE_NOT_STARTED;
    MenuRoles roles;
    app_delegate::gDockMenu = BuildMenu(Parse(json), roles);
    app_delegate::Install();
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_ask_before_terminating(void) {
  if (!NSThread.isMainThread) return ARDIA_BRIDGE_WRONG_THREAD;
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!NSApp) return ARDIA_BRIDGE_NOT_STARTED;
    return AskBeforeTerminating() ? ARDIA_BRIDGE_OK : ARDIA_BRIDGE_FAILED;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_answer_terminate(bool quit, uint64_t asked) {
  if (!NSThread.isMainThread) return ARDIA_BRIDGE_WRONG_THREAD;
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!NSApp) return ARDIA_BRIDGE_NOT_STARTED;
    return AnswerTerminate(quit, asked) ? ARDIA_BRIDGE_OK : ARDIA_BRIDGE_FAILED;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_set_terminate_check_seconds(double seconds) {
  if (!NSThread.isMainThread) return ARDIA_BRIDGE_WRONG_THREAD;
  if (!(seconds > 0 && seconds <= 3600)) return ARDIA_BRIDGE_BAD_ARGUMENT;
  gTerminateCheckSeconds = seconds;
  return ARDIA_BRIDGE_OK;
}

extern "C" ArdiaBridgeStatus ardia_bridge_menu_build_describe(const char *json, char **out_json) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    MenuRoles roles;
    NSMenu *bar = BuildMenuBar(Parse(json), roles);
    NSMutableArray *menus = [NSMutableArray array];
    for (NSMenuItem *root in bar.itemArray)
      [menus addObject:@{@"title" : root.title ?: @"", @"items" : DescribeMenu(root.submenu)}];
    SetOut(out_json, @{
      @"menus" : menus,
      @"edit" : @(roles.edit != nil),
      @"services" : @(roles.services != nil),
      @"windows" : @(roles.windows != nil),
      @"help" : @(roles.help != nil)
    });
    return ARDIA_BRIDGE_OK;
  });
}

namespace {

bool Background() {
  const char *flag = getenv("ARDIA_BACKGROUND");
  return gGuardInstalled.load() || (flag && strcmp(flag, "1") == 0);
}

NSAlert *BuildAlert(NSDictionary *spec, NSTextField *__autoreleasing *field) {
  NSAlert *alert = [NSAlert new];
  alert.messageText = OptStr(spec, @"title") ?: @"";
  alert.informativeText = OptStr(spec, @"message") ?: @"";
  NSString *style = OptStr(spec, @"style");
  alert.alertStyle = [style isEqualToString:@"critical"]        ? NSAlertStyleCritical
                     : [style isEqualToString:@"informational"] ? NSAlertStyleInformational
                                                                : NSAlertStyleWarning;
  NSArray<NSString *> *buttons = Strings(spec, @"buttons");
  if (!buttons.count) Bad(@"an alert needs at least one button");
  for (NSString *title in buttons) [alert addButtonWithTitle:title];
  if (Flag(spec, @"destructive")) alert.buttons.firstObject.hasDestructiveAction = YES;
  if (Flag(spec, @"noDefault")) alert.buttons.firstObject.keyEquivalent = @"";
  id cancel = spec[@"cancel"];
  if ([cancel isKindOfClass:NSNumber.class]) {
    const NSInteger index = [cancel integerValue];
    if (index < 0 || index >= (NSInteger)buttons.count) Bad(@"the cancel button is out of range");
    alert.buttons[index].keyEquivalent = @"\e";
  }
  if (NSString *suppression = OptStr(spec, @"suppression")) {
    alert.showsSuppressionButton = YES;
    alert.suppressionButton.title = suppression;
  }
  id fieldSpec = spec[@"field"];
  if ([fieldSpec isKindOfClass:NSDictionary.class]) {
    NSTextField *text = [NSTextField textFieldWithString:OptStr(fieldSpec, @"value") ?: @""];
    text.frame = NSMakeRect(0, 0, 340, 24);
    text.usesSingleLineMode = YES;
    text.placeholderString = OptStr(fieldSpec, @"placeholder");
    alert.accessoryView = text;
    if (field) *field = text;
  }
  return alert;
}

id EscapeButton(NSAlert *alert) {
  NSArray<NSButton *> *buttons = alert.buttons;
  for (NSUInteger i = 0; i < buttons.count; i++)
    if ([buttons[i].keyEquivalent isEqualToString:@"\e"]) return @(i);
  return NSNull.null;
}

NSDictionary *AlertAnswer(NSAlert *alert, NSModalResponse response, NSTextField *field) {
  const NSInteger index = response - NSAlertFirstButtonReturn;
  const bool chosen = index >= 0 && index < (NSInteger)alert.buttons.count;
  return @{
    @"button" : chosen ? @(index) : NSNull.null,
    @"suppressed" : @(chosen && alert.showsSuppressionButton && alert.suppressionButton.state == NSControlStateValueOn),
    @"text" : field ? field.stringValue : NSNull.null,
    @"shown" : @YES,
    @"dismissed" : @(response == NSModalResponseAbort),
  };
}

NSMutableDictionary<NSNumber *, NSAlert *> *ShownAlerts() {
  static NSMutableDictionary<NSNumber *, NSAlert *> *alerts = [NSMutableDictionary new];
  return alerts;
}

NSMutableDictionary<NSString *, NSNumber *> *AlertTags() {
  static NSMutableDictionary<NSString *, NSNumber *> *tags = [NSMutableDictionary new];
  return tags;
}

bool AlertStillShown(NSNumber *key, NSAlert *alert) {
  return ShownAlerts()[key] == alert;
}

void ForgetAlert(NSNumber *key, NSString *tag, NSAlert *alert) {
  if (AlertStillShown(key, alert)) [ShownAlerts() removeObjectForKey:key];
  if (tag && [AlertTags()[tag] isEqual:key]) [AlertTags() removeObjectForKey:tag];
}

void CloseAlertOnceOnTop(NSAlert *alert) {
  NSWindow *shown = alert.window;
  if (NSWindow *parent = shown.sheetParent) {
    [parent endSheet:shown returnCode:NSModalResponseAbort];
    return;
  }
  if (!shown.isVisible) return;
  if (NSApp.modalWindow == shown) {
    [NSApp stopModalWithCode:NSModalResponseAbort];
    [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined
                                        location:NSZeroPoint
                                   modifierFlags:0
                                       timestamp:0
                                    windowNumber:0
                                         context:nil
                                         subtype:0
                                           data1:0
                                           data2:0]
             atStart:YES];
    return;
  }
  CFRunLoopTimerRef retry = CFRunLoopTimerCreateWithHandler(
      kCFAllocatorDefault, CFAbsoluteTimeGetCurrent() + 0.2, 0, 0, 0, ^(CFRunLoopTimerRef) { CloseAlertOnceOnTop(alert); });
  CFRunLoopAddTimer(CFRunLoopGetMain(), retry, kCFRunLoopCommonModes);
  CFRelease(retry);
}

bool TakeAwayAlert(NSNumber *key) {
  NSAlert *alert = ShownAlerts()[key];
  if (!alert) return false;
  [ShownAlerts() removeObjectForKey:key];
  CloseAlertOnceOnTop(alert);
  return true;
}

NSWindow *SheetParent(void *window) {
  NSWindow *parent = (__bridge NSWindow *)window;
  return parent && parent.isVisible && !parent.isMiniaturized ? parent : nil;
}

}

extern "C" ArdiaBridgeStatus ardia_bridge_alert(const char *json, void *window, uint64_t request) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSDictionary *spec = Parse(json);
    NSTextField *field = nil;
    NSAlert *alert = BuildAlert(spec, &field);
    ABCompletion *done = [[ABCompletion alloc] initWithRequest:request];
    if (Background()) {
      NSLog(@"[ardia-engine] background: alert not shown: %@", alert.messageText);
      [done finish:@{@"button" : EscapeButton(alert), @"suppressed" : @NO, @"text" : field ? field.stringValue : NSNull.null, @"shown" : @NO}];
      return ARDIA_BRIDGE_OK;
    }
    if (field) alert.window.initialFirstResponder = field;
    NSNumber *key = @(request);
    NSString *tag = OptStr(spec, @"tag");
    if (NSNumber *replaced = tag ? AlertTags()[tag] : nil) TakeAwayAlert(replaced);
    ShownAlerts()[key] = alert;
    if (tag) AlertTags()[tag] = key;
    NSWindow *parent = SheetParent(window);
    if (parent && !(tag && parent.attachedSheet)) {
      @try {
        [alert beginSheetModalForWindow:parent
                      completionHandler:^(NSModalResponse response) {
                        const NSModalResponse answered = AlertStillShown(key, alert) ? response : NSModalResponseAbort;
                        ForgetAlert(key, tag, alert);
                        [done finish:AlertAnswer(alert, answered, field)];
                      }];
      } @catch (NSException *exception) {
        ForgetAlert(key, tag, alert);
        @throw;
      }
      return ARDIA_BRIDGE_OK;
    }
    void (^run)(void) = ^{
      if (!AlertStillShown(key, alert)) {
        ForgetAlert(key, tag, alert);
        NSMutableDictionary *unshown = [AlertAnswer(alert, NSModalResponseAbort, field) mutableCopy];
        unshown[@"shown"] = @NO;
        [done finish:unshown];
        return;
      }
      @try {
        const NSModalResponse response = [alert runModal];
        const NSModalResponse answered = AlertStillShown(key, alert) ? response : NSModalResponseAbort;
        ForgetAlert(key, tag, alert);
        [done finish:AlertAnswer(alert, answered, field)];
      } @catch (NSException *exception) {
        ForgetAlert(key, tag, alert);
        NSLog(@"[ardia-engine] %@: %@", exception.name, exception.reason);
        [done fail:exception.reason ?: exception.name];
      }
    };
    if (tag) {
      CFRunLoopPerformBlock(CFRunLoopGetMain(), kCFRunLoopCommonModes, run);
      CFRunLoopWakeUp(CFRunLoopGetMain());
    } else {
      dispatch_async(dispatch_get_main_queue(), run);
    }
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_alert_take_away(uint64_t request) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    return TakeAwayAlert(@(request)) ? ARDIA_BRIDGE_OK : ARDIA_BRIDGE_BAD_ARGUMENT;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_alert_dismiss(const char *tag) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!tag) Bad(@"dismissing an alert needs its tag");
    NSString *name = @(tag);
    NSNumber *key = AlertTags()[name];
    if (!key) return ARDIA_BRIDGE_OK;
    [AlertTags() removeObjectForKey:name];
    TakeAwayAlert(key);
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_alert_describe(const char *json, char **out_json) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSTextField *field = nil;
    NSAlert *alert = BuildAlert(Parse(json), &field);
    NSMutableArray *buttons = [NSMutableArray array];
    for (NSButton *button in alert.buttons)
      [buttons addObject:@{@"title" : button.title ?: @"", @"key" : button.keyEquivalent ?: @"", @"destructive" : @(button.hasDestructiveAction)}];
    SetOut(out_json, @{
      @"title" : alert.messageText ?: @"",
      @"message" : alert.informativeText ?: @"",
      @"style" : @(alert.alertStyle),
      @"buttons" : buttons,
      @"cancel" : EscapeButton(alert),
      @"suppression" : alert.showsSuppressionButton ? alert.suppressionButton.title : NSNull.null,
      @"field" : field ? @{
        @"value" : field.stringValue ?: @"",
        @"placeholder" : field.placeholderString ?: @"",
        @"width" : @(NSWidth(field.frame)),
        @"singleLine" : @(field.usesSingleLineMode),
        @"scrollable" : @(field.cell.isScrollable),
        @"wraps" : @(field.cell.wraps),
      } : NSNull.null,
    });
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_file_panel(const char *json, void *window, uint64_t request) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSDictionary *spec = Parse(json);
    ABCompletion *done = [[ABCompletion alloc] initWithRequest:request];
    if (Background()) {
      NSLog(@"[ardia-engine] background: file panel not shown, cancelled");
      [done finish:@{@"paths" : @[], @"shown" : @NO}];
      return ARDIA_BRIDGE_OK;
    }
    const bool save = [OptStr(spec, @"kind") isEqualToString:@"save"];
    NSSavePanel *panel = nil;
    if (save) {
      NSSavePanel *savePanel = [NSSavePanel savePanel];
      savePanel.nameFieldStringValue = OptStr(spec, @"name") ?: @"";
      savePanel.canCreateDirectories = YES;
      panel = savePanel;
    } else {
      NSOpenPanel *openPanel = [NSOpenPanel openPanel];
      openPanel.allowsMultipleSelection = Flag(spec, @"multiple");
      openPanel.canChooseFiles = ![spec[@"files"] isEqual:@NO];
      openPanel.canChooseDirectories = Flag(spec, @"directories");
      openPanel.canCreateDirectories = Flag(spec, @"createDirectories");
      panel = openPanel;
    }
    if (NSString *prompt = OptStr(spec, @"prompt")) panel.prompt = prompt;
    if (NSString *message = OptStr(spec, @"message")) panel.message = message;
    if (NSString *directory = OptStr(spec, @"directory")) panel.directoryURL = [NSURL fileURLWithPath:directory isDirectory:YES];
    NSMutableArray<UTType *> *types = [NSMutableArray array];
    for (NSString *extension in Strings(spec, @"extensions"))
      if (UTType *type = [UTType typeWithFilenameExtension:extension]) [types addObject:type];
    if (types.count) panel.allowedContentTypes = types;
    __weak NSSavePanel *weakPanel = panel;
    void (^finish)(NSModalResponse) = ^(NSModalResponse response) {
      NSSavePanel *shown = weakPanel;
      NSMutableArray<NSString *> *paths = [NSMutableArray array];
      if (response == NSModalResponseOK && shown) {
        if (save) {
          if (NSString *path = shown.URL.path) [paths addObject:path];
        } else {
          for (NSURL *url in ((NSOpenPanel *)shown).URLs)
            if (url.path) [paths addObject:url.path];
        }
      }
      [done finish:@{@"paths" : paths, @"shown" : @YES}];
    };
    armed_panels::OwnPanel own;
    if (NSWindow *parent = SheetParent(window)) [panel beginSheetModalForWindow:parent completionHandler:finish];
    else [panel beginWithCompletionHandler:finish];
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_share(const char *json, void *view, double x, double y, double width, double height) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSDictionary *spec = Parse(json);
    NSMutableArray *items = [NSMutableArray array];
    for (id item in List(spec, @"items")) {
      if (![item isKindOfClass:NSDictionary.class]) continue;
      if (NSString *url = OptStr(item, @"url"))
        if (NSURL *link = [NSURL URLWithString:url]; link.scheme.length) {
          NSString *title = OptStr(item, @"title");
          if (link.isFileURL) {
            [items addObject:link];
          } else if (@available(macOS 13.0, *)) {
            [items addObject:[[NSPreviewRepresentingActivityItem alloc] initWithItem:link
                                                                               title:title.length ? title : link.host
                                                                               image:nil
                                                                                icon:nil]];
          } else {
            [items addObject:link];
          }
        }
      if (NSString *text = OptStr(item, @"text")) [items addObject:text];
    }
    NSString *cleanup = OptStr(spec, @"cleanup");
    if (!items.count || !view) return ARDIA_BRIDGE_BAD_ARGUMENT;
    if (!std::isfinite(x) || !std::isfinite(y) || !std::isfinite(width) || !std::isfinite(height)) return ARDIA_BRIDGE_BAD_ARGUMENT;
    NSView *anchor = (__bridge NSView *)view;
    NSRect rect = NSMakeRect(x, y, width, height);
    NSRectEdge edge = NSRectEdgeMinY;
    if (Flag(spec, @"inWindow") && anchor.window) {
      rect = [anchor convertRect:rect fromView:nil];
      edge = NSMidX(rect) < NSMidX(anchor.bounds) ? NSRectEdgeMaxX : NSRectEdgeMinX;
    }
    if (Background()) {
      NSLog(@"[ardia-engine] background: share picker not shown (%lu items, edge %@)", (unsigned long)items.count,
            edge == NSRectEdgeMaxX ? @"maxX" : edge == NSRectEdgeMinX ? @"minX" : @"minY");
      RemoveSharedFile(cleanup);
      return ARDIA_BRIDGE_OK;
    }
    if (!anchor.window) return ARDIA_BRIDGE_BAD_ARGUMENT;
    static NSSharingServicePicker *shown = nil;
    static ABShareDelegate *delegate = nil;
    delegate = [ABShareDelegate new];
    delegate.file = cleanup;
    shown = [[NSSharingServicePicker alloc] initWithItems:items];
    shown.delegate = delegate;
    [shown showRelativeToRect:rect ofView:anchor preferredEdge:edge];
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_workspace(const char *json, char **out_json) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSDictionary *spec = Parse(json);
    NSString *op = OptStr(spec, @"op");
    if ([op isEqualToString:@"reveal"]) {
      NSMutableArray<NSURL *> *urls = [NSMutableArray array];
      for (NSString *path in Strings(spec, @"paths")) [urls addObject:[NSURL fileURLWithPath:path]];
      if (!urls.count) Bad(@"nothing to reveal");
      if (Background()) {
        SetOut(out_json, @NO);
      } else {
        NSArray<NSURL *> *selected = [urls copy];
        dispatch_async(dispatch_get_main_queue(), ^{
          @try {
            [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:selected];
          } @catch (NSException *exception) {
            NSLog(@"[ardia-engine] reveal failed: %@", exception);
          }
        });
        SetOut(out_json, @YES);
      }
    } else {
      Bad(@"unknown workspace request");
    }
    return ARDIA_BRIDGE_OK;
  });
}

namespace {

dispatch_queue_t WorkspaceOpenQueue() {
  static dispatch_queue_t queue;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    queue = dispatch_queue_create("dev.ardia.workspace-open",
                                  dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0));
  });
  return queue;
}

void CompleteOpen(uint64_t request, bool opened) {
  Complete(request, ARDIA_COMPLETION_OK, @{@"opened" : @(opened)}, nil);
}

}

extern "C" ArdiaBridgeStatus ardia_bridge_workspace_open(const char *json, uint64_t request) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSDictionary *spec = Parse(json);
    NSString *op = OptStr(spec, @"op");
    NSURL *url = nil;
    if ([op isEqualToString:@"openUrl"]) {
      url = [NSURL URLWithString:Str(spec, @"url")];
      if (!url.scheme.length) Bad(@"that isn't a URL");
    } else if ([op isEqualToString:@"openPath"]) {
      url = [NSURL fileURLWithPath:Str(spec, @"path")];
    } else {
      Bad(@"unknown workspace request");
    }
    if (Background()) {
      NSLog(@"[ardia-engine] background: %@ not opened", url.isFileURL ? @"file" : url.scheme);
      CompleteOpen(request, false);
      return ARDIA_BRIDGE_OK;
    }
    const uint64_t opening = request;
    dispatch_async(WorkspaceOpenQueue(), ^{
      @try {
        [NSWorkspace.sharedWorkspace openURL:url
                               configuration:[NSWorkspaceOpenConfiguration configuration]
                           completionHandler:^(NSRunningApplication *, NSError *error) {
                             if (error) NSLog(@"[ardia-engine] open failed: %@ %ld", error.domain, (long)error.code);
                             CompleteOpen(opening, error == nil);
                           }];
      } @catch (NSException *exception) {
        NSLog(@"[ardia-engine] open failed: %@", exception.name);
        CompleteOpen(opening, false);
      }
    });
    return ARDIA_BRIDGE_OK;
  });
}

@interface ABAppEvents : NSObject
@property(nonatomic) bool urls;
@property(nonatomic) bool reopens;
- (void)getURL:(NSAppleEventDescriptor *)event withReply:(NSAppleEventDescriptor *)reply;
- (void)openDocuments:(NSAppleEventDescriptor *)event withReply:(NSAppleEventDescriptor *)reply;
- (void)reopen:(NSAppleEventDescriptor *)event withReply:(NSAppleEventDescriptor *)reply;
- (void)install;
@end

namespace {

NSArray<NSString *> *DocumentURLs(NSAppleEventDescriptor *event) {
  NSAppleEventDescriptor *direct = [event paramDescriptorForKeyword:keyDirectObject];
  if (!direct) return @[];
  NSMutableArray<NSString *> *urls = [NSMutableArray array];
  const NSInteger count = direct.descriptorType == typeAEList ? direct.numberOfItems : 1;
  for (NSInteger index = 1; index <= count; index++) {
    NSAppleEventDescriptor *item = direct.descriptorType == typeAEList ? [direct descriptorAtIndex:index] : direct;
    NSAppleEventDescriptor *file = [item coerceToDescriptorType:typeFileURL];
    NSData *data = file.data;
    NSString *text = data.length ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
    NSURL *url = text.length ? [NSURL URLWithString:text] : nil;
    if (url.isFileURL && url.absoluteString.length) [urls addObject:url.absoluteString];
  }
  return urls;
}

}

@implementation ABAppEvents

- (void)install {
  NSAppleEventManager *manager = NSAppleEventManager.sharedAppleEventManager;
  if (_urls) {
    [manager setEventHandler:self andSelector:@selector(getURL:withReply:) forEventClass:kInternetEventClass andEventID:kAEGetURL];
    [manager setEventHandler:self andSelector:@selector(openDocuments:withReply:) forEventClass:kCoreEventClass andEventID:kAEOpenDocuments];
  }
  if (_reopens)
    [manager setEventHandler:self andSelector:@selector(reopen:withReply:) forEventClass:kCoreEventClass andEventID:kAEReopenApplication];
  if (_urls) app_delegate::Install();
}

- (void)getURL:(NSAppleEventDescriptor *)event withReply:(NSAppleEventDescriptor *)reply {
  NSString *url = [event paramDescriptorForKeyword:keyDirectObject].stringValue;
  if (!url.length) return;
  [self open:@[ url ] from:event];
}

- (void)openDocuments:(NSAppleEventDescriptor *)event withReply:(NSAppleEventDescriptor *)reply {
  NSArray<NSString *> *urls = DocumentURLs(event);
  if (urls.count) [self open:urls from:event];
}

- (void)open:(NSArray<NSString *> *)urls from:(NSAppleEventDescriptor *)event {
  NSMutableDictionary *opened = [@{@"event" : @"openUrls", @"urls" : urls} mutableCopy];
  pid_t pid = 0;
  NSData *token = [event attributeDescriptorForKeyword:keySenderAuditTokenAttr].data;
  if (token.length == sizeof(audit_token_t)) {
    audit_token_t audit;
    memcpy(&audit, token.bytes, sizeof audit);
    pid = (pid_t)audit.val[5];
  }
  if (pid <= 0) pid = [event attributeDescriptorForKeyword:keySenderPIDAttr].int32Value;
  if (pid > 0) {
    NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
    NSString *name = app.localizedName;
    char process[2 * MAXCOMLEN + 1] = {};
    if (!name.length && proc_name(pid, process, sizeof process) > 0) name = @(process);
    if (app.bundleIdentifier.length) opened[@"bundleId"] = app.bundleIdentifier;
    if (name.length) opened[@"appName"] = name;
  }
  Emit(opened);
}

- (void)reopen:(NSAppleEventDescriptor *)event withReply:(NSAppleEventDescriptor *)reply {
  Emit(@{@"event" : @"reopen"});
}

@end

extern "C" ArdiaBridgeStatus ardia_bridge_install_app_events(bool urls, bool reopen) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    static ABAppEvents *handler = [ABAppEvents new];
    static bool watchingLaunch = false;
    handler.urls = handler.urls || urls;
    handler.reopens = handler.reopens || reopen;
    [handler install];
    if (!watchingLaunch && !(NSApp && NSApp.running)) {
      watchingLaunch = true;
      __block id observer = [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationWillFinishLaunchingNotification
                                                                            object:nil
                                                                             queue:nil
                                                                        usingBlock:^(NSNotification *) {
                                                                          [handler install];
                                                                          [NSNotificationCenter.defaultCenter removeObserver:observer];
                                                                          observer = nil;
                                                                        }];
    }
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_set_handoff(void *window, const char *url, const char *title) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSWindow *target = (__bridge NSWindow *)window;
    if (!target) return ARDIA_BRIDGE_BAD_ARGUMENT;
    NSString *link = Text(url);
    NSURL *page = link ? [NSURL URLWithString:link] : nil;
    NSString *scheme = page.scheme.lowercaseString;
    const bool web = [scheme isEqualToString:@"http"] || [scheme isEqualToString:@"https"];
    if (!web || Background()) {
      [target.userActivity invalidate];
      target.userActivity = nil;
      return ARDIA_BRIDGE_OK;
    }
    if ([target.userActivity.webpageURL isEqual:page]) {
      target.userActivity.title = Text(title);
      return ARDIA_BRIDGE_OK;
    }
    [target.userActivity invalidate];
    NSUserActivity *activity = [[NSUserActivity alloc] initWithActivityType:NSUserActivityTypeBrowsingWeb];
    activity.webpageURL = page;
    activity.title = Text(title);
    activity.eligibleForHandoff = YES;
    target.userActivity = activity;
    if (target.isKeyWindow) [activity becomeCurrent];
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_hosted_hooks_install(const ArdiaHostedWindowHooks *hooks) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!hooks || hooks->size < sizeof(ArdiaHostedWindowHooks) || !hooks->send_event || !hooks->key_down ||
        !hooks->make_first_responder || !hooks->perform_key_equivalent)
      return ARDIA_BRIDGE_BAD_ARGUMENT;
    if (hosted::Active()) return hosted::SameHooks(hosted::gHooks, *hooks) ? ARDIA_BRIDGE_OK : ARDIA_BRIDGE_ALREADY_RUNNING;
    hosted::gHooks = *hooks;
    hosted::gHooks.size = sizeof(ArdiaHostedWindowHooks);
    hosted::gActive.store(true, std::memory_order_release);
    for (ArdiaCoreWindow *window in [Windows() liveObjects]) hosted::AttachIfActive(window.window);
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_hosted_hooks_remove(uint64_t *restored) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    for (NSWindow *window in hosted::Attached().allObjects) hosted::Detach(window);
    [hosted::Attached() removeAllObjects];
    hosted::gActive.store(false, std::memory_order_release);
    hosted::gHooks = {};
    const uint64_t count = hosted::RestoreAll();
    if (restored) *restored = count;
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_style_browser_window(void *window) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSWindow *target = (__bridge NSWindow *)window;
    if (![target isKindOfClass:NSWindow.class]) return ARDIA_BRIDGE_BAD_ARGUMENT;
    StyleBrowserWindow(target);
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" bool ardia_bridge_hosted_hooks_installed(void) {
  return hosted::Active();
}

extern "C" ArdiaBridgeStatus ardia_bridge_hosted_window_attach(void *window) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!window) return ARDIA_BRIDGE_BAD_ARGUMENT;
    return hosted::Attach((__bridge NSWindow *)window);
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_hosted_window_attach_engine(uint64_t windowId) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    if (!hosted::Active()) return ARDIA_BRIDGE_NO_HOST;
    ArdiaCoreWindow *window = [Windows() objectFor:windowId];
    if (!window || !window.window) return ARDIA_BRIDGE_UNKNOWN_WINDOW;
    return hosted::Attach(window.window);
  });
}

extern "C" ArdiaBridgeStatus ardia_bridge_hosted_window_detach(void *window) {
  return Guarded([&]() -> ArdiaBridgeStatus {
    NSWindow *target = (__bridge NSWindow *)window;
    if (![target isKindOfClass:NSWindow.class]) return ARDIA_BRIDGE_BAD_ARGUMENT;
    hosted::Detach(target);
    return ARDIA_BRIDGE_OK;
  });
}

extern "C" bool ardia_bridge_hosted_window_attached(void *window) {
  if (!window || !NSThread.isMainThread) return false;
  return objc_getAssociatedObject((__bridge id)window, hosted::kHostedClassKey) != nil;
}

extern "C" uint64_t ardia_bridge_hosted_window_count(void) {
  if (!NSThread.isMainThread) return 0;
  @autoreleasepool {
    return hosted::Attached().allObjects.count;
  }
}

@interface ABTestPopupTab : NSObject
@property(nonatomic, weak) id delegate;
@property(nonatomic) BOOL loading;
@end

@implementation ABTestPopupTab
@end

@interface ABTestPopupCoreWindow : NSObject
@property(nonatomic, strong) id window;
@end

@implementation ABTestPopupCoreWindow
@end

namespace {

struct PopupExternalAskTestState {
  NSMutableArray<NSString *> *begun;
  NSMutableArray<NSString *> *ended;
  NSMutableArray<NSDictionary<NSString *, id> *> *resolved;
  void (^last_completion)(BOOL open, BOOL remember);
};

PopupExternalAskTestState *g_popup_test_state = nullptr;

id RecordBeginSheet(NSDictionary<NSString *, id> *request, id, void (^completion)(BOOL open, BOOL remember)) {
  NSString *requestId = OptStr(request, @"id") ?: @"";
  [g_popup_test_state->begun addObject:requestId];
  g_popup_test_state->last_completion = [completion copy];
  return requestId;
}

void RecordEndSheet(id sheet, id) {
  if ([sheet isKindOfClass:NSString.class]) [g_popup_test_state->ended addObject:(NSString *)sheet];
}

void RecordResolveExternalApp(NSString *requestId, BOOL open, BOOL remember) {
  [g_popup_test_state->resolved addObject:@{
    @"id" : requestId ?: @"",
    @"open" : @(open),
    @"remember" : @(remember),
  }];
}

BOOL HasDecline(NSArray<NSDictionary<NSString *, id> *> *resolved, NSString *requestId) {
  for (NSDictionary<NSString *, id> *entry in resolved) {
    if ([entry[@"id"] isEqualToString:requestId] && ![entry[@"open"] boolValue] && ![entry[@"remember"] boolValue]) {
      return YES;
    }
  }
  return NO;
}

}

extern "C" bool ardia_bridge_test_popup_external_ask_commit_cleanup(char **out_error) {
  @autoreleasepool {
    PopupExternalAskTestState state = {
      [NSMutableArray array],
      [NSMutableArray array],
      [NSMutableArray array],
      nil,
    };
    PopupExternalAppTestHooks hooks = {RecordBeginSheet, RecordEndSheet, RecordResolveExternalApp};
    g_popup_test_state = &state;
    g_popup_external_app_test_hooks = &hooks;
    ABPopupWindow *popup = nil;
    ABTestPopupTab *tab = [ABTestPopupTab new];
    auto fail = [&](const char *message) -> bool {
      if (popup) [PopupWindows() removeObject:popup];
      [UnclaimedExternalAsks() removeObjectForKey:(ArdiaCoreTab *)tab];
      g_popup_external_app_test_hooks = nullptr;
      g_popup_test_state = nullptr;
      if (out_error) *out_error = strdup(message);
      return false;
    };

    [TabDelegate() tab:(ArdiaCoreTab *)tab
        externalAppRequest:@{@"id" : @"early-1", @"app" : @"Zoom", @"title" : @"Open Zoom?"}];
    if ([[UnclaimedExternalAsks() objectForKey:(ArdiaCoreTab *)tab] count] != 1) {
      return fail("early ask was not buffered before popup was shown");
    }
    [TabDelegate() tabDidCommitDocument:(ArdiaCoreTab *)tab];
    if ([UnclaimedExternalAsks() objectForKey:(ArdiaCoreTab *)tab] != nil) {
      return fail("document commit did not clear buffered early asks");
    }
    if (!HasDecline(state.resolved, @"early-1")) {
      return fail("document commit did not decline buffered early ask");
    }

    ABTestPopupCoreWindow *coreWindow = [ABTestPopupCoreWindow new];
    coreWindow.window = [NSObject new];
    popup = [ABPopupWindow new];
    [popup setValue:coreWindow forKey:@"_coreWindow"];
    [popup setValue:tab forKey:@"_tab"];
    [popup setValue:@YES forKey:@"_shown"];
    [PopupWindows() addObject:popup];

    [TabDelegate() tab:(ArdiaCoreTab *)tab
        externalAppRequest:@{@"id" : @"sheet-1", @"app" : @"Zoom", @"title" : @"Open Zoom?"}];
    [TabDelegate() tab:(ArdiaCoreTab *)tab
        externalAppRequest:@{@"id" : @"sheet-2", @"app" : @"Slack", @"title" : @"Open Slack?"}];
    if (![state.begun isEqualToArray:@[ @"sheet-1" ]]) {
      return fail("popup did not present the first ask while queueing the second");
    }
    void (^staleCompletion)(BOOL, BOOL) = state.last_completion;

    [TabDelegate() tabDidCommitDocument:(ArdiaCoreTab *)tab];
    if (![state.ended isEqualToArray:@[ @"sheet-1" ]]) {
      return fail("document commit did not end the active popup sheet");
    }
    if (!HasDecline(state.resolved, @"sheet-1") || !HasDecline(state.resolved, @"sheet-2")) {
      return fail("document commit did not decline both active and queued popup asks");
    }
    const NSUInteger resolvedAfterCommit = state.resolved.count;
    if (staleCompletion) staleCompletion(YES, YES);
    if (state.resolved.count != resolvedAfterCommit || state.begun.count != 1) {
      return fail("late sheet completion after commit triggered extra resolve or queued sheet");
    }

    [PopupWindows() removeObject:popup];
    [UnclaimedExternalAsks() removeObjectForKey:(ArdiaCoreTab *)tab];
    g_popup_external_app_test_hooks = nullptr;
    g_popup_test_state = nullptr;
    return true;
  }
}
