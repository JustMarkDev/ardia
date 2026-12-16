// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_engine.h"

#include "base/command_line.h"

AC_ARGS_CALL(ac_tabs_last_tab_policy) {
  call.TakeReply().Send(base::DictValue().Set(
      "closesWindow", base::CommandLine::ForCurrentProcess()->GetSwitchValueASCII(
                          "close-window-with-last-tab") != "never"));
}
