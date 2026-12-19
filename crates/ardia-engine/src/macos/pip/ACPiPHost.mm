#import "ArdiaPictureInPictureInternal.h"
#include "ArdiaAutoPictureInPictureHold.h"

#include <os/lock.h>

#include <cstdlib>
#include <cstring>

void ACPiPEmit(NSDictionary *event);
uint64_t ACPiPTabIdent(ArdiaCoreTab *tab);
extern "C" bool ardia_bridge_background_guard_installed(void);

namespace {

const void *const kSourceKey = &kSourceKey;
constexpr NSTimeInterval kQuietHideDelay = 0.3;
constexpr NSTimeInterval kMountCheckDelay = 0.05;
constexpr NSUInteger kMountChecks = 40;
constexpr NSTimeInterval kRequestEntryWait = 1.0;

os_unfair_lock gConsentEpochLock = OS_UNFAIR_LOCK_INIT;
NSString *gConsentEpoch = @"";
BOOL gAutoPictureInPicture = YES;

NSString *ConsentEpoch() {
  os_unfair_lock_lock(&gConsentEpochLock);
  NSString *epoch = gConsentEpoch;
  os_unfair_lock_unlock(&gConsentEpochLock);
  return epoch;
}

BOOL EnvironmentFlag(const char *name) {
  const char *value = getenv(name);
  return value && *value && strcmp(value, "0") != 0;
}

NSHashTable<ACPiPSource *> *LiveSources() {
  static NSHashTable *sources = [NSHashTable weakObjectsHashTable];
  return sources;
}

BOOL WindowSeen(NSWindow *window) {
  if (!window || !window.visible || window.miniaturized) return NO;
  if (ardia_host::Background()) return YES;
  return (window.occlusionState & NSWindowOcclusionStateVisible) != 0;
}

BOOL KeyWindowIsOrBelongsTo(NSWindow *window) {
  if (!window) return NO;
  for (NSWindow *key = NSApp.keyWindow; key; key = key.parentWindow ?: key.sheetParent)
    if (key == window) return YES;
  return NO;
}

void WatchSight();

}

extern "C" bool ardia_pip_user_in_another_app(void) { return !NSApp.isActive || ardia_pip::ActiveOnlyForPictureInPicture(); }

extern "C" bool ardia_pip_is_video_window(void *_Nullable window) {
  return window && [ArdiaPiPController forWindow:(__bridge NSWindow *)window] != nil;
}

extern "C" bool ardia_pip_window_is_key(void) {
  return NSApp.isActive && ardia_pip_is_video_window((__bridge void *)NSApp.keyWindow);
}

extern "C" bool ardia_pip_consume_activation(void) { return ardia_pip::ConsumeBackToTabActivation(); }

extern "C" void ardia_bridge_set_consent_epoch(const char *epoch) {
  NSString *copied = epoch ? [NSString stringWithUTF8String:epoch] ?: @"" : @"";
  os_unfair_lock_lock(&gConsentEpochLock);
  gConsentEpoch = copied;
  os_unfair_lock_unlock(&gConsentEpochLock);
}

@implementation ACPiPStamp

+ (instancetype)begin {
  ACPiPStamp *stamp = [[ACPiPStamp alloc] init];
  stamp->_epoch = [ConsentEpoch() copy];
  return stamp;
}

- (NSDictionary *)onto:(NSDictionary *)payload {
  NSMutableDictionary *stamped = [payload mutableCopy] ?: [NSMutableDictionary dictionary];
  stamped[@"epoch"] = _epoch ?: @"";
  return stamped;
}

@end

@implementation ACPiPLaunch

+ (ACPiPLaunch *)shared {
  static ACPiPLaunch *shared = [[ACPiPLaunch alloc] init];
  return shared;
}

- (BOOL)testInstance {
  return EnvironmentFlag("ARDIA_DATA_DIR") && ardia_host::Background();
}

- (NSString *)dataDirectory {
  const char *value = getenv("ARDIA_DATA_DIR");
  return value && *value ? @(value) : nil;
}

- (NSString *)testValue:(NSString *)name {
  return nil;
}

- (BOOL)traced:(NSString *)name {
  const char *value = getenv("ARDIA_TRACE");
  if (!value || !*value) return NO;
  return [[@(value) componentsSeparatedByString:@","] containsObject:name];
}

@end

