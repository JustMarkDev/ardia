#import <AppKit/AppKit.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#import <libproc.h>
#import <objc/runtime.h>
#import <os/lock.h>
#import <stdatomic.h>
#import <sys/resource.h>

@interface CATransaction (ACMarkPrivate)
+ (void)addCommitHandler:(void (^)(void))block forPhase:(unsigned int)phase;
@end

static FILE *gOut;

static void MarkAt(NSString *key, double at, NSInteger window) {
  @synchronized([NSFileHandle class]) {
    fprintf(gOut, "{\"%s\":%.1f,\"window\":%ld}\n", key.UTF8String, at, (long)window);
    fflush(gOut);
  }
}

static double NowMs(void) {
  return NSDate.date.timeIntervalSince1970 * 1000;
}

static void Mark(NSString *key, NSInteger window) {
  MarkAt(key, NowMs(), window);
}

static NSMutableSet<NSNumber *> *gShownWindows;
static os_unfair_lock gHookLock = OS_UNFAIR_LOCK_INIT;
static _Atomic(IMP) gSetDevice;
static _Atomic(IMP) gNextDrawable;
static _Atomic(IMP) gDrawablePresent;
static _Atomic(BOOL) gDrawablePresentReady;
static _Atomic(IMP) gPresentDrawable;
static _Atomic(BOOL) gPresentDrawableReady;

static NSInteger ClaimWindowForLayer(CAMetalLayer *layer) {
  id delegate = layer.delegate;
  NSInteger window = [delegate isKindOfClass:NSView.class] ? ((NSView *)delegate).window.windowNumber : 0;
  if (window <= 0) return 0;
  NSNumber *key = @(window);
  @synchronized(gShownWindows) {
    if ([gShownWindows containsObject:key]) return 0;
    [gShownWindows addObject:key];
  }
  return window;
}

static void MarkPresentedLayer(CAMetalLayer *layer) {
  if (!layer) return;
  if (NSThread.isMainThread) {
    NSInteger window = ClaimWindowForLayer(layer);
    if (window <= 0) return;
    Mark(@"content", window);
    [CATransaction addCommitHandler:^{ Mark(@"committed", window); } forPhase:2];
    return;
  }
  double contentAt = NowMs();
  [CATransaction addCommitHandler:^{
    double committedAt = NowMs();
    dispatch_async(dispatch_get_main_queue(), ^{
      NSInteger window = ClaimWindowForLayer(layer);
      if (window <= 0) return;
      MarkAt(@"content", contentAt, window);
      MarkAt(@"committed", committedAt, window);
    });
  } forPhase:2];
}

static void MarkedDrawablePresent(id<CAMetalDrawable> drawable, SEL selector) {
  CAMetalLayer *layer = [drawable conformsToProtocol:@protocol(CAMetalDrawable)] ? drawable.layer : nil;
  IMP original = atomic_load_explicit(&gDrawablePresent, memory_order_acquire);
  if (original) ((void (*)(id, SEL))original)(drawable, selector);
  MarkPresentedLayer(layer);
}

static void MarkedPresentDrawable(id<MTLCommandBuffer> buffer, SEL selector, id<MTLDrawable> drawable) {
  CAMetalLayer *layer = [drawable conformsToProtocol:@protocol(CAMetalDrawable)] ? ((id<CAMetalDrawable>)drawable).layer : nil;
  IMP original = atomic_load_explicit(&gPresentDrawable, memory_order_acquire);
  if (original) ((void (*)(id, SEL, id))original)(buffer, selector, drawable);
  MarkPresentedLayer(layer);
}

static void HookDrawableClass(Class cls) {
  if (!cls || atomic_load_explicit(&gDrawablePresentReady, memory_order_acquire)) return;
  os_unfair_lock_lock(&gHookLock);
  if (!atomic_load_explicit(&gDrawablePresentReady, memory_order_relaxed)) {
    Method method = class_getInstanceMethod(cls, @selector(present));
    if (method) {
      atomic_store_explicit(&gDrawablePresent, method_getImplementation(method), memory_order_release);
      method_setImplementation(method, (IMP)MarkedDrawablePresent);
      atomic_store_explicit(&gDrawablePresentReady, YES, memory_order_release);
    }
  }
  os_unfair_lock_unlock(&gHookLock);
}

