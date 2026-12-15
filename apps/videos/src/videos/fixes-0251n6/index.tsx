import { productChangelog } from "../../templates/ProductChangelog";
import segments from "./segments";

const film = productChangelog({
  id: "fixes-0251n6",
  release: "0.2.51-nightly.6",
  before: "0.2.51-nightly.5",
  channel: "nightly",
  segments,
});

export const meta = film.meta;
export default film.Video;
