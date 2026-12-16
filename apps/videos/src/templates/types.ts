export type Event = {
  t: number;
  x?: number;
  y?: number;
  down?: 1;
  up?: 1;
  hide?: 1;
  mark?: string;
};

export type Overlay = {
  file: string;
  t: number;
  until?: number;
  x: number;
  y: number;
  w: number;
  h: number;
};

export type Highlight = {
  t: number;
  until: number;
  x: number;
  y: number;
  w: number;
  h: number;
};

export type Dialog = {
  t: number;
  press: number;
  until?: number;
  x: number;
  y: number;
  title: string;
  message: string;
  confirmTitle: string;
  cancelTitle: string;
  suppression?: string;
  icon?: boolean;
};

export type Note = {
  t: number;
  until?: number;
  x: number;
  y: number;
  text: string;
};

export type Callout = {
  t: number;
  until?: number;
  text: string;
  tone?: "good" | "bad" | "plain";
  place?: "top" | "bottom";
};

export type Banner = {
  t: number;
  title: string;
  subtitle: string;
  body: string;
  silent: boolean;
};

export type MenuItem = {
  title?: string;
  checked?: boolean;
  symbol?: string;
  separator?: boolean;
  children?: MenuItem[];
};

export type MenuGeometry = {
  x: number;
  y: number;
  width: number;
  subX: number;
  subY: number;
  subWidth: number;
  row: number;
  separator: number;
  pad: number;
};

export type Menu = {
  t: number;
  sub: number | null;
  until: number;
  items: MenuItem[];
  geometry: MenuGeometry;
};

export type PageGone = {
  t: number;
  text: string;
};

export type WindowGone = {
  t: number;
  reopen: number;
  until: number;
};

export type Clip = {
  file?: string;
  still?: string;
  inS: number;
  outS: number;
  events: Event[];
  w: number;
  h: number;
  scale: number;
  overlays?: Overlay[];
  highlights?: Highlight[];
  dialogs?: Dialog[];
  notes?: Note[];
  callouts?: Callout[];
  banners?: Banner[];
  menus?: Menu[];
  gone?: PageGone | WindowGone;
};

export type Cam = [number, number];

export type Pointer = {
  x: number;
  y: number;
  pressed: boolean;
} | null;

export type Segment = {
  scene: string;
  title: string;
  body: string;
  cam: [number, number, number, number];
  zoom?: { from: number; to: number; cam: [number, number, number, number] };
  cursor?: boolean;
  ripple?: boolean;
  rate?: number;
  note?: string;
  beforeVersion?: string;
  afterVersion?: string;
  afterOnly?: string;
  length: number;
  before?: Clip;
  after: Clip;
};

export type UIComparison = Pick<Segment, "scene" | "title" | "body" | "cam" | "length" | "beforeVersion" | "afterVersion"> & {
  kind: "ui";
  before: `${string}.png`;
  after: `${string}.png`;
};

export type ChangelogSegment = Segment | UIComparison;
