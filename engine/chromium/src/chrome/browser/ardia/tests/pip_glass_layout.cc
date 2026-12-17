#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <string>

#include "ac_pip_glass_layout.h"

using namespace ardia_pip_glass;

int failures = 0;

void Expect(bool condition, const char* what, float width, float height) {
  if (!condition) {
    std::fprintf(stderr, "%gx%g: %s\n", width, height, what);
    ++failures;
  }
}

bool Near(float a, float b) { return std::fabs(a - b) < 0.01f; }

bool Inside(const Box& inner, float width, float height) {
  return inner.x >= 0 && inner.y >= 0 && inner.right() <= width && inner.bottom() <= height;
}

void ControlMeasurements() {
  const Layout layout = LayoutFor(320, 180, false, 900);
  Expect(Near(layout.close.centre_x(), 297) && Near(layout.close.centre_y(), 23),
         "close sits 23pt into the top right", 320, 180);
  Expect(Near(layout.back_to_tab.centre_x(), 23) && Near(layout.back_to_tab.centre_y(), 23),
         "back to tab sits 23pt into the top left", 320, 180);
  Expect(Near(layout.close.width, 26) && Near(layout.back_to_tab.height, 26),
         "corner buttons are 26pt circles", 320, 180);
  Expect(Near(layout.play_pause.width, 40) && Near(layout.play_pause.centre_x(), 160) &&
             Near(layout.play_pause.centre_y(), 90),
         "play is a centred 40pt circle", 320, 180);
  Expect(layout.shows_skip && Near(layout.replay.width, 30) && Near(layout.forward.width, 30) &&
             Near(layout.replay.centre_x(), 112) && Near(layout.forward.centre_x(), 208),
         "skips are 30pt circles 48pt either side", 320, 180);
  Expect(Near(layout.track.x, 16) && Near(layout.track.right(), 304) &&
             Near(layout.track.centre_y(), 164) && Near(layout.track.height, 4),
         "the 4pt line spans the bottom with 16pt insets", 320, 180);
  Expect(Near(layout.scrub.height, 20) && Near(layout.scrub.centre_y(), layout.track.centre_y()) &&
             Near(layout.scrub.x, layout.track.x) && Near(layout.scrub.right(), layout.track.right()),
         "the scrub target surrounds the entire line", 320, 180);
  Expect(layout.shows_labels && Near(layout.elapsed.x, layout.track.x) &&
             Near(layout.remaining.right(), layout.track.right()) &&
             layout.elapsed.bottom() <= layout.scrub.y && layout.remaining.bottom() <= layout.scrub.y,
         "times sit above the ends without changing the scrub target", 320, 180);
  Expect(!layout.DetailsAt(40, 90) && layout.DetailsAt(40, 164) &&
             layout.DetailsAt(112, 90) && layout.DetailsAt(208, 90) && layout.DetailsAt(160, 90),
         "times and skips appear over the timeline and playback controls", 320, 180);
}

void EverySizeFits() {
  for (float width = 260; width <= 1400; width += 37) {
    for (float height = 146; height <= 800; height += 23) {
      for (bool live : {false, true}) {
        const Layout layout = LayoutFor(width, height, live, 5400);
        for (const Box& box : {layout.close, layout.back_to_tab, layout.play_pause, layout.replay, layout.forward, layout.timeline}) {
          Expect(box.empty() || Inside(box, width, height), "every control stays inside the window", width, height);
        }
        Expect(!layout.close.Intersects(layout.back_to_tab), "corner buttons never touch", width, height);
        for (const Box& centre : {layout.play_pause, layout.replay, layout.forward}) {
          Expect(!centre.Intersects(layout.close) && !centre.Intersects(layout.back_to_tab) && !centre.Intersects(layout.timeline), "centre controls clear the corners and timeline", width, height);
        }
        Expect(!layout.replay.Intersects(layout.play_pause) && !layout.forward.Intersects(layout.play_pause), "skips clear play", width, height);
        Expect(layout.shows_timeline != live && layout.shows_skip != live, "live video hides seeking controls", width, height);
        Expect(!layout.shows_timeline || layout.track.width > 0, "a shown timeline has a track", width, height);
        Expect(!layout.shows_timeline || Inside(layout.track, width, height), "track stays inside", width, height);
        Expect(layout.centre_scale >= kSmallestCentreScale && layout.centre_scale <= 1, "centre scale is bounded", width, height);
      }
    }
  }
}

