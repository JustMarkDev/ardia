#import "../src/macos/capture/ACOcclusionFrame.mm"
#include <cassert>

@interface TestTab : NSObject
@property(nonatomic, strong) NSView *view;
@property(nonatomic, copy) void (^reply)(CGImageRef);
@property(nonatomic) BOOL occluded;
@end

@implementation TestTab
- (void)copyPicture:(NSTimeInterval)timeout completion:(void (^)(CGImageRef))reply {
  self.reply = reply;
}
- (BOOL)isOccluded {
  return self.occluded;
}
- (NSTimer *)timer {
  return [objc_getAssociatedObject(self, &kOcclusionFrame) valueForKey:@"timer"];
}
- (NSTimer *)change:(BOOL)occluded {
  self.occluded = occluded;
  [NSNotificationCenter.defaultCenter postNotificationName:NSWindowDidChangeOcclusionStateNotification
                                                    object:self userInfo:@{@"WindowOcclusionCheckerMac": @YES}];
  return self.timer;
}
@end

@interface Page : NSObject
@property(nonatomic, strong) CALayer *layer;
@property(nonatomic, weak) Page *superview;
@property(nonatomic, copy) NSArray<Page *> *subviews;
@property(nonatomic, weak) TestTab *tab;
@end

@implementation Page
- (BOOL)isHiddenOrHasHiddenAncestor { return NO; }
- (BOOL)isHidden { return NO; }
- (NSWindow *)window {
  return (NSWindow *)self.tab;
}
@end

@implementation ArdiaCorePageView
+ (BOOL)isPageView:(NSView *)view {
  return [view isKindOfClass:Page.class];
}
@end

int main() {
  @autoreleasepool {
    TestTab *tab = [TestTab new];
    ArdiaCoreTab *core = (ArdiaCoreTab *)tab;
    Page *page = [Page new], *widget = [Page new];
    page.tab = widget.tab = tab;
    tab.view = (NSView *)page;
    page.subviews = @[widget];
    widget.superview = page;
    widget.layer = [CALayer layer];
    CALayer *live = [CALayer layer];
    [widget.layer addSublayer:live];
    ardia_bridge_set_occlusion_preview_delay(118);
    ACNotePageShown(core, YES);
    NSTimer *shortVisit = [tab change:YES];
    [tab change:NO];
    [shortVisit fire];
    assert(!tab.reply);

    CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
    CGContextRef ctx = CGBitmapContextCreate(nullptr, 1600, 900, 8, 0, space, kCGImageAlphaPremultipliedLast);
    CGImageRef picture = CGBitmapContextCreateImage(ctx);
    CGContextRelease(ctx);
    CGColorSpaceRelease(space);
    [[tab change:YES] fire];
    assert(tab.reply);
    tab.reply(picture);
    assert(widget.layer.sublayers.lastObject == live);
    [live removeFromSuperlayer];
    CALayer *preview = widget.layer.sublayers.firstObject;
    CGImageRef image = (__bridge CGImageRef)preview.contents;
    assert(image && CGImageGetWidth(image) * CGImageGetHeight(image) <= 640 * 1024);
    NSTimer *release = [tab change:NO];
    assert(preview.superlayer == widget.layer);
    [widget.layer addSublayer:live];
    assert(widget.layer.sublayers.lastObject == live);
    [release fire];
    assert(!preview.superlayer);

    ACPageDocumentCommitted(core);
    assert(!tab.timer.valid);
    tab.reply = nil;
    NSDate *deadline = [tab change:YES].fireDate;
    ACPageDocumentCommitted(core);
    assert(tab.timer.valid && [tab.timer.fireDate isEqual:deadline]);
    [tab.timer fire];
    assert(tab.reply);
    void (^previousDocument)(CGImageRef) = tab.reply;
    tab.reply = nil;
    ACPageDocumentCommitted(core);
    previousDocument(picture);
    assert(widget.layer.sublayers.count == 1);
    [tab.timer fire];
    assert(tab.reply);
    tab.reply(picture);
    assert(widget.layer.sublayers.count == 2);
    ACPageDocumentCommitted(core);
    assert(widget.layer.sublayers.count == 1 && tab.timer.valid);
    [tab.timer fire];
    tab.reply(picture);
    assert(widget.layer.sublayers.count == 2);
    NSTimer *cleanup = [tab change:NO];
    [[tab change:YES] fire];
    tab.reply(nullptr);
    assert(!cleanup.valid && widget.layer.sublayers.count == 1);

    [[tab change:YES] fire];
    void (^late)(CGImageRef) = tab.reply;
    [tab change:NO];
    [tab change:YES];
    late(picture);
    assert(widget.layer.sublayers.count == 1);
    [[tab change:YES] fire];
    ACClearPageFrame(core);
    tab.reply(picture);
    assert(widget.layer.sublayers.count == 1);
    [[tab change:NO] fire];
    [[tab change:YES] fire];
    ACNotePageShown(core, NO);
    tab.reply(picture);
    assert(widget.layer.sublayers.count == 1);
    CGImageRelease(picture);
  }
}
