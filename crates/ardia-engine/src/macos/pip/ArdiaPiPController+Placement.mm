#import "ArdiaPictureInPictureInternal.h"
#import "ArdiaPiPThrowMath.h"
#import "ACPiPHost.h"

namespace {

BOOL WhereTheThrowMathsMayPutIt(ArdiaPiPController *controller, NSRect rect) {
  const auto screens = ardia_pip::ThrowScreens();
  if (screens.empty()) return NO;
  const auto placed = ardia_pip::ThrowRect(rect);
  if (ardia_pip_throw::Shortfall(placed, screens.data(), (int)screens.size()) <= 1e-9) return YES;
  return controller.stashedEdge != ArdiaPiPEdgeNone &&
         ardia_pip_throw::StillPeeks(placed, ardia_pip::kPeek, screens.data(), (int)screens.size());
}

}

@implementation ArdiaPiPController (Placement)

+ (void)installPlacementHooks {
  SEL constrain = @selector(constrainFrameRect:toScreen:);
  ardia_runtime::ReplaceMethod(NSClassFromString(@"NativeWidgetMacFramelessNSWindow"), constrain, ^id(IMP original) {
    return ^NSRect(NSWindow *window, NSRect rect, NSScreen *screen) {
      ArdiaPiPController *controller = [ArdiaPiPController forWindow:window];
      if (controller && WhereTheThrowMathsMayPutIt(controller, rect)) return rect;
      return ((NSRect (*)(id, SEL, NSRect, NSScreen *))original)(window, constrain, rect, screen);
    };
  });
}

@end
