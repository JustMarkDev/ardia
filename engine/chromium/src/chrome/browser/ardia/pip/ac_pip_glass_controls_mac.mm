// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/pip/ac_pip_glass_controls_mac.h"

#import <QuartzCore/QuartzCore.h>
#import <objc/message.h>

#include <algorithm>
#include <cmath>

#include "chrome/browser/ardia/pip/ac_pip_glass_layout.h"

namespace ardia_pip_glass {

void DisableActions(void (^changes)(void)) {
  [CATransaction begin];
  [CATransaction setDisableActions:YES];
  changes();
  [CATransaction commit];
}

}

namespace {

using ardia_pip_glass::DisableActions;
using ardia_pip_glass::Material;

constexpr CGFloat kGlyphAlpha = 0.96;
constexpr CGFloat kPressedGlyphAlpha = 0.7;
constexpr CGFloat kPressedWashAlpha = 0.14;
constexpr CGFloat kHoveredWashAlpha = 0.1;
constexpr NSTimeInterval kHoverSeconds = 0.12;
constexpr NSTimeInterval kReleaseSeconds = 0.15;
constexpr CGFloat kLabelSlack = 6;
constexpr CGFloat kLabelAlpha = 0.95;
constexpr CGFloat kPlayedAlpha = 0.95;
constexpr CGFloat kUnplayedAlpha = 0.3;
constexpr CGFloat kHairlineAlpha = 0.16;
constexpr CGFloat kContrastHairlineAlpha = 0.5;
constexpr NSInteger kAdaptiveAppearanceOff = 1;

void DisableAdaptiveAppearance(NSView* view) {
  SEL setter = NSSelectorFromString(@"set_adaptiveAppearance:");
  if ([view respondsToSelector:setter]) {
    reinterpret_cast<void (*)(id, SEL, NSInteger)>(objc_msgSend)(
        view, setter, kAdaptiveAppearanceOff);
  }
}

NSView* NewGlassView(NSRect frame) {
  NSView* view =
      [[NSClassFromString(@"NSGlassEffectView") alloc] initWithFrame:frame];
  DisableAdaptiveAppearance(view);
  return view;
}

NSView* MakeMaterial(Material material,
                     const ardia_pip_glass::GlassLook& look,
                     CGFloat radius) {
  if (material == Material::kGlass) {
    NSView* glass = NewGlassView(NSZeroRect);
    if ([glass respondsToSelector:@selector(setStyle:)]) {
      [glass setValue:@(static_cast<NSInteger>(look.style)) forKey:@"style"];
    }
    if ([glass respondsToSelector:@selector(setCornerRadius:)]) {
      [(id)glass setCornerRadius:radius];
    }
    return glass;
  }
  NSVisualEffectView* effect =
      [[NSVisualEffectView alloc] initWithFrame:NSZeroRect];
  effect.material = NSVisualEffectMaterialHUDWindow;
  effect.blendingMode = NSVisualEffectBlendingModeWithinWindow;
  effect.state = NSVisualEffectStateActive;
  effect.wantsLayer = YES;
  effect.layer.cornerRadius = radius;
  effect.layer.cornerCurve = kCACornerCurveContinuous;
  effect.layer.masksToBounds = YES;
  return effect;
}

}

@implementation ArdiaPipGlassControl {
  NSView* _material;
  Material _materialKind;
  BOOL _hasMaterial;
  BOOL _contrast;
  NSView* _face;
  NSView* _wash;
  NSView* _hairline;
  NSImageView* _glyph;
  CGFloat _glyphRaise;
}

- (NSView*)layerViewIn:(NSView*)parent {
  NSView* view = [[NSView alloc] initWithFrame:NSZeroRect];
  view.wantsLayer = YES;
  view.accessibilityElement = NO;
  view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
  view.layer.cornerCurve = kCACornerCurveContinuous;
  [parent addSubview:view];
  return view;
}