@implementation ACPiPSource {
  BOOL _hostShown;
  __weak NSWindow *_shownWindow;
  __weak NSWindow *_keyBeforeHide;
  __weak NSWindow *_pipWindow;
  BOOL _reported;
  BOOL _mountWaitOver;
  BOOL _openedByUser;
  BOOL _appAsked;
  BOOL _appAskedOnShownTab;
  BOOL _toldChromeShown;
  BOOL _hiddenWithAutoOn;
  NSUInteger _sightTurn;
  NSUInteger _mountTurn;
  NSMutableOrderedSet<NSString *> *_mediaFrames;
  __weak ArdiaPiPOverlay *_captionOverlay;
  NSString *_captionSession;
  NSString *_captionFrame;
  NSString *_captionText;
  ardia_auto_pip::Hold _hold;
}

+ (instancetype)existingForTab:(ArdiaCoreTab *)tab {
  return tab ? objc_getAssociatedObject(tab, kSourceKey) : nil;
}

+ (instancetype)forTab:(ArdiaCoreTab *)tab {
  if (!tab) return nil;
  ACPiPSource *source = [self existingForTab:tab];
  if (source) return source;
  source = [[ACPiPSource alloc] init];
  source.tab = tab;
  source->_seenByUser = NO;
  source->_mediaFrames = [NSMutableOrderedSet orderedSet];
  objc_setAssociatedObject(tab, kSourceKey, source, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  [LiveSources() addObject:source];
  return source;
}

- (void)refreshCaptionStyle {
  ArdiaPiPOverlay *overlay = _captionOverlay;
  overlay.needsLayout = YES;
  overlay.needsDisplay = YES;
}

- (uint64_t)browserId {
  return (uint64_t)(uintptr_t)(__bridge void *)self.tab;
}

- (BOOL)leftAppInPictureInPicture {
  return !NSApp.isActive;
}

- (void)emit:(NSString *)name payload:(NSDictionary *)payload {
  ArdiaCoreTab *tab = self.tab;
  if (!tab) return;
  if ([name isEqualToString:@"activateRequest"]) {
    ACPiPEmit(@{@"event" : @"activation", @"tab" : @(ACPiPTabIdent(tab)), @"reason" : payload[@"reason"] ?: @"pictureInPicture", @"fromOtherApp" : @([payload[@"fromOtherApp"] boolValue])});
    return;
  }
  ACPiPEmit(@{@"event" : @"pipActivity", @"tab" : @(ACPiPTabIdent(tab)), @"name" : name ?: @"", @"payload" : payload ?: @{}});
}

- (void)exitPictureInPicture {
  [self.tab exitPictureInPicture];
}

- (NSString *)captionCommand:(BOOL)watch {
  NSString *action = watch ? @"watchPictureInPictureCaptions" : @"stopPictureInPictureCaptions";
  return [NSString stringWithFormat:@"{\"action\":\"%@\",\"session\":\"%@\"}", action, _captionSession];
}

- (void)attachCaptionOverlay:(ArdiaPiPOverlay *)overlay {
  if (!_captionSession) return;
  if (_captionOverlay != overlay) [_captionOverlay setCaptionText:@""];
  _captionOverlay = overlay;
  [overlay setCaptionText:_captionText ?: @""];
}

- (void)displayCaption:(NSString *)text {
  _captionText = text;
  if (!text.length) _captionFrame = nil;
  [_captionOverlay setCaptionText:text];
}

- (void)watchCaptions:(BOOL)watch {
  if (watch == (_captionSession != nil)) return;
  if (watch) _captionSession = NSUUID.UUID.UUIDString;
  NSString *json = [self captionCommand:watch];
  if (!watch) {
    _captionSession = nil;
    [self displayCaption:@""];
    _captionOverlay = nil;
  }
  [self.tab callPage:@"media" json:json];
  for (NSString *frame in _mediaFrames.array)
    if ([self.tab hasLiveFrame:frame]) [self.tab callFrame:frame kind:@"media" json:json];
}

- (void)receiveCaptions:(NSString *)json frame:(NSString *)frame main:(BOOL)main {
  if (!_captionSession || !_inPictureInPicture || _showsDocument || !json.length || json.length > 8192) return;
  NSString *sender = main ? @"" : frame;
  if (_captionFrame && ![_captionFrame isEqual:sender]) return;
  if (!main && (![_mediaFrames containsObject:frame] || ![self.tab hasLiveFrame:frame])) return;
  NSData *data = [json dataUsingEncoding:NSUTF8StringEncoding];
  NSDictionary *message = data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
  if (![message isKindOfClass:NSDictionary.class] || ![_captionSession isEqual:message[@"session"]]) return;
  NSString *text = message[@"text"];
  if (![text isKindOfClass:NSString.class] || text.length > 1024 || [_captionText isEqual:text]) return;
  _captionFrame = sender;
  [self displayCaption:text];
}

- (void)noteMediaFrame:(NSString *)frame main:(BOOL)main {
  if (main || !frame.length || [_mediaFrames containsObject:frame]) return;
  if (_mediaFrames.count == 16) {
    NSString *old = _mediaFrames.firstObject;
    if (_captionSession && [self.tab hasLiveFrame:old])
      [self.tab callFrame:old kind:@"media" json:[self captionCommand:NO]];
    if ([_captionFrame isEqual:old]) [self displayCaption:@""];
    [_mediaFrames removeObjectAtIndex:0];
  }
  [_mediaFrames addObject:frame];
  if (_captionSession && [self.tab hasLiveFrame:frame])
    [self.tab callFrame:frame kind:@"media" json:[self captionCommand:YES]];
}

- (void)seekPictureInPictureBy:(double)seconds {
  ArdiaCoreTab *tab = self.tab;
  if (!tab) return;
  NSData *data = [NSJSONSerialization dataWithJSONObject:@{@"action" : @"seekPictureInPictureBy", @"seconds" : @(seconds)} options:0 error:nil];
  NSString *json = data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
  if (!json) return;
  [tab callPage:@"media" json:json];
  for (NSString *frame in _mediaFrames.array)
    if ([tab hasLiveFrame:frame]) [tab callFrame:frame kind:@"media" json:json];
}

- (void)setHostShown:(BOOL)shown {
  if (shown) {
    _keyBeforeHide = nil;
  } else if (_hostShown && !_inPictureInPicture && NSApp.isActive && NSApp.keyWindow == _shownWindow) {
    _keyBeforeHide = _shownWindow;
  }
  _hostShown = shown;
  WatchSight();
  [self reconsiderSightForHost:YES];
}

- (BOOL)raisePictureInPicture {
  if (!_inPictureInPicture) return NO;
  NSWindow *window = _pipWindow;
  if (window && !ardia_host::Background()) {
    [[ArdiaPiPController forWindow:window] unstash];
    [window orderFront:nil];
  }
  return YES;
}

- (void)keepBrowserKeyOnEntry:(NSWindow *)pip {
  _pipWindow = pip;
  NSWindow *browser = _keyBeforeHide;
  _keyBeforeHide = nil;
  if (!browser || !NSApp.isActive || NSApp.keyWindow != pip || NSApp.modalWindow || ardia_host::Background()) return;
  if (!browser.visible || browser.miniaturized || browser.attachedSheet || ardia_pip::PressHeldOverPictureInPicture()) return;
  NSEvent *event = NSApp.currentEvent;
  if (event.window == pip && (event.type == NSEventTypeLeftMouseDown || event.type == NSEventTypeLeftMouseUp)) return;
  [browser makeKeyWindow];
}

- (BOOL)seenNow {
  return _hostShown && WindowSeen(self.tab.view.window);
}

- (BOOL)backOnTab {
  return self.seenNow && !ardia_pip_user_in_another_app() && !ardia_pip::SightWaitsForFocus() && KeyWindowIsOrBelongsTo(self.tab.view.window);
}

- (BOOL)heldUntilBack {
  return _hold.held;
}

- (void)holdAutoPictureInPictureAfterEnd:(BOOL)appAsked {
  if (!_hold.ended(appAsked, _seenByUser)) return;
  ardia_pip::NoteGesture(@"pip held until back: closed while the user was away");
  [self emit:@"autoPictureInPictureKept" payload:[ACPiPStamp.begin onto:@{@"reason" : @"closedWhileAway"}]];
}

- (void)setInPictureInPicture:(BOOL)active {
  if (active != _inPictureInPicture) _pictureInPictureSession++;
  if (active && !_inPictureInPicture) _openedByUser = self.seenNow || _appAsked || !_hiddenWithAutoOn;
  if (active) [self noteAppAsked:NO];
  if (!active || _requestStamp) _keyBeforeHide = nil;
  if (!active) _pipWindow = nil;
  _inPictureInPicture = active;
}

- (void)noteAppAsked:(BOOL)asked {
  _appAsked = asked;
  _appAskedOnShownTab = asked && _toldChromeShown;
}

- (void)tellChromeShown:(BOOL)shown {
  _hiddenWithAutoOn = !shown && gAutoPictureInPicture;
  if (_hiddenWithAutoOn && _appAskedOnShownTab) _requestStamp = nil;
  if (shown || _appAskedOnShownTab) [self noteAppAsked:NO];
  _toldChromeShown = shown;
  [self.tab noteShownByHost:shown];
}

- (void)awaitMount:(NSUInteger)checks {
  const NSUInteger turn = ++_mountTurn;
  __weak ACPiPSource *weakSelf = self;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kMountCheckDelay * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
    ACPiPSource *source = weakSelf;
    if (!source || source->_mountTurn != turn || !source->_hostShown) return;
    if (source.tab.view.window || checks <= 1) {
      source->_mountWaitOver = YES;
      return [source reconsiderSightForHost:YES];
    }
    [source awaitMount:checks - 1];
  });
}

