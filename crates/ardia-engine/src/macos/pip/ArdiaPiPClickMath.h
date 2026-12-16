#pragma once

#include "ArdiaPiPSeekMath.h"

namespace ardia_pip_click {

struct Press {
  long clickCount;
  double skipSeconds;
  bool onHandle;
  bool stashed;
  bool followsCentreClick;
  bool focuses;
};

enum class Release { Nothing, Skip, Unstash, BackToTab };

inline bool OnCentre(const Press& press) { return !press.onHandle && !press.stashed && press.skipSeconds == 0; }

inline bool BacksToTab(const Press& press) {
  return press.clickCount == 2 && press.followsCentreClick && OnCentre(press);
}

inline bool PassesDoubleClick(const Press& press) {
  return press.clickCount > 1 && !press.onHandle && press.skipSeconds == 0 && !BacksToTab(press);
}

inline Release ReleaseOf(const Press& press, double travel) {
  if (!ardia_pip_seek::IsClick(travel)) return Release::Nothing;
  if (press.onHandle) return Release::Unstash;
  if (press.skipSeconds != 0) return press.focuses ? Release::Nothing : Release::Skip;
  if (BacksToTab(press)) return Release::BackToTab;
  return Release::Nothing;
}

inline bool LeavesCentreClick(const Press& press, double travel) {
  return press.clickCount == 1 && OnCentre(press) && ardia_pip_seek::IsClick(travel);
}

struct CentreClickMemory {
  long window = 0;
};

inline bool TakeCentreClick(CentreClickMemory& memory, long window) {
  const bool follows = window != 0 && memory.window == window;
  memory.window = 0;
  return follows;
}

struct FocusMemory {
  long window = 0;
};

inline bool PressFocuses(FocusMemory& memory, long window) {
  const bool focuses = window == 0 || memory.window != window;
  memory.window = window;
  return focuses;
}

inline void LoseFocus(FocusMemory& memory) { memory.window = 0; }

inline void NoteRelease(CentreClickMemory& memory, long window, const Press& press, double travel) {
  memory.window = LeavesCentreClick(press, travel) ? window : 0;
}

}
