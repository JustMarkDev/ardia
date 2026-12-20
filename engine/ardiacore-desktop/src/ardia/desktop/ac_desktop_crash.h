#ifndef ARDIA_DESKTOP_AC_DESKTOP_CRASH_H_
#define ARDIA_DESKTOP_AC_DESKTOP_CRASH_H_

#include "base/process/kill.h"
#include "base/values.h"

namespace ardia::desktop {

template <typename Status>
const char* RendererStatus(Status status) {
  if constexpr (requires { Status::TERMINATION_STATUS_INTEGRITY_FAILURE; }) {
    if (status == Status::TERMINATION_STATUS_INTEGRITY_FAILURE) {
      return "integrity";
    }
  }
  switch (status) {
    case base::TERMINATION_STATUS_ABNORMAL_TERMINATION:
      return "abnormal";
    case base::TERMINATION_STATUS_PROCESS_WAS_KILLED:
      return "killed";
    case base::TERMINATION_STATUS_PROCESS_CRASHED:
      return "crashed";
    case base::TERMINATION_STATUS_OOM:
      return "oom";
    case base::TERMINATION_STATUS_LAUNCH_FAILED:
      return "launchFailed";
    default:
      return "unknown";
  }
}

inline base::DictValue RendererCrash(base::TerminationStatus status, int code) {
  const char* name = RendererStatus(status);
  base::DictValue data;
  data.Set("status", name);
  data.Set("reason", name);
  data.Set("code", code);
  return data;
}

}

#endif
