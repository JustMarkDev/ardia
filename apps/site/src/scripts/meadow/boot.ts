import { mountChristmas } from "../christmas";
import { onSeason } from "../siteSeason";
import { resetSunrise, startSunrise } from "./clock";
import { cycleAt, SUNRISE_FROM } from "./cycle";
import { BayHunt } from "./iceberg";
import { createMeadow } from "./scene";
import { Snowfall } from "./snow";

function boot(hero: HTMLElement, winter: boolean, reducedMotion: boolean, hunt: BayHunt, flakes?: Snowfall) {
  const canvas = hero.querySelector<HTMLCanvasElement>("[data-meadow-canvas]");
  const fallback = () => hero.dispatchEvent(new Event("meadow:failed"));
  if (!canvas || !("WebGL2RenderingContext" in window)) {
    fallback();
    return;
  }

  let firstFrame = 0;
  const safety = window.setTimeout(fallback, 1400);
  try {
    const meadow = createMeadow({
      canvas,
      hero,
      winter,
      hunt,
      flakes,
      opening: winter ? [SUNRISE_FROM, cycleAt(0.15)] : undefined,
      reducedMotion,
      restWhenUnfocused: true,
      onFirstFrame() {
        clearTimeout(safety);
        firstFrame = requestAnimationFrame(() => {
          hero.dataset.meadow = "ready";
          startSunrise(hero);
        });
      },
    });
    if (meadow) {
      return {
        measureText: meadow.measureText,
        dispose() {
          clearTimeout(safety);
          cancelAnimationFrame(firstFrame);
          meadow.dispose();
          resetSunrise();
          hero.dataset.meadow = "";
        },
      };
    }
  } catch {
    clearTimeout(safety);
    fallback();
    return;
  }
  clearTimeout(safety);
  fallback();
}

function init(hero: HTMLElement) {
  const hunt = new BayHunt();
  const motion = matchMedia("(prefers-reduced-motion: reduce)");
  let flakes: Snowfall | undefined;
  let removeEggs: (() => void) | undefined;
  let scene: ReturnType<typeof boot>;
  let winter: boolean | undefined;
  let intensity = 0;

  function start() {
    scene?.dispose();
    flakes = intensity && !motion.matches ? new Snowfall() : undefined;
    if (flakes) flakes.intensity = intensity;
    scene = boot(hero, Boolean(winter), motion.matches, hunt, flakes);
  }
  motion.addEventListener("change", start);
  onSeason(({ snow, christmas }) => {
    if (christmas !== Boolean(removeEggs)) {
      removeEggs?.();
      removeEggs = christmas ? mountChristmas(hero) : undefined;
      scene?.measureText();
    }
    intensity = snow;
    if (winter !== (snow > 0)) {
      winter = snow > 0;
      start();
    } else if (flakes) {
      flakes.intensity = snow;
    }
  });
}

const hero = document.querySelector<HTMLElement>("[data-meadow]");
if (hero) init(hero);
