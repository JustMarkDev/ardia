#import "tab_adopt.h"

#include <cstdio>

@class FakeTab;

@interface FakeDelegate : NSObject
@property(nonatomic, strong) NSMutableArray<NSString *> *heard;
- (void)tabDidChangeLoading:(FakeTab *)tab;
- (void)tabDidChangeProgress:(FakeTab *)tab;
@end

@interface FakeTab : NSObject
@property(nonatomic, weak) id delegate;
@property(nonatomic) BOOL loading;
@property(nonatomic) double progress;
@end

@implementation FakeTab
@end

@implementation FakeDelegate
- (instancetype)init {
  if ((self = [super init])) _heard = [NSMutableArray array];
  return self;
}
- (void)tabDidChangeLoading:(FakeTab *)tab {
  [_heard addObject:[NSString stringWithFormat:@"loading %@ %@", tab.loading ? @"true" : @"false",
                                               tab.delegate == self ? @"attached" : @"detached"]];
}
- (void)tabDidChangeProgress:(FakeTab *)tab {
  [_heard addObject:[NSString stringWithFormat:@"progress %.2f", tab.progress]];
}
@end

static NSDictionary *Adopting(BOOL loading, double progress, BOOL alreadyAdopted) {
  FakeDelegate *delegate = [FakeDelegate new];
  FakeTab *tab = [FakeTab new];
  tab.loading = loading;
  tab.progress = progress;
  if (alreadyAdopted) tab.delegate = delegate;
  const bool adopted = ardia_tab_adopt::Adopt(tab, delegate);
  return @{
    @"adopted" : @(adopted),
    @"attached" : @(tab.delegate == delegate),
    @"heard" : [delegate.heard copy],
  };
}

int main() {
  @autoreleasepool {
    FakeDelegate *delegate = [FakeDelegate new];
    const bool nothing = ardia_tab_adopt::Adopt((FakeTab *)nil, delegate);
    NSDictionary *seen = @{
      @"loading" : Adopting(YES, 0.3, NO),
      @"idle" : Adopting(NO, 1.0, NO),
      @"again" : Adopting(YES, 0.3, YES),
      @"none" : @{@"adopted" : @(nothing), @"heard" : [delegate.heard copy]},
    };
    NSData *output = [NSJSONSerialization dataWithJSONObject:seen options:NSJSONWritingSortedKeys error:nil];
    if (!output) return 65;
    return fwrite(output.bytes, 1, output.length, stdout) != output.length;
  }
}