- (instancetype)initWithFrame:(NSRect)frame {
  if ((self = [super initWithFrame:frame])) {
    self.wantsLayer = YES;
    self.accessibilityElement = NO;
    _face = [self layerViewIn:self];
    _wash = [self layerViewIn:_face];
    _wash.layer.backgroundColor = NSColor.whiteColor.CGColor;
    _wash.alphaValue = 0;
    _hairline = [self layerViewIn:_face];
    _hairline.hidden = YES;
    _glyph = [[NSImageView alloc] initWithFrame:NSZeroRect];
    _glyph.imageScaling = NSImageScaleNone;
    _glyph.contentTintColor = [NSColor colorWithWhite:1 alpha:kGlyphAlpha];
    _glyph.accessibilityElement = NO;
    [_face addSubview:_glyph];
  }
  return self;
}

- (BOOL)isFlipped {
  return YES;
}

- (NSView*)hitTest:(NSPoint)point {
  return nil;
}

- (void)setGlyph:(NSImage*)glyph {
  [self setGlyph:glyph raisedBy:0];
}

- (void)setGlyph:(NSImage*)glyph raisedBy:(CGFloat)raise {
  if (_glyph.image != glyph || _glyphRaise != raise) {
    _glyph.image = glyph;
    _glyphRaise = raise;
    self.needsLayout = YES;
  }
}

- (void)useMaterial:(Material)material contrast:(BOOL)contrast {
  if (_hasMaterial && _materialKind == material && _contrast == contrast) {
    return;
  }
  [self listenForPressesOn:nil];
  [self addSubview:_face];
  [_material removeFromSuperview];
  const ardia_pip_glass::GlassLook look =
      ardia_pip_glass::LookFor(material == Material::kGlass, contrast);
  _material = MakeMaterial(material, look, NSHeight(self.bounds) / 2);
  _material.frame = self.bounds;
  _material.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
  [self addSubview:_material positioned:NSWindowBelow relativeTo:nil];
  _face.frame = self.bounds;
  if (material == Material::kGlass &&
      [_material respondsToSelector:@selector(setContentView:)]) {
    [(id)_material setContentView:_face];
  }
  _materialKind = material;
  _hasMaterial = YES;
  _contrast = contrast;
  _hairline.hidden = !look.hairline;
  _hairline.layer.borderWidth = contrast ? 1 : 0.5;
  _hairline.layer.borderColor =
      [NSColor colorWithWhite:1
                        alpha:contrast ? kContrastHairlineAlpha : kHairlineAlpha]
          .CGColor;
  self.needsLayout = YES;
}

- (BOOL)glassAnswersPresses {
  return _materialKind == Material::kGlass &&
         [_material respondsToSelector:@selector(setEffectIsInteractive:)] &&
         [_material respondsToSelector:NSSelectorFromString(
                        @"set_flexInteractionGestureTargetView:")];
}

- (void)listenForPressesOn:(NSView*)view {
  if (![self glassAnswersPresses]) {
    return;
  }
  [_material setValue:view forKey:@"_flexInteractionGestureTargetView"];
  [_material setValue:@(view != nil) forKey:@"effectIsInteractive"];
}

- (void)setHovered:(BOOL)hovered {
  if (_hovered == hovered) {
    return;
  }
  _hovered = hovered;
  [self showTouchFor:kHoverSeconds];
}

- (void)setPressed:(BOOL)pressed {
  if (_pressed == pressed) {
    return;
  }
  _pressed = pressed;
  [self showTouchFor:pressed ? 0 : kReleaseSeconds];
}

- (void)showTouchFor:(NSTimeInterval)seconds {
  const BOOL paints_press = _pressed && ![self glassAnswersPresses];
  const CGFloat wash = paints_press ? kPressedWashAlpha
                       : _hovered   ? kHoveredWashAlpha
                                    : 0;
  [NSAnimationContext runAnimationGroup:^(NSAnimationContext* context) {
    context.duration = seconds;
    self->_wash.animator.alphaValue = wash;
    self->_glyph.animator.alphaValue = paints_press ? kPressedGlyphAlpha : 1;
  }];
}

- (void)layout {
  [super layout];
  const NSRect bounds = self.bounds;
  const CGFloat radius = NSHeight(bounds) / 2;
  if (_materialKind == Material::kGlass &&
      [_material respondsToSelector:@selector(setCornerRadius:)]) {
    [(id)_material setCornerRadius:radius];
  } else {
    _material.layer.cornerRadius = radius;
  }
  _wash.layer.cornerRadius = radius;
  _hairline.layer.cornerRadius = radius;
  const NSSize glyph = _glyph.image ? _glyph.image.size : NSZeroSize;
  const CGFloat scale = self.window ? self.window.backingScaleFactor : 2;
  auto aligned = [scale](CGFloat value) {
    return std::round(value * scale) / scale;
  };
  _glyph.frame =
      NSMakeRect(aligned(NSMidX(bounds) - glyph.width / 2),
                 aligned(NSMidY(bounds) + _glyphRaise - glyph.height / 2),
                 glyph.width, glyph.height);
}

