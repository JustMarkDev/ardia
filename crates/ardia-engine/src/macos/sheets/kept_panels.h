#pragma once

#import <AppKit/AppKit.h>

#include <cstdint>

namespace kept_panels {

using Finish = void (^)(NSModalResponse);

struct Session {
  uint64_t profile = 0;
  bool isPrivate = false;
};

struct Desk {
  bool (^quitting)();
  Session (^sessionOf)(NSWindow *window);
};

void ReturnPicks(NSSavePanel *panel, NSArray<NSURL *> *picks);
void Begin(NSSavePanel *panel, NSWindow *parent, Finish finish, Desk desk, void (^begin)(Finish finish));

}
