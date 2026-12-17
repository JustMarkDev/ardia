#pragma once

#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>

namespace ardia_pip {

struct WindowEdge {
  CALayer *shadow = nil;
  CALayer *outer = nil;
  CALayer *inner = nil;
  CGFloat outset = 0;
};

inline WindowEdge MakeWindowEdge(CALayer *card, CALayer *clip, NSWindow *window) {
  const BOOL dark = [[window.effectiveAppearance bestMatchFromAppearancesWithNames:@[ NSAppearanceNameAqua, NSAppearanceNameDarkAqua ]]
      isEqualToString:NSAppearanceNameDarkAqua];
  const CGFloat hairline = 1 / MAX(window.backingScaleFactor, 1);
  WindowEdge edge{[CALayer layer], [CALayer layer], [CALayer layer], dark ? hairline : 0};
  edge.shadow.shadowOpacity = dark ? 0.26 : 0.19;
  edge.shadow.shadowRadius = 9;
  edge.shadow.shadowOffset = CGSizeMake(0, -4);
  edge.outer.shadowOpacity = dark ? 0.9 : 0.74;
  edge.outer.shadowRadius = 0.7;
  edge.outer.shadowOffset = CGSizeZero;
  edge.outer.borderWidth = edge.outset;
  edge.outer.borderColor = [NSColor colorWithWhite:0 alpha:0.77].CGColor;
  edge.inner.borderWidth = dark ? 1 : hairline;
  edge.inner.borderColor = [NSColor colorWithWhite:1 alpha:0.1].CGColor;
  for (CALayer *layer in @[ edge.shadow, edge.outer, edge.inner ]) {
    layer.anchorPoint = CGPointZero;
    layer.shadowColor = NSColor.blackColor.CGColor;
    layer.cornerCurve = clip.cornerCurve;
  }
  [card insertSublayer:edge.shadow below:clip];
  [card insertSublayer:edge.outer below:clip];
  [card insertSublayer:edge.inner above:clip];
  return edge;
}

inline void PlaceWindowEdge(const WindowEdge &edge, CGSize size, CGFloat radius) {
  const CGRect body = CGRectMake(0, 0, size.width, size.height);
  edge.shadow.frame = body;
  edge.outer.frame = CGRectInset(body, -edge.outset, -edge.outset);
  edge.inner.frame = body;
  edge.outer.cornerRadius = radius + edge.outset;
  edge.inner.cornerRadius = radius;
  CGPathRef outline = CGPathCreateWithRoundedRect(body, radius, radius, nullptr);
  edge.shadow.shadowPath = outline;
  CGPathRelease(outline);
  outline = CGPathCreateWithRoundedRect(CGRectOffset(body, edge.outset, edge.outset), radius, radius, nullptr);
  edge.outer.shadowPath = outline;
  CGPathRelease(outline);
}

}
