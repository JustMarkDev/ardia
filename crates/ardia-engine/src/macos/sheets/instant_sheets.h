#pragma once

#import <AppKit/AppKit.h>

#include <cstdint>

namespace instant_sheets {

enum class State : uint32_t {
  NotInstalled = 0,
  Installed = 1,
  MissingClass = 2,
  MissingSelector = 3,
  UnexpectedSignature = 4,
};

State Install(Class helper);
State Install();
State Current();

}
