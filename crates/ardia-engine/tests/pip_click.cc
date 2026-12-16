#include "ArdiaPiPClickMath.h"
#include "ArdiaPiPSeekMath.h"

#include <cassert>

using namespace ardia_pip_click;

int main() {
  const double width = 480;
  const double centre = ardia_pip_seek::SkipSecondsAt(240, width);
  const double left = ardia_pip_seek::SkipSecondsAt(40, width);
  const double right = ardia_pip_seek::SkipSecondsAt(440, width);
  assert(centre == 0 && left < 0 && right > 0);

  const Press first{1, centre, false, false, false, false};
  assert(LeavesCentreClick(first, 0));
  assert(LeavesCentreClick(first, 2.9));
  assert(!LeavesCentreClick(first, 3));
  assert(ReleaseOf(first, 0) == Release::Nothing);

  const Press second{2, centre, false, false, true, false};
  assert(BacksToTab(second));
  assert(ReleaseOf(second, 0) == Release::BackToTab);
  assert(ReleaseOf(second, 2.9) == Release::BackToTab);
  assert(ReleaseOf(second, 3) == Release::Nothing);
  assert(!LeavesCentreClick(second, 0));

  assert(!BacksToTab({2, centre, false, false, false, false}));
  assert(!BacksToTab({3, centre, false, false, true, false}));
  assert(!BacksToTab({1, centre, false, false, true, false}));
  assert(!BacksToTab({2, centre, true, false, true, false}));
  assert(!BacksToTab({2, centre, false, true, true, false}));
  assert(!BacksToTab({2, left, false, false, true, false}));
  assert(!BacksToTab({2, right, false, false, true, false}));

  assert(ReleaseOf({2, left, false, false, true, false}, 0) == Release::Skip);
  assert(ReleaseOf({3, right, false, false, false, false}, 0) == Release::Skip);
  assert(ReleaseOf({1, left, false, false, false, false}, 0) == Release::Skip);
  assert(ReleaseOf({1, left, false, false, false, false}, 3) == Release::Nothing);
  assert(!LeavesCentreClick({1, left, false, false, false, false}, 0));

  const Press handle{1, 0, true, true, false, false};
  assert(ReleaseOf(handle, 0) == Release::Unstash);
  assert(ReleaseOf(handle, 2.9) == Release::Unstash);
  assert(ReleaseOf(handle, 3) == Release::Nothing);
  assert(!LeavesCentreClick(handle, 0));
  assert(ReleaseOf({2, 0, true, true, true, false}, 0) == Release::Unstash);

  assert(!LeavesCentreClick({1, centre, false, true, false, false}, 0));
  assert(ReleaseOf({1, centre, false, true, false, false}, 0) == Release::Nothing);

  assert(PassesDoubleClick({2, centre, false, false, false, false}));
  assert(PassesDoubleClick({3, centre, false, false, true, false}));
  assert(!PassesDoubleClick(second));
  assert(!PassesDoubleClick({2, left, false, false, false, false}));
  assert(!PassesDoubleClick({2, 0, true, true, false, false}));
  assert(!PassesDoubleClick(first));

  CentreClickMemory memory;
  NoteRelease(memory, 7, first, 0);
  assert(TakeCentreClick(memory, 7));
  assert(!TakeCentreClick(memory, 7));

  NoteRelease(memory, 7, first, 0);
  assert(!TakeCentreClick(memory, 8));
  assert(!TakeCentreClick(memory, 7));

  NoteRelease(memory, 7, first, 0);
  TakeCentreClick(memory, 7);
  const Press afterEdgeResize{2, centre, false, false, TakeCentreClick(memory, 7), false};
  assert(!BacksToTab(afterEdgeResize));
  assert(ReleaseOf(afterEdgeResize, 0) == Release::Nothing);

  NoteRelease(memory, 7, first, 0);
  NoteRelease(memory, 7, {1, centre, false, false, false, false}, 3);
  assert(!TakeCentreClick(memory, 7));
  NoteRelease(memory, 7, first, 0);
  NoteRelease(memory, 7, {1, left, false, false, false, false}, 0);
  assert(!TakeCentreClick(memory, 7));
  NoteRelease(memory, 7, first, 0);
  assert(!TakeCentreClick(memory, 0));

  assert(ReleaseOf({1, left, false, false, false, true}, 0) == Release::Nothing);
  assert(ReleaseOf({1, right, false, false, false, true}, 0) == Release::Nothing);
  assert(ReleaseOf({1, right, false, false, false, true}, 2.9) == Release::Nothing);
  assert(ReleaseOf({1, 0, true, true, false, true}, 0) == Release::Unstash);
  assert(ReleaseOf({2, centre, false, false, true, true}, 0) == Release::BackToTab);
  assert(!PassesDoubleClick({2, left, false, false, false, true}));

  FocusMemory focus;
  assert(PressFocuses(focus, 7));
  assert(!PressFocuses(focus, 7));
  assert(ReleaseOf({1, left, false, false, false, PressFocuses(focus, 7)}, 0) == Release::Skip);
  assert(PressFocuses(focus, 8));
  assert(PressFocuses(focus, 7));
  assert(PressFocuses(focus, 0));
  assert(PressFocuses(focus, 7));
  LoseFocus(focus);
  assert(PressFocuses(focus, 7));
  assert(!PressFocuses(focus, 7));
  return 0;
}
