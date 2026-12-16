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

void SafariMeasurements() {
  const Layout layout = LayoutFor(437, 245, false, 900);
  Expect(Near(layout.close.centre_x(), 24) && Near(layout.close.centre_y(), 24), "close sits 24pt into the top left", 437, 245);
  Expect(Near(layout.back_to_tab.centre_x(), 413) && Near(layout.back_to_tab.centre_y(), 24), "back to tab sits 24pt into the top right", 437, 245);
  Expect(Near(layout.close.width, 34) && Near(layout.back_to_tab.height, 34), "corner buttons are 34pt circles", 437, 245);
  Expect(Near(layout.play_pause.width, 64) && Near(layout.play_pause.centre_x(), 218.5f) && Near(layout.play_pause.centre_y(), 122.5f), "play is a centred 64pt circle", 437, 245);
  Expect(layout.shows_skip && Near(layout.replay.width, 48) && Near(layout.play_pause.centre_x() - layout.replay.centre_x(), 76) && Near(layout.forward.centre_x() - layout.play_pause.centre_x(), 76), "skips are 48pt circles 76pt either side", 437, 245);
  Expect(Near(layout.timeline.x, 7) && Near(layout.timeline.right(), 430) && Near(layout.timeline.bottom(), 237) && Near(layout.timeline.height, 34), "timeline is a 34pt capsule 7pt in and 8pt up", 437, 245);
  Expect(layout.shows_labels && Near(layout.elapsed.x, 24) && Near(layout.remaining.right(), 413), "time labels sit 17pt inside the capsule", 437, 245);
  Expect(Near(layout.track.height, 7) && Near(layout.track.centre_y(), layout.timeline.centre_y()), "track is a 7pt bar centred in the capsule", 437, 245);
  Expect(Near(layout.track.x, layout.elapsed.right() + 9) && Near(layout.track.right(), layout.remaining.x - 9), "track keeps 9pt from both labels", 437, 245);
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
        Expect(layout.shows_timeline != live, "live video hides the timeline", width, height);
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
  Expect(PlayedWidth(300, 7, 0) == 0, "nothing played draws no fill", 300, 7);
  Expect(Near(PlayedWidth(300, 7, 0.01), 7), "an early playhead is a round dot as wide as the track is tall", 300, 7);
  Expect(Near(PlayedWidth(300, 7, 0.5), 150), "halfway fills half the track", 300, 7);
  Expect(Near(PlayedWidth(300, 7, 3), 300) && PlayedWidth(300, 7, NAN) == 0 && PlayedWidth(0, 7, 0.5) == 0, "the fill stays inside the track", 300, 7);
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
  SafariMeasurements();
  EverySizeFits();
  SmallestWindowCompacts();
  UnknownDurationHidesTimeline();
  GlassLooksLikeSafari();
  PlayedFillMatchesSafari();
  TimeFormats();
  return failures == 0 ? 0 : 1;
}