static void HookCommandBufferForDevice(id<MTLDevice> device) {
  if (!device || atomic_load_explicit(&gPresentDrawableReady, memory_order_acquire)) return;
  id<MTLCommandQueue> queue = [device newCommandQueue];
  id<MTLCommandBuffer> buffer = [queue commandBuffer];
  Class cls = buffer ? object_getClass(buffer) : Nil;
  if (!cls) return;
  os_unfair_lock_lock(&gHookLock);
  if (!atomic_load_explicit(&gPresentDrawableReady, memory_order_relaxed)) {
    Method method = class_getInstanceMethod(cls, @selector(presentDrawable:));
    if (method) {
      atomic_store_explicit(&gPresentDrawable, method_getImplementation(method), memory_order_release);
      method_setImplementation(method, (IMP)MarkedPresentDrawable);
      atomic_store_explicit(&gPresentDrawableReady, YES, memory_order_release);
    }
  }
  os_unfair_lock_unlock(&gHookLock);
}

static void MarkedSetDevice(CAMetalLayer *layer, SEL selector, id<MTLDevice> device) {
  IMP original = atomic_load_explicit(&gSetDevice, memory_order_acquire);
  if (original) ((void (*)(CAMetalLayer *, SEL, id<MTLDevice>))original)(layer, selector, device);
  HookCommandBufferForDevice(device);
}

static id<CAMetalDrawable> MarkedNextDrawable(CAMetalLayer *layer, SEL selector) {
  IMP original = atomic_load_explicit(&gNextDrawable, memory_order_acquire);
  id<CAMetalDrawable> drawable = original ? ((id<CAMetalDrawable> (*)(CAMetalLayer *, SEL))original)(layer, selector) : nil;
  if (drawable) {
    HookDrawableClass(object_getClass(drawable));
    HookCommandBufferForDevice(layer.device);
  }
  return drawable;
}

#define TURN_CAPACITY 65536
static os_unfair_lock gTurnLock = OS_UNFAIR_LOCK_INIT;
static double gTurnStart[TURN_CAPACITY];
static float gTurnMs[TURN_CAPACITY];
static long gTurns;
static double gTurnBegan;
static char gTurnsPath[2048];

static void TurnObserved(CFRunLoopObserverRef observer, CFRunLoopActivity activity, void *info) {
  if (activity == kCFRunLoopAfterWaiting) {
    gTurnBegan = NowMs();
  } else if (activity == kCFRunLoopBeforeWaiting && gTurnBegan > 0) {
    const double began = gTurnBegan;
    const float elapsed = (float)(NowMs() - began);
    os_unfair_lock_lock(&gTurnLock);
    const long slot = gTurns % TURN_CAPACITY;
    gTurnStart[slot] = began;
    gTurnMs[slot] = elapsed;
    gTurns++;
    os_unfair_lock_unlock(&gTurnLock);
    gTurnBegan = 0;
  }
}

static void DumpTurns(void) {
  double *starts = malloc(sizeof(double) * TURN_CAPACITY);
  float *ms = malloc(sizeof(float) * TURN_CAPACITY);
  if (!starts || !ms) {
    free(starts);
    free(ms);
    return;
  }
  os_unfair_lock_lock(&gTurnLock);
  const long total = gTurns;
  const long count = total > TURN_CAPACITY ? TURN_CAPACITY : total;
  const long start = total - count;
  for (long i = 0; i < count; i++) {
    const long slot = (start + i) % TURN_CAPACITY;
    starts[i] = gTurnStart[slot];
    ms[i] = gTurnMs[slot];
  }
  os_unfair_lock_unlock(&gTurnLock);
  char tmp[2064];
  snprintf(tmp, sizeof tmp, "%s.tmp", gTurnsPath);
  FILE *out = fopen(tmp, "w");
  if (!out) {
    free(starts);
    free(ms);
    return;
  }
  for (long i = 0; i < count; i++) fprintf(out, "%.1f %.3f\n", starts[i], ms[i]);
  free(starts);
  free(ms);
  if (fclose(out) == 0) {
    if (rename(tmp, gTurnsPath) != 0) unlink(tmp);
  } else {
    unlink(tmp);
  }
}