- (void)reconsiderSight {
  [self reconsiderSightForHost:NO];
}

- (void)reconsiderSightForHost:(BOOL)hostChanged {
  ArdiaCoreTab *tab = self.tab;
  if (!tab) return;
  if (_hostShown && tab.view.window) _shownWindow = tab.view.window;
  if (_keyBeforeHide) {
    NSWindow *key = NSApp.keyWindow;
    if (!NSApp.isActive || (key && key != _keyBeforeHide && !ACPiPIsChromeFramelessWindow(key))) _keyBeforeHide = nil;
  }
  if (!_hostShown || tab.view.window) _mountWaitOver = NO;
  if (_hostShown && !tab.view.window && !_mountWaitOver) return [self awaitMount:kMountChecks];
  if (!hostChanged && ardia_pip::SightWaitsForFocus()) return;
  const BOOL seen = self.seenNow;
  const bool wasHeld = _hold.held;
  if (!_hold.tellsChrome(self.backOnTab)) {
    _seenByUser = seen;
    return;
  }
  if (wasHeld) {
    ardia_pip::NoteGesture(@"pip hold released: the user is back on the tab");
    _reported = NO;
  }
  if (_reported && seen == _seenByUser) return;
  _reported = YES;
  _seenByUser = seen;
  const NSUInteger turn = ++_sightTurn;
  if (seen) {
    [self tellChromeShown:YES];
    if (_inPictureInPicture && _openedByUser) {
      ardia_pip::NoteGesture(@"pip kept open: the user opened it");
    } else if (_inPictureInPicture) {
      ardia_pip::NoteGesture(@"pip exit requested: the user sees the tab again");
      [tab exitPictureInPicture];
    }
    return;
  }
  if (tab.audible || !_hostShown) {
    [self tellChromeShown:NO];
    return;
  }
  __weak ACPiPSource *weakSelf = self;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kQuietHideDelay * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
    ACPiPSource *source = weakSelf;
    if (!source || source->_sightTurn != turn || source->_seenByUser || source->_hold.held) return;
    [source tellChromeShown:NO];
  });
}

