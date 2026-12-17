// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_PIP_AC_PIP_GLASS_CONTROLS_MAC_H_
#define CHROME_BROWSER_ARDIA_PIP_AC_PIP_GLASS_CONTROLS_MAC_H_

#import <Cocoa/Cocoa.h>

namespace ardia_pip_glass {

enum class Material { kGlass, kVibrancy };

void DisableActions(void (^changes)(void));

}

@interface ArdiaPipGlassControl : NSView
@property(nonatomic) BOOL hovered;
@property(nonatomic) BOOL pressed;
- (void)setGlyph:(NSImage*)glyph;
- (void)setGlyph:(NSImage*)glyph raisedBy:(CGFloat)raise;
- (void)listenForPressesOn:(NSView*)view;
- (void)useMaterial:(ardia_pip_glass::Material)material contrast:(BOOL)contrast;
@end

@interface ArdiaPipGlassTimeline : ArdiaPipGlassControl
- (void)placeTrack:(NSRect)track
           elapsed:(NSRect)elapsed
         remaining:(NSRect)remaining
        showLabels:(BOOL)showLabels;
- (void)showFraction:(double)fraction
         elapsedText:(NSString*)elapsedText
       remainingText:(NSString*)remainingText;
@end

#endif
