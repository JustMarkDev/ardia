#import "ArdiaPictureInPictureInternal.h"
#import "ACPiPHost.h"

#import <objc/runtime.h>
#import <QuartzCore/QuartzCore.h>

using namespace ardia_pip;

static char kTimelineVisibility;

@implementation ArdiaPiPOverlay {
  NSTextField *_caption;
  NSRect _captionBackdrop;
  __weak NSView *_timeline;
  __weak NSView *_controls;
  BOOL _seekBarVisible;
}

- (void)stopWatchingTimeline {
  [_controls removeObserver:self forKeyPath:@"alphaValue" context:&kTimelineVisibility];
  [_timeline removeObserver:self forKeyPath:@"hidden" context:&kTimelineVisibility];
  _timeline = nil;
  _controls = nil;
}

- (void)viewWillMoveToSuperview:(NSView *)newSuperview {
  [self stopWatchingTimeline];
  [super viewWillMoveToSuperview:newSuperview];
}

- (void)watchTimeline {
  if (_timeline && _controls.superview == self.superview && _timeline.superview == _controls) return;
  [self stopWatchingTimeline];
  Class timelineClass = NSClassFromString(@"ArdiaPipGlassTimeline");
  if (!timelineClass) return;
  for (NSView *view in self.superview.subviews) {
    for (NSView *child in view.subviews) {
      if (![child isKindOfClass:timelineClass]) continue;
      _controls = view;
      _timeline = child;
      [view addObserver:self forKeyPath:@"alphaValue" options:0 context:&kTimelineVisibility];
      [child addObserver:self forKeyPath:@"hidden" options:0 context:&kTimelineVisibility];
      return;
    }
  }
}

- (void)observeValueForKeyPath:(NSString *)keyPath ofObject:(id)object change:(NSDictionary *)change context:(void *)context {
  if (context != &kTimelineVisibility) {
    [super observeValueForKeyPath:keyPath ofObject:object change:change context:context];
    return;
  }
  if (_caption.stringValue.length) self.needsLayout = YES;
}

- (void)setCaptionText:(NSString *)text {
  if (!_caption && !text.length) return;
  if (!_caption) {
    _caption = [NSTextField wrappingLabelWithString:@""];
    _caption.alignment = NSTextAlignmentCenter;
    _caption.textColor = NSColor.whiteColor;
    _caption.wantsLayer = YES;
    [self addSubview:_caption positioned:NSWindowBelow relativeTo:_handle];
  }
  if (!text.length) {
    [self stopWatchingTimeline];
    [self.layer removeAnimationForKey:@"captionSlide"];
    _captionBackdrop = NSZeroRect;
    self.needsDisplay = YES;
  } else {
    [self watchTimeline];
  }
  _caption.stringValue = text;
  _caption.hidden = !text.length;
  self.needsLayout = YES;
}

- (instancetype)initWithFrame:(NSRect)frame {
  if ((self = [super initWithFrame:frame])) {
    self.wantsLayer = YES;
    self.layer.zPosition = 100;
    self.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    _handle = [[ArdiaPiPHandle alloc] initWithFrame:NSZeroRect];
    _handle.hidden = YES;
    _handle.alphaValue = 0;
    [self addSubview:_handle];
  }
  return self;
}

- (BOOL)isFlipped { return YES; }

- (void)drawRect:(NSRect)dirtyRect {
  if (NSIsEmptyRect(_captionBackdrop)) return;
  CGFloat radius = round(_caption.font.pointSize * 0.45);
  [[NSColor.blackColor colorWithAlphaComponent:[CaptionPreferences()[@"opacity"] doubleValue] / 100] setFill];
  [[NSBezierPath bezierPathWithRoundedRect:_captionBackdrop xRadius:radius yRadius:radius] fill];
}

- (NSView *)hitTest:(NSPoint)point {
  NSPoint local = [self convertPoint:point fromView:self.superview];
  if (!_handle.hidden && NSPointInRect(local, _handle.frame)) return _handle;
  return nil;
}