@end



@implementation ArdiaPipGlassTimeline {
  NSView* _track;
  CALayer* _unplayed;
  CALayer* _played;
  NSTextField* _elapsed;
  NSTextField* _remaining;
  NSRect _trackRect;
  double _fraction;
}

- (NSTextField*)label:(NSTextAlignment)alignment {
  NSTextField* label = [NSTextField labelWithString:@""];
  label.font = [NSFont
      monospacedDigitSystemFontOfSize:ardia_pip_glass::kLabelPointSize
                               weight:NSFontWeightRegular];
  label.textColor = [NSColor colorWithWhite:1 alpha:kLabelAlpha];
  label.alignment = alignment;
  label.accessibilityElement = NO;
  [self addSubview:label];
  return label;
}

- (instancetype)initWithFrame:(NSRect)frame {
  if ((self = [super initWithFrame:frame])) {
    self.wantsLayer = YES;
    self.accessibilityElement = NO;
    _track = [[NSView alloc] initWithFrame:NSZeroRect];
    _track.wantsLayer = YES;
    _track.accessibilityElement = NO;
    [self addSubview:_track];
    _unplayed = [CALayer layer];
    _unplayed.backgroundColor =
        [NSColor colorWithWhite:1 alpha:kUnplayedAlpha].CGColor;
    _played = [CALayer layer];
    _played.backgroundColor =
        [NSColor colorWithWhite:1 alpha:kPlayedAlpha].CGColor;
    [_track.layer addSublayer:_unplayed];
    [_track.layer addSublayer:_played];
    _elapsed = [self label:NSTextAlignmentLeft];
    _remaining = [self label:NSTextAlignmentRight];
  }
  return self;
}

- (BOOL)isFlipped {
  return YES;
}

- (void)placeTrack:(NSRect)track
           elapsed:(NSRect)elapsed
         remaining:(NSRect)remaining
        showLabels:(BOOL)showLabels {
  _trackRect = track;
  _track.frame = track;
  NSFont* font = _elapsed.font;
  const CGFloat line =
      std::ceil(font.ascender - font.descender + font.leading);
  _elapsed.frame = NSMakeRect(NSMinX(elapsed),
                              std::round(NSMidY(elapsed) - line / 2),
                              NSWidth(elapsed) + kLabelSlack, line);
  _remaining.frame = NSMakeRect(NSMinX(remaining) - kLabelSlack,
                                std::round(NSMidY(remaining) - line / 2),
                                NSWidth(remaining) + kLabelSlack, line);
  _elapsed.hidden = !showLabels;
  _remaining.hidden = !showLabels;
  [self drawTrack];
}

- (void)showFraction:(double)fraction duration:(double)duration {
  _fraction = std::clamp(fraction, 0.0, 1.0);
  [self drawTrack];
  if (_elapsed.hidden) {
    return;
  }
  const double position = _fraction * duration;
  NSString* elapsedText = @(ardia_pip_glass::FormatTime(position).c_str());
  NSString* remainingText =
      @(ardia_pip_glass::FormatRemaining(duration - position).c_str());
  if (![_elapsed.stringValue isEqualToString:elapsedText]) {
    _elapsed.stringValue = elapsedText;
  }
  if (![_remaining.stringValue isEqualToString:remainingText]) {
    _remaining.stringValue = remainingText;
  }
}

- (void)drawTrack {
  const CGFloat width = NSWidth(_trackRect);
  const CGFloat height = NSHeight(_trackRect);
  const CGFloat played =
      ardia_pip_glass::PlayedWidth(width, height, _fraction);
  DisableActions(^{
    self->_unplayed.frame = NSMakeRect(0, 0, width, height);
    self->_unplayed.cornerRadius = height / 2;
    self->_played.frame = NSMakeRect(0, 0, played, height);
    self->_played.cornerRadius = height / 2;
  });
}

@end
