#import "ArdiaPictureInPictureInternal.h"
#import "ACPiPHost.h"

#import <objc/runtime.h>
#import <QuartzCore/QuartzCore.h>

using namespace ardia_pip;

@implementation ArdiaPiPHandle {
  NSVisualEffectView *_blur;
  NSView *_tint;
  NSImageView *_chevron;
  NSTrackingArea *_tracking;
}

- (BOOL)isFlipped { return YES; }

- (void)updateTrackingAreas {
  [super updateTrackingAreas];
  if (_tracking) [self removeTrackingArea:_tracking];
  _tracking = [[NSTrackingArea alloc]
      initWithRect:NSZeroRect
           options:NSTrackingMouseEnteredAndExited | NSTrackingActiveAlways | NSTrackingInVisibleRect | NSTrackingCursorUpdate
             owner:self
          userInfo:nil];
  [self addTrackingArea:_tracking];
}

- (void)mouseEntered:(NSEvent *)event { self.hovered = YES; }
- (void)mouseExited:(NSEvent *)event { self.hovered = NO; }
- (void)cursorUpdate:(NSEvent *)event { [NSCursor.pointingHandCursor set]; }

- (instancetype)initWithFrame:(NSRect)frame {
  if ((self = [super initWithFrame:frame])) {
    self.wantsLayer = YES;
    _blur = [[NSVisualEffectView alloc] initWithFrame:self.bounds];
    _blur.material = NSVisualEffectMaterialHUDWindow;
    _blur.blendingMode = NSVisualEffectBlendingModeWithinWindow;
    _blur.state = NSVisualEffectStateActive;
    _blur.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    [self addSubview:_blur];
    _tint = [[NSView alloc] initWithFrame:self.bounds];
    _tint.wantsLayer = YES;
    _tint.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    [self addSubview:_tint];
    _chevron = [[NSImageView alloc] init];
    _chevron.contentTintColor = [NSColor colorWithWhite:1 alpha:0.95];
    _chevron.symbolConfiguration = [NSImageSymbolConfiguration configurationWithPointSize:17 weight:NSFontWeightSemibold];
    [self addSubview:_chevron];
    self.toolTip = @"Show Picture in Picture";
    [self setHovered:NO];
  }
  return self;
}

- (void)setEdge:(ArdiaPiPEdge)edge {
  _edge = edge;
  NSString *name = edge == ArdiaPiPEdgeLeft ? @"chevron.compact.right" : @"chevron.compact.left";
  _chevron.image = [NSImage imageWithSystemSymbolName:name accessibilityDescription:@"Show Picture in Picture"];
  self.needsLayout = YES;
}

- (void)setHovered:(BOOL)hovered {
  _hovered = hovered;
  _tint.layer.backgroundColor = [NSColor colorWithWhite:hovered ? 1 : 0 alpha:hovered ? 0.08 : 0.2].CGColor;
}

- (void)layout {
  [super layout];
  NSSize size = NSMakeSize(18, 32);
  NSRect target = NSMakeRect(floor((NSWidth(self.bounds) - size.width) / 2),
                             floor((NSHeight(self.bounds) - size.height) / 2),
                             size.width, size.height);
  if (!NSEqualRects(_chevron.frame, target)) {
    _chevron.frame = target;
  }
}

@end
