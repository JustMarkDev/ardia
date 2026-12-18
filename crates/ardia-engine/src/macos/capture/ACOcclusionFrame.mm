#import "ACCapture.h"
#import "bridge.h"
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>

static NSTimeInterval captureDelay;
static constexpr NSTimeInterval kCaptureAfterCommit = 1;
static constexpr NSTimeInterval kReleaseAfterReturn = 4;

extern "C" void ardia_bridge_set_occlusion_preview_delay(uint32_t seconds) {
  captureDelay = seconds;
}

@interface NSWindow (ACPageVisibility)
- (BOOL)isOccluded;
@end

static BOOL PageOccluded(NSWindow *window) {
  return [window respondsToSelector:@selector(isOccluded)] && window.isOccluded;
}

static CGImageRef CreatePreview(CGImageRef image) {
  size_t width = CGImageGetWidth(image), height = CGImageGetHeight(image);
  const double scale = sqrt((640.0 * 1024) / (width * height));
  if (scale >= 1) return CGImageRetain(image);
  width = MAX(1, floor(width * scale));
  height = MAX(1, floor(height * scale));
  CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
  CGContextRef context = CGBitmapContextCreate(nullptr, width, height, 8, 0, space,
                                               kCGImageAlphaPremultipliedFirst | (CGBitmapInfo)kCGBitmapByteOrder32Little);
  CGColorSpaceRelease(space);
  if (!context) return nullptr;
  CGContextDrawImage(context, CGRectMake(0, 0, width, height), image);
  CGImageRef result = CGBitmapContextCreateImage(context);
  CGContextRelease(context);
  return result;
}

@interface ACOcclusionFrame : NSObject
@property(nonatomic, weak) ArdiaCoreTab *tab;
- (void)clear;
- (void)documentCommitted;
@end

@implementation ACOcclusionFrame {
  NSTimer *_timer;
  CALayer *_preview;
  NSUInteger _generation;
}

- (void)clear {
  ++_generation;
  [_timer invalidate];
  _timer = nil;
  [_preview removeFromSuperlayer];
  _preview = nil;
}

- (void)dealloc {
  [_timer invalidate];
  [_preview removeFromSuperlayer];
}

- (void)capture:(NSWindow *)window {
  _timer = nil;
  NSView *page = _tab.view;
  if (!window || page.window != window || page.hiddenOrHasHiddenAncestor || !PageOccluded(window)) return;
  Class pageView = NSClassFromString(@"ArdiaCorePageView");
  for (NSView *widget in page.subviews) {
    if (widget.hidden || ![pageView isPageView:widget] || !widget.layer) continue;
    __weak ACOcclusionFrame *owner = self;
    __weak NSView *target = widget;
    __weak NSWindow *host = window;
    NSUInteger generation = _generation;
    [_tab copyPicture:0.25 completion:^(CGImageRef picture) {
      ACOcclusionFrame *frame = owner;
      NSView *view = target;
      if (!picture || !frame || generation != frame->_generation || !view.window || view.window != host ||
          view.superview != frame.tab.view || view.hiddenOrHasHiddenAncestor || !PageOccluded(host)) return;
      CGImageRef preview = CreatePreview(picture);
      if (!preview) return;
      CALayer *layer = [CALayer layer];
      layer.frame = view.layer.bounds;
      layer.autoresizingMask = kCALayerWidthSizable | kCALayerHeightSizable;
      layer.contents = (__bridge id)preview;
      CGImageRelease(preview);
      [CATransaction begin];
      [CATransaction setDisableActions:YES];
      [view.layer insertSublayer:layer atIndex:0];
      [frame->_preview removeFromSuperlayer];
      frame->_preview = layer;
      [CATransaction commit];
    }];
    return;
  }
}

- (void)armCapture:(NSWindow *)window after:(NSTimeInterval)delay {
  [self clear];
  __weak ACOcclusionFrame *owner = self;
  __weak NSWindow *host = window;
  _timer = [NSTimer scheduledTimerWithTimeInterval:delay repeats:NO block:^(NSTimer *) {
    [owner capture:host];
  }];
}

- (void)documentCommitted {
  NSWindow *window = _tab.view.window;
  if (!PageOccluded(window)) return [self clear];
  if (_timer.valid && !_preview) return;
  [self armCapture:window after:kCaptureAfterCommit];
}

- (void)changed:(NSNotification *)note {
  NSWindow *window = note.object;
  if (!note.userInfo[@"WindowOcclusionCheckerMac"] || _tab.view.window != window) return;
  if (PageOccluded(window)) return [self armCapture:window after:captureDelay];
  ++_generation;
  [_timer invalidate];
  if (!_preview) return;
  __weak ACOcclusionFrame *owner = self;
  _timer = [NSTimer scheduledTimerWithTimeInterval:kReleaseAfterReturn repeats:NO block:^(NSTimer *) {
    [owner clear];
  }];
}
@end

static const char kOcclusionFrame = 0;

void ACNotePageShown(ArdiaCoreTab *tab, BOOL shown) {
  ACOcclusionFrame *frame = objc_getAssociatedObject(tab, &kOcclusionFrame);
  if (shown && !frame && captureDelay > 0) {
    frame = [ACOcclusionFrame new];
    frame.tab = tab;
    [NSNotificationCenter.defaultCenter addObserver:frame selector:@selector(changed:)
                                              name:NSWindowDidChangeOcclusionStateNotification object:nil];
  } else if (!shown) {
    [frame clear];
    frame = nil;
  }
  objc_setAssociatedObject(tab, &kOcclusionFrame, frame, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}

void ACClearPageFrame(ArdiaCoreTab *tab) {
  [(ACOcclusionFrame *)objc_getAssociatedObject(tab, &kOcclusionFrame) clear];
}

void ACPageDocumentCommitted(ArdiaCoreTab *tab) {
  [(ACOcclusionFrame *)objc_getAssociatedObject(tab, &kOcclusionFrame) documentCommitted];
}
