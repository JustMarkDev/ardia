import { productDemoChangelog } from "../../templates/ProductChangelog";

const film = productDemoChangelog({
  release: "ardia.dev",
  score: "launch/winter.wav",
  source: "launch/winter.mp4",
  shots: [
    {
      from: 6, to: 95,
      start: [204, 74, 4610, 7, -3],
      end: [192, -348, 4710, 4, -1],
    },
    {
      from: 95, to: 286,
      start: [182, 78, 1570, 0, 0],
      end: [498, 124, 1350, 5, -1],
      settle: [32, 92],
      caption: { text: "Peek", left: 105, top: 472, size: 146, delay: 74 },
    },
    {
      from: 286, to: 343,
      start: [-2190, 188, 3830, 0, 2],
      end: [-2360, 155, 4030, 0, 1],
    },
    {
      from: 343, to: 498,
      start: [76, 145, 1324, 0, 0],
      end: [103, 165, 1280, 0, -1],
      caption: { text: "Split\nView", left: 1474, top: 392, size: 142, delay: 12 },
    },
    {
      from: 498, to: 690,
      start: [-621, -98, 2780, 0, 0],
      end: [171, 76, 1578, 0, 0],
      settle: [82, 158],
    },
  ],
});

export const meta = film.meta;
export default film.Video;
