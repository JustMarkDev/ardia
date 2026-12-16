import system from "./system.json";
import { cancelRender, continueRender, delayRender, staticFile } from "remotion";

const FACES: [string, string, FontFaceDescriptors][] = [
  [system.faces.sans.family, system.faces.sans.file, { weight: "100 900", style: "normal" }],
  [system.faces.mono.family, system.faces.mono.file, { weight: "100 800", stretch: "75% 112.5%", style: "normal" }],
];

let started = false;

export function loadDesignFonts() {
  if (started || typeof document === "undefined") {
    return;
  }
  started = true;
  const handle = delayRender("Ardia design fonts");
  Promise.all(
    FACES.map(([family, file, descriptors]) => {
      const face = new FontFace(family, `url(${staticFile(file)}) format("woff2")`, descriptors);
      document.fonts.add(face);
      return face.load();
    }),
  )
    .then(() => continueRender(handle))
    .catch((error: unknown) => {
      cancelRender(new Error(`Design fonts failed to load: ${String(error)} (run pnpm -C apps/videos prepare-assets)`));
    });
}