static void RecordTurns(const char *dir) {
  snprintf(gTurnsPath, sizeof gTurnsPath, "%s/bench-turns.txt", dir);
  CFRunLoopObserverRef observer = CFRunLoopObserverCreate(NULL, kCFRunLoopAfterWaiting | kCFRunLoopBeforeWaiting, true, 0, TurnObserved, NULL);
  CFRunLoopAddObserver(CFRunLoopGetMain(), observer, kCFRunLoopCommonModes);
  signal(SIGUSR1, SIG_IGN);
  dispatch_source_t dump = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, SIGUSR1, 0, dispatch_get_global_queue(QOS_CLASS_UTILITY, 0));
  dispatch_source_set_event_handler(dump, ^{ DumpTurns(); });
  dispatch_resume(dump);
  static dispatch_source_t kept;
  kept = dump;
}

static double TimevalMs(struct timeval t) {
  return t.tv_sec * 1000.0 + t.tv_usec / 1000.0;
}

static void MarkPremain(void) {
  struct proc_bsdinfo info;
  struct rusage usage;
  if (proc_pidinfo(getpid(), PROC_PIDTBSDINFO, 0, &info, sizeof info) != (int)sizeof info || info.pbi_start_tvsec == 0) return;
  if (getrusage(RUSAGE_SELF, &usage) != 0) return;
  const double started = info.pbi_start_tvsec * 1000.0 + info.pbi_start_tvusec / 1000.0;
  const double now = NowMs();
  fprintf(gOut, "{\"premain\":%.1f,\"premainCpu\":%.1f,\"started\":%.1f}\n", now - started,
          TimevalMs(usage.ru_utime) + TimevalMs(usage.ru_stime), started);
  fflush(gOut);
}

static void MarkMetalFrames(void) {
  gShownWindows = [NSMutableSet set];
  HookDrawableClass(NSClassFromString(@"CAMetalDrawable"));
  Method setDevice = class_getInstanceMethod(CAMetalLayer.class, @selector(setDevice:));
  if (setDevice) {
    atomic_store_explicit(&gSetDevice, method_getImplementation(setDevice), memory_order_release);
    method_setImplementation(setDevice, (IMP)MarkedSetDevice);
  }
  Method nextDrawable = class_getInstanceMethod(CAMetalLayer.class, @selector(nextDrawable));
  if (nextDrawable) {
    atomic_store_explicit(&gNextDrawable, method_getImplementation(nextDrawable), memory_order_release);
    method_setImplementation(nextDrawable, (IMP)MarkedNextDrawable);
  }
}

__attribute__((constructor)) static void Start(void) {
  const char *dir = getenv("ARDIA_DATA_DIR");
  if (!dir) return;
  if (![NSBundle.mainBundle.bundlePath hasSuffix:@".app"] || [NSBundle.mainBundle.bundlePath containsString:@"Helper"]) return;
  gOut = fopen([NSString stringWithFormat:@"%s/bench-marks.jsonl", dir].UTF8String, "a");
  if (!gOut) return;
  MarkPremain();
  if (getenv("AC_MARK_METAL")) MarkMetalFrames();
  if (getenv("AC_BENCH_TURNS")) RecordTurns(dir);
  if (getenv("AC_BENCH_KEYLOG")) {
    [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskKeyDown handler:^NSEvent *(NSEvent *event) {
      double now = NSDate.date.timeIntervalSince1970 * 1000;
      fprintf(gOut, "{\"keydown\":%.1f,\"made\":%.1f,\"window\":%ld,\"char\":%d}\n", now,
              now - (NSProcessInfo.processInfo.systemUptime - event.timestamp) * 1000, (long)event.windowNumber, event.characters.length ? (int)[event.characters characterAtIndex:0] : 0);
      fflush(gOut);
      return event;
    }];
  }
  [NSNotificationCenter.defaultCenter addObserverForName:@"RCTContentDidAppearNotification" object:nil queue:nil
                                              usingBlock:^(NSNotification *note) {
    NSInteger window = [note.object isKindOfClass:NSView.class] ? ((NSView *)note.object).window.windowNumber : 0;
    Mark(@"content", window);
    if (NSThread.isMainThread) {
      [CATransaction addCommitHandler:^{ Mark(@"committed", window); } forPhase:2];
    } else {
      dispatch_async(dispatch_get_main_queue(), ^{
        [CATransaction addCommitHandler:^{ Mark(@"committed", window); } forPhase:2];
      });
    }
  }];
}
