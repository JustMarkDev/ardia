#import "instant_sheets.h"

#import <objc/runtime.h>

#include <atomic>
#include <cstring>

namespace instant_sheets {
namespace {

const void *const kInstalledKey = &kInstalledKey;
std::atomic<State> gState{State::NotInstalled};

bool ReturnsBoolWithoutArguments(Method method) {
  if (method_getNumberOfArguments(method) != 2) return false;
  char returns[8] = {};
  method_getReturnType(method, returns, sizeof returns);
  return strcmp(returns, @encode(BOOL)) == 0;
}

}

State Install(Class helper) {
  if (!helper) return State::MissingClass;
  SEL skipSelector = @selector(shouldSkipAnimation);
  Method skip = class_getInstanceMethod(helper, skipSelector);
  if (!skip) return State::MissingSelector;
  if (!ReturnsBoolWithoutArguments(skip)) return State::UnexpectedSignature;
  if (objc_getAssociatedObject(helper, kInstalledKey)) return State::Installed;
  IMP replacement = imp_implementationWithBlock(^BOOL(id) {
    return YES;
  });
  if (!class_addMethod(helper, skipSelector, replacement, method_getTypeEncoding(skip)))
    method_setImplementation(skip, replacement);
  objc_setAssociatedObject(helper, kInstalledKey, @YES, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  return State::Installed;
}

State Install() {
  static const State installed = [] {
    const State state = Install(NSClassFromString(@"NSSheetMoveHelper"));
    if (state != State::Installed)
      NSLog(@"[ardia-engine] sheets keep AppKit's blocking slide animation: hook state %u", static_cast<unsigned>(state));
    return state;
  }();
  gState.store(installed, std::memory_order_release);
  return installed;
}

State Current() {
  return gState.load(std::memory_order_acquire);
}

}