@end

namespace {

void ReconsiderAll() {
  for (ACPiPSource *source in LiveSources().allObjects) [source reconsiderSight];
}

void WatchSight() {
  static BOOL watching;
  if (watching) return;
  watching = YES;
  NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
  for (NSNotificationName name in @[
         NSWindowDidChangeOcclusionStateNotification, NSWindowDidMiniaturizeNotification, NSWindowDidDeminiaturizeNotification,
         NSApplicationDidHideNotification, NSApplicationDidUnhideNotification, NSApplicationDidBecomeActiveNotification,
         NSApplicationDidResignActiveNotification, NSWindowDidBecomeKeyNotification, NSWindowDidResignKeyNotification
       ])
    [center addObserverForName:name object:nil queue:nil usingBlock:^(NSNotification *) {
      ReconsiderAll();
    }];
}

}

namespace ardia_host {

BOOL Background() {
  static const BOOL background = EnvironmentFlag("ARDIA_BACKGROUND");
  return background || ardia_bridge_background_guard_installed();
}

void NotePointer(NSEvent *event, NSString *why) {}

void LogActivation(NSString *what) {
  NSLog(@"[ardia-engine] background: %@", what);
}

void ReconsiderSight(NSWindow *window) {
  for (ACPiPSource *source in LiveSources().allObjects)
    if (!window || source.tab.view.window == window) [source reconsiderSight];
}

}