- (void)layout {
  [super layout];
  NSSize size = self.bounds.size;
  if (_caption.stringValue.length) {
    CGFloat fontSize = MIN(34, MAX(12, round(MIN(size.width / 27, size.height / 13.5))));
    NSDictionary *style = CaptionPreferences();
    fontSize = round(fontSize * [style[@"size"] doubleValue] / 100);
    NSString *weight = style[@"weight"];
    NSFontWeight fontWeight = [weight isEqual:@"bold"] ? NSFontWeightBold :
                              [weight isEqual:@"regular"] ? NSFontWeightRegular : NSFontWeightMedium;
    _caption.font = [NSFont systemFontOfSize:fontSize weight:fontWeight];
    _caption.layer.shadowColor = NSColor.blackColor.CGColor;
    _caption.layer.shadowOffset = CGSizeMake(0, -1);
    _caption.layer.shadowRadius = 1.5;
    _caption.layer.shadowOpacity = MAX(0, 1 - [style[@"opacity"] floatValue] / 50);
    NSInteger lines = [style[@"lines"] integerValue];
    CGFloat padX = round(fontSize * 0.65);
    CGFloat padY = round(fontSize * 0.2);
    BOOL controlsVisible = !_controls || _controls.alphaValue > 0;
    BOOL seekBarVisible = controlsVisible && !_timeline.hidden;
    CGFloat raisedInset = MAX(23, round(size.height * 0.13));
    CGFloat bottom = seekBarVisible ? raisedInset : MAX(6, round(size.height * 0.04));
    CGFloat line = ceil(_caption.font.ascender - _caption.font.descender + _caption.font.leading);
    CGFloat clearance = size.height / 2 - 23;
    BOOL compact = clearance - raisedInset < lines * line + 2 * padY;
    BOOL atTop = [style[@"position"] isEqual:@"top"] || (controlsVisible && compact);
    if (controlsVisible && atTop) lines = MIN(lines, MAX(1, floor((clearance - 2 * padY) / line)));
    _caption.maximumNumberOfLines = lines;
    CGFloat inset = padX + (compact ? kButtonSize + kButtonMargin + 6 : MAX(66, ceil(size.width * 0.17)));
    CGFloat width = MAX(1, size.width - 2 * inset);
    NSSize fit = [_caption.cell cellSizeForBounds:NSMakeRect(0, 0, width, CGFLOAT_MAX)];
    CGFloat height = ceil(fit.height);
    CGFloat top = atTop ? MAX(0, MIN(8, floor(clearance - height - 2 * padY))) : size.height - bottom - height - 2 * padY;
    _caption.frame = NSMakeRect(inset, top + padY, width, height);
    CGFloat backdropWidth = MIN(width, ceil(fit.width)) + 2 * padX;
    NSRect backdrop = NSMakeRect(floor((size.width - backdropWidth) / 2), top, backdropWidth, height + 2 * padY);
    if (compact || atTop || !_handle.hidden) {
      [self.layer removeAnimationForKey:@"captionSlide"];
    } else if (_seekBarVisible != seekBarVisible && !NSIsEmptyRect(_captionBackdrop) &&
               !NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion) {
      CALayer *layer = self.layer;
      CGFloat oldY = [layer convertPoint:NSMakePoint(0, NSMaxY(_captionBackdrop)) toLayer:layer.superlayer].y;
      CGFloat newY = [layer convertPoint:NSMakePoint(0, NSMaxY(backdrop)) toLayer:layer.superlayer].y;
      CABasicAnimation *slide = [CABasicAnimation animationWithKeyPath:@"position.y"];
      slide.fromValue = @((layer.presentationLayer ?: layer).position.y + oldY - newY);
      slide.toValue = @(layer.position.y);
      slide.duration = 0.16;
      slide.timingFunction = [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseInEaseOut];
      [layer addAnimation:slide forKey:@"captionSlide"];
    }
    _seekBarVisible = seekBarVisible;
    if (!NSEqualRects(_captionBackdrop, backdrop)) {
      _captionBackdrop = backdrop;
      self.needsDisplay = YES;
    }
  }
  NSRect target = _handle.edge == ArdiaPiPEdgeLeft ? NSMakeRect(size.width - kPeek, 0, kPeek, size.height)
                                                   : NSMakeRect(0, 0, kPeek, size.height);
  if (!NSEqualRects(_handle.frame, target)) {
    _handle.frame = target;
  }
}

@end
