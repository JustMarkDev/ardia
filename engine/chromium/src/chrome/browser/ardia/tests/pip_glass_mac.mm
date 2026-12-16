// Copyright 2026 Ardia. Apache-2.0.

#import <Cocoa/Cocoa.h>
#import <objc/message.h>
#import <objc/runtime.h>

#include <cstdio>

#include "chrome/browser/ardia/pip/ac_pip_glass_mac.h"

@interface PipTestWindow : NSWindow
@end

@implementation PipTestWindow
@end

int failures = 0;

void Expect(bool condition, const char* what) {
  if (!condition) {
    std::fprintf(stderr, "%s\n", what);
    ++failures;
  }
}

BOOL HasActiveAppearance(NSWindow* window) {
  return reinterpret_cast<BOOL (*)(id, SEL)>(objc_msgSend)(
      window, NSSelectorFromString(@"_hasActiveAppearance"));
}

void CollectGlass(NSView* view, NSMutableArray<NSView*>* found) {
  if ([view isKindOfClass:NSClassFromString(@"NSGlassEffectView")]) {
    [found addObject:view];
  }
  for (NSView* child in view.subviews) {
    CollectGlass(child, found);
  }
}

NSWindow* MakeWindow() {
  return [[PipTestWindow alloc] initWithContentRect:NSMakeRect(0, 0, 437, 245)
                                          styleMask:NSWindowStyleMaskBorderless
                                            backing:NSBackingStoreBuffered
                                              defer:YES];
}

int main() {
  @autoreleasepool {
    [NSApplication sharedApplication];
    NSWindow* pip = MakeWindow();
    NSWindow* other = MakeWindow();
    Expect(!HasActiveAppearance(pip), "a window nobody focused starts inactive");
    std::unique_ptr<ArdiaPipGlass> glass =
        ArdiaPipGlass::Create(gfx::NativeWindow{pip});
    ArdiaPipGlassState state;
    state.width = 437;
    state.height = 245;
    state.duration = 900;
    state.shown = true;
    state.animate = false;
    glass->Update(state);
    Expect(HasActiveAppearance(pip), "the PiP window keeps active glass while another window is key");
    Expect(!HasActiveAppearance(other), "other windows of the same class keep AppKit's answer");
    Expect(class_getInstanceMethod(NSWindow.class, NSSelectorFromString(@"_hasActiveAppearance")) != class_getInstanceMethod(PipTestWindow.class, NSSelectorFromString(@"_hasActiveAppearance")), "only the PiP window's own class answers, not every NSWindow");
    NSMutableArray<NSView*>* views = [NSMutableArray array];
    CollectGlass(pip.contentView, views);
    NSWorkspace* workspace = NSWorkspace.sharedWorkspace;
    const bool glass_expected =
        NSClassFromString(@"NSGlassEffectView") &&
        [NSProcessInfo.processInfo isOperatingSystemAtLeastVersion:{26, 0, 0}] &&
        !workspace.accessibilityDisplayShouldReduceTransparency;
    const NSInteger style =
        workspace.accessibilityDisplayShouldIncreaseContrast ? 0 : 1;
    Expect(!glass_expected || views.count == 6, "every control sits on glass");
    for (NSView* view in views) {
      Expect([[view valueForKey:@"style"] integerValue] == style, "controls use Clear Liquid Glass");
      Expect([view valueForKey:@"tintColor"] == nil, "the glass is not washed with a tint");
    }
    glass.reset();
    Expect(!HasActiveAppearance(pip), "closing the overlay hands the window back to AppKit");
  }
  if (failures == 0) {
    std::printf("pip glass mac passed\n");
  }
  return failures == 0 ? 0 : 1;
}
