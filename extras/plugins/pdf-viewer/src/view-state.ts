export type SignatureMode = "draw" | "type";

export type Ui = {
  menu: boolean;
  colors: boolean;
  jump: boolean;
  jumpText: string;
  hint: string | null;
  password: string;
  hoveredThumb: number | null;
  thumbScroll: number;
  thumbHeight: number;
  outlineOpen: Record<string, boolean>;
  signatureMode: SignatureMode;
  signatureStrokes: Array<Array<[number, number]>>;
  signatureDrawing: boolean;
  signatureText: string;
  signatureRemember: boolean;
};

export const SIGNATURE_PAD = { width: 360, height: 140 };

export function initialUi(): Ui {
  return {
    menu: false,
    colors: false,
    jump: false,
    jumpText: "",
    hint: null,
    password: "",
    hoveredThumb: null,
    thumbScroll: 0,
    thumbHeight: 600,
    outlineOpen: {},
    signatureMode: "draw",
    signatureStrokes: [],
    signatureDrawing: false,
    signatureText: "",
    signatureRemember: true,
  };
}

export type SetUi = (patch: Partial<Ui> | ((current: Ui) => Partial<Ui>)) => void;
