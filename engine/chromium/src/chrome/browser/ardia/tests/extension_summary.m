#import <AppKit/AppKit.h>
#import <dlfcn.h>
#include <time.h>
#import "ArdiaCore.h"
#import "ac_engine.h"

static void* lib;
static NSString* profile;
static NSString* root;
static NSString* heavy;
static int sample;
static int count;
static BOOL summary;
static uint64_t started;
static int measured;
static int slow;
static void runNext(void);
static void call(const char* name,
                 NSDictionary* params,
                 ac_engine_reply_t callback) {
  NSData* json = [NSJSONSerialization dataWithJSONObject:params
                                                 options:0
                                                   error:nil];
  NSString* args = [[NSString alloc] initWithData:json
                                         encoding:NSUTF8StringEncoding];
  ac_engine_call_t service = dlsym(lib, name);
  if (!service) {
    fprintf(stderr, "%s\n", dlerror());
    exit(10);
  }
  started = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW);
  service(profile.fileSystemRepresentation, args.UTF8String, callback, NULL);
}
static NSDictionary* decode(const char* json) {
  NSDictionary* result = [NSJSONSerialization
      JSONObjectWithData:[NSData dataWithBytes:json length:strlen(json)]
                 options:0
                   error:nil];
  if (!result || result[@"error"]) {
    fprintf(stderr, "error %s\n", json);
    exit(2);
  }
  return result;
}
static void listed(void* context, const char* json) {
  double ms = (clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW) - started) / 1e6;
  NSArray* rows = decode(json)[@"extensions"];
  NSDictionary* row = nil;
  for (NSDictionary* item in rows) {
    if ([item[@"id"] isEqual:heavy])
      row = item;
  }
  printf("sample %d %s %.6f rows %lu sites %lu\n", sample,
         summary ? "summary" : "full", ms, (unsigned long)rows.count,
         (unsigned long)[row[@"sites"] count]);
  fflush(stdout);
  if (rows.count < 4 || !row)
    exit(3);
  if (summary) {
    for (NSString* key in @[
           @"id", @"name", @"enabled", @"incognito", @"pinned", @"pinnedIndex",
           @"hasAction", @"actionTitle", @"actionIcon", @"icon", @"mayModify",
           @"optionsUrl", @"location", @"sidePanel", @"path", @"version"
         ]) {
      if (!row[key]) {
        fprintf(stderr, "missing %s\n", key.UTF8String);
        exit(4);
      }
    }
    if (row[@"sites"] || row[@"permissions"] || ![row[@"pinned"] boolValue] ||
        ![row[@"enabled"] boolValue] ||
        ![row[@"actionTitle"] isEqual:@"Host fixture"] ||
        ![row[@"sidePanel"] length] || ![row[@"optionsUrl"] length])
      exit(5);
    if (sample > 1) {
      measured++;
      slow += ms >= 10;
    }
  } else if (![row[@"sites"] count])
    exit(6);
  sample++;
  if (sample == 14) {
    if (slow * 2 >= measured)
      exit(11);
    printf("done\n");
    fflush(stdout);
    [[NSClassFromString(@"ArdiaCoreEngine") sharedEngine] quit];
    return;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    runNext();
  });
}
static void runNext(void) {
  summary = sample % 4 == 1 || sample % 4 == 2;
  call("ac_extensions_list", summary ? @{@"summary" : @YES} : @{}, listed);
}
static void configured(void* context, const char* json) {
  decode(json);
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC),
                 dispatch_get_main_queue(), ^{
                   runNext();
                 });
}
static void install(void);
static void installed(void* context, const char* json) {
  NSString* key = decode(json)[@"id"];
  if (!key)
    exit(7);
  if (count == 0)
    heavy = key;
  count++;
  if (count == 4) {
    call(
        "ac_extensions_configure",
        @{@"id" : heavy,
          @"options" : @{@"pinned" : @YES}},
        configured);
  } else {
    dispatch_async(dispatch_get_main_queue(), ^{
      install();
    });
  }
}
static void install(void) {
  NSString* folder =
      [root stringByAppendingPathComponent:[NSString stringWithFormat:@"ext%d",
                                                                      count]];
  call("ac_extensions_install", @{@"path" : folder}, installed);
}
@interface Bench : NSObject
@end
@implementation Bench
- (void)engineDidStart {
  profile =
      [[NSClassFromString(@"ArdiaCoreEngine") sharedEngine] defaultProfile]
          .path;
  if (![profile hasPrefix:[root stringByAppendingString:@"/Chromium/"]])
    exit(12);
  dispatch_async(dispatch_get_main_queue(), ^{
    install();
  });
}
- (void)engineWillShutDown {
}
- (void)engineQuitCancelled {
}
- (id)engineWindowForNewBrowserOfProfile:(id)p type:(id)t {
  return nil;
}
@end
int main(int argc, const char** argv) {
  @autoreleasepool {
    root = NSProcessInfo.processInfo.environment[@"ARDIA_DATA_DIR"];
    if (!root ||
        ![NSProcessInfo.processInfo.environment[@"ARDIA_BACKGROUND"]
            isEqual:@"1"] ||
        ![root.lastPathComponent hasPrefix:@"ex9477-"])
      return 8;
    NSString* framework = [NSBundle.mainBundle.privateFrameworksPath
        stringByAppendingPathComponent:
            @"Chromium Framework.framework/Chromium Framework"];
    lib = dlopen(framework.fileSystemRepresentation, RTLD_NOW | RTLD_LOCAL);
    if (!lib) {
      fprintf(stderr, "%s\n", dlerror());
      return 9;
    }
    return [NSClassFromString(@"ArdiaCoreEngine") runWithArgc:argc
                                                         argv:argv
                                                     delegate:(id)[Bench new]];
  }
}