void SmallestWindowCompacts() {
  const Layout layout = LayoutFor(260, 146, false, 600);
  Expect(layout.centre_scale < 1, "the smallest window shrinks the centre controls", 260, 146);
  Expect(layout.shows_skip, "the smallest window still fits skips", 260, 146);
  Expect(layout.shows_labels, "the smallest window keeps time labels", 260, 146);
}

void GlassLooksLikeSafari() {
  const GlassLook glass = LookFor(true, false);
  Expect(glass.style == GlassStyle::kClear, "glass is Clear Liquid Glass like Safari", 0, 0);
  Expect(!glass.hairline, "clear glass draws no hairline", 0, 0);
  Expect(Near(glass.scrim, 0.4f) && Near(glass.under_glass_scrim, 0.25f), "the hover scrim is Safari's 40% and lighter under the glass", 0, 0);
  const GlassLook contrast = LookFor(true, true);
  Expect(contrast.style == GlassStyle::kRegular && contrast.hairline && Near(contrast.scrim, 0.55f), "Increase Contrast frosts the glass, outlines it and darkens the scrim", 0, 0);
  const GlassLook vibrancy = LookFor(false, false);
  Expect(vibrancy.hairline && Near(vibrancy.under_glass_scrim, vibrancy.scrim), "the vibrancy fallback is outlined and evenly dimmed", 0, 0);
}

void PlayedFillMatchesSafari() {
  for (float height : {4.f, 8.f}) {
    Expect(PlayedWidth(300, height, 0) == 0, "nothing played draws no fill", 300, height);
    Expect(Near(PlayedWidth(300, height, 0.01), height), "an early playhead is a round dot as wide as the track is tall", 300, height);
    Expect(Near(PlayedWidth(300, height, 0.5), 150), "halfway fills half the track", 300, height);
    Expect(Near(PlayedWidth(300, height, 3), 300) && PlayedWidth(300, height, NAN) == 0 && PlayedWidth(0, height, 0.5) == 0, "the fill stays inside the track", 300, height);
  }
}

void UnknownDurationHidesTimeline() {
  Expect(!LayoutFor(437, 245, false, 0).shows_timeline, "an unknown duration hides the timeline", 437, 245);
}

void TimeFormats() {
  const std::pair<double, const char*> cases[] = {{0, "0:00"}, {59.4, "0:59"}, {236, "3:56"}, {664, "11:04"}, {3600, "1:00:00"}, {3725, "1:02:05"}, {-3, "0:00"}, {NAN, "0:00"}};
  for (const auto& [seconds, text] : cases) {
    if (FormatTime(seconds) != text) {
      std::fprintf(stderr, "FormatTime(%g) = %s, want %s\n", seconds, FormatTime(seconds).c_str(), text);
      ++failures;
    }
  }
  if (FormatRemaining(664) != "\xE2\x88\x92" "11:04") {
    std::fprintf(stderr, "FormatRemaining(664) = %s\n", FormatRemaining(664).c_str());
    ++failures;
  }
  Expect(LabelWidth(900, true) > LabelWidth(900, false) && LabelWidth(3600, false) > LabelWidth(900, false), "label slots grow with sign and hours", 0, 0);
}

int main() {
  ControlMeasurements();
  EverySizeFits();
  SmallestWindowCompacts();
  UnknownDurationHidesTimeline();
  GlassLooksLikeSafari();
  PlayedFillMatchesSafari();
  TimeFormats();
  return failures == 0 ? 0 : 1;
}