namespace ardia_pip {

static NSDictionary *captionPreferences;

NSDictionary *CaptionPreferences() {
  if (!captionPreferences)
    captionPreferences = @{@"size" : @100, @"opacity" : @76, @"weight" : @"medium", @"position" : @"bottom", @"lines" : @2};
  return captionPreferences;
}

void SetCaptionPreferences(NSDictionary *preferences) {
  NSDictionary *style = [preferences dictionaryWithValuesForKeys:@[@"size", @"opacity", @"weight", @"position", @"lines"]];
  for (NSString *key in @[@"size", @"opacity", @"lines"])
    if (![style[key] isKindOfClass:NSNumber.class]) return;
  NSInteger size = [style[@"size"] integerValue], opacity = [style[@"opacity"] integerValue], lines = [style[@"lines"] integerValue];
  if (size < 75 || size > 140 || opacity < 0 || opacity > 100 || lines < 1 || lines > 3 ||
      ![@[@"regular", @"medium", @"bold"] containsObject:style[@"weight"]] ||
      ![@[@"top", @"bottom"] containsObject:style[@"position"]] || [style isEqual:CaptionPreferences()]) return;
  captionPreferences = style;
  for (ACPiPSource *source in LiveSources().allObjects) [source refreshCaptionStyle];
}

void Install() {
  static BOOL installed;
  if (installed) return;
  installed = YES;
  [ArdiaPiPController installWorkspaceHooks];
  [ArdiaPiPController installPlacementHooks];
}

void NoteAutoPictureInPicture(BOOL enabled) { gAutoPictureInPicture = enabled; }

void NoteHostShown(ArdiaCoreTab *tab, BOOL shown) {
  if (!tab) return;
  [[ACPiPSource forTab:tab] setHostShown:shown];
}

void NoteMediaFrame(ArdiaCoreTab *tab, NSString *frame, BOOL main) {
  [[ACPiPSource existingForTab:tab] noteMediaFrame:frame main:main];
}

void TabChangedPictureInPicture(ArdiaCoreTab *tab, NSDictionary *state) {
  ACPiPSource *source = [ACPiPSource forTab:tab];
  if (!source) return;
  const BOOL active = [state[@"active"] boolValue];
  const BOOL document = [state[@"kind"] isEqual:@"document"];
  if (!active && source.inPictureInPicture) [source holdAutoPictureInPictureAfterEnd:[state[@"closedBy"] isEqual:@"app"]];
  if (!active || document) [source watchCaptions:NO];
  [source setInPictureInPicture:active];
  source.showsDocument = active && document;
  NoteGesture(@"pip %@ kind=%@ by=%@ auto=%d appActive=%d seenByUser=%d", active ? @"opened" : @"closed", document ? @"document" : @"video",
              active ? @"-" : state[@"closedBy"] ?: @"unknown", [state[@"auto"] boolValue], NSApp.isActive, source.seenByUser);
  ACPiPStamp *stamp = source.requestStamp ?: ACPiPStamp.begin;
  if (active) source.requestStamp = nil;
  if (!active) {
    RefreshPinchesFromOtherApps();
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 300 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
      RefreshPinchesFromOtherApps();
    });
    return;
  }
  if (document) return DocumentEntered(source, stamp);
  [source watchCaptions:YES];
  WatchZoom();
  VideoEntered(source, [NSURL URLWithString:tab.url ?: @""].host ?: @"", stamp);
}

ACPiPStamp *BeginPictureInPictureRequest(ArdiaCoreTab *tab) {
  ACPiPStamp *stamp = ACPiPStamp.begin;
  ACPiPSource *source = [ACPiPSource forTab:tab];
  source.requestStamp = stamp;
  [source noteAppAsked:YES];
  return stamp;
}

void EndPictureInPictureRequest(ArdiaCoreTab *tab, ACPiPStamp *stamp, BOOL awaitingEntry) {
  __weak ACPiPSource *weakSource = [ACPiPSource existingForTab:tab];
  void (^forget)(void) = ^{
    ACPiPSource *source = weakSource;
    if (source && source.requestStamp == stamp) source.requestStamp = nil;
  };
  if (!awaitingEntry) {
    ACPiPSource *source = weakSource;
    if (source.requestStamp == stamp) [source noteAppAsked:NO];
    return forget();
  }
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kRequestEntryWait * NSEC_PER_SEC)), dispatch_get_main_queue(), forget);
}

BOOL TabRequestedActivationFor(ArdiaCoreTab *tab, BOOL chromePictureInPicture, BOOL *fromOtherApp) {
  *fromOtherApp = NO;
  ACPiPSource *source = [ACPiPSource existingForTab:tab];
  return source ? TabRequestedActivation(source, chromePictureInPicture, fromOtherApp) : NO;
}

}
