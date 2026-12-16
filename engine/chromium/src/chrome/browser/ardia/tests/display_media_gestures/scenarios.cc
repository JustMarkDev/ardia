#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <string>

#include "ardia/core/ac_display_media_gestures.h"

namespace {

using Clock = std::chrono::steady_clock;
using Gestures = ardiacore::RecentGestures<std::string, Clock::time_point, Clock::duration>;

constexpr Clock::duration kLifespan = std::chrono::seconds(30);
constexpr size_t kCapacity = 4;
const std::string kSlack = "https://app.slack.com";
const std::string kAds = "https://ads.example";

int failures = 0;

void Expect(bool ok, const char* what) {
  if (!ok) {
    std::printf("FAIL %s\n", what);
    ++failures;
  }
}

Clock::time_point At(int seconds) {
  return Clock::time_point{} + std::chrono::hours(1) + std::chrono::seconds(seconds);
}

void NoGestureNeverAllows() {
  Gestures gestures(kLifespan, kCapacity);
  Expect(!gestures.Allows(kSlack, At(0)), "a page nobody clicked can't ask at load");
}

void AClickInTheHuddleWindowLetsItsOpenerAskSecondsLater() {
  Gestures gestures(kLifespan, kCapacity);
  gestures.Note(kSlack, At(0));
  Expect(gestures.Allows(kSlack, At(0)), "the click's own moment counts");
  Expect(gestures.Allows(kSlack, At(8)), "eight seconds after the click, past transient activation, still counts");
  Expect(gestures.Allows(kSlack, At(0) + kLifespan - std::chrono::nanoseconds(1)), "just inside the lifespan counts");
  Expect(!gestures.Allows(kSlack, At(0) + kLifespan), "the lifespan ends the gesture");
  Expect(!gestures.Allows(kSlack, At(600)), "a click long ago never counts");
}

void AnotherSitesClickNeverCounts() {
  Gestures gestures(kLifespan, kCapacity);
  gestures.Note(kAds, At(0));
  Expect(!gestures.Allows(kSlack, At(1)), "a click on another site's popup doesn't unlock this site");
  Expect(gestures.Allows(kAds, At(1)), "it still counts for its own site");
}

void AReadingBeforeTheClickNeverCounts() {
  Gestures gestures(kLifespan, kCapacity);
  gestures.Note(kSlack, At(10));
  Expect(!gestures.Allows(kSlack, At(9)), "a request stamped before the click doesn't count");
}

void ANewerClickRestartsTheLifespan() {
  Gestures gestures(kLifespan, kCapacity);
  gestures.Note(kSlack, At(0));
  gestures.Note(kSlack, At(25));
  Expect(gestures.size() == 1, "one site holds one gesture");
  Expect(gestures.Allows(kSlack, At(40)), "the newer click counts on its own clock");
  Expect(!gestures.Allows(kSlack, At(55)), "and ends on its own clock");
}

void ExpiredAndExcessGesturesAreDropped() {
  Gestures gestures(kLifespan, kCapacity);
  for (int site = 0; site < 10; ++site) {
    gestures.Note("https://site" + std::to_string(site) + ".example", At(site));
    Expect(gestures.size() <= kCapacity, "the ledger never passes its capacity");
  }
  Expect(!gestures.Allows("https://site0.example", At(10)), "the oldest site is evicted at capacity");
  Expect(gestures.Allows("https://site9.example", At(10)), "the newest site is kept");
  gestures.Note(kSlack, At(100));
  Expect(gestures.size() == 1, "a click after every lifespan ends drops the expired gestures");
  gestures.Clear();
  Expect(!gestures.Allows(kSlack, At(101)), "a cleared ledger allows nothing");
}

void ZeroCapacityStillHoldsTheLatest() {
  Gestures gestures(kLifespan, 0);
  gestures.Note(kAds, At(0));
  gestures.Note(kSlack, At(1));
  Expect(gestures.size() == 1, "a zero capacity holds one gesture");
  Expect(gestures.Allows(kSlack, At(2)), "the latest gesture counts");
}

}

int main() {
  NoGestureNeverAllows();
  AClickInTheHuddleWindowLetsItsOpenerAskSecondsLater();
  AnotherSitesClickNeverCounts();
  AReadingBeforeTheClickNeverCounts();
  ANewerClickRestartsTheLifespan();
  ExpiredAndExcessGesturesAreDropped();
  ZeroCapacityStillHoldsTheLatest();
  if (failures) {
    std::printf("%d failures\n", failures);
    return EXIT_FAILURE;
  }
  std::printf("display media gesture scenarios passed\n");
  return EXIT_SUCCESS;
}
