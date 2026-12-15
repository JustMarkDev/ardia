import { popoverChecks } from "./popovers";

type GlassMode = "dark" | "light" | "dropdown" | "popover" | "popover-light" | "btn-primary" | "btn-secondary";

type GlassPreset = {
  refract: number;
  height: number;
  aberr: number;
  rim: number;
  zoom: number;
  frostLod: number;
  frostEdgeLod: number;
  faceOpacity: number;
  faceMaxLumaComp: number;
  faceCm: readonly [readonly number[], readonly number[], readonly number[]];
  bleedCm: readonly [readonly number[], readonly number[], readonly number[]];
  edgeBleedOpacity: number;
  ringShadowOpacity: number;
  rimBias: number;
  rimAdd: number;
};

const CLEAR_PRESET: GlassPreset = {
  refract: 42,
  height: 32,
  aberr: 10,
  rim: 0.0,
  zoom: 1.07,
  frostLod: 1.85,
  frostEdgeLod: 1.0,
  faceOpacity: 0.24,
  faceMaxLumaComp: 0.14,
  faceCm: [
    [1.03, 0, 0, 0.055],
    [0, 1.03, 0, 0.055],
    [0, 0, 1.05, 0.07],
  ],
  bleedCm: [
    [1.04, 0, 0, 0.015],
    [0, 1.04, 0, 0.015],
    [0, 0, 1.06, 0.02],
  ],
  edgeBleedOpacity: 0.08,
  ringShadowOpacity: 0.06,
  rimBias: 0.0,
  rimAdd: 0.0,
};

const PRESETS: Record<GlassMode, GlassPreset> = {
  dark: CLEAR_PRESET,
  light: CLEAR_PRESET,
  dropdown: {
    ...CLEAR_PRESET,
    zoom: 1.05,
    frostLod: 3.55,
    frostEdgeLod: 2.15,
    faceOpacity: 0.34,
    faceMaxLumaComp: 0.12,
    faceCm: [
      [1.02, 0, 0, 0.06],
      [0, 1.02, 0, 0.06],
      [0, 0, 1.04, 0.075],
    ],
    edgeBleedOpacity: 0.06,
    ringShadowOpacity: 0.08,
  },
  popover: {
    ...CLEAR_PRESET,
    zoom: 1.04,
    frostLod: 3.2,
    frostEdgeLod: 2.0,
    faceOpacity: 0.68,
    faceMaxLumaComp: 0.35,
    faceCm: [
      [0.34, 0, 0, 0.015],
      [0, 0.38, 0, 0.024],
      [0, 0, 0.54, 0.055],
    ],
    edgeBleedOpacity: 0.04,
    ringShadowOpacity: 0.14,
  },
  "popover-light": {
    ...CLEAR_PRESET,
    zoom: 1.04,
    frostLod: 3.2,
    frostEdgeLod: 2.0,
    faceOpacity: 0.72,
    faceMaxLumaComp: 0.04,
    faceCm: [
      [0.32, 0, 0, 0.64],
      [0, 0.32, 0, 0.63],
      [0, 0, 0.32, 0.61],
    ],
    edgeBleedOpacity: 0.04,
    ringShadowOpacity: 0.08,
  },
  "btn-primary": {
    ...CLEAR_PRESET,
    zoom: 1.04,
    frostLod: 2.8,
    frostEdgeLod: 1.6,
    faceOpacity: 0.9,
    faceMaxLumaComp: 0.25,
    faceCm: [
      [0.1, 0, 0, 0.065],
      [0, 0.1, 0, 0.056],
      [0, 0, 0.1, 0.048],
    ],
    edgeBleedOpacity: 0.05,
    ringShadowOpacity: 0.12,
  },
  "btn-secondary": {
    ...CLEAR_PRESET,
    zoom: 1.04,
    frostLod: 2.8,
    frostEdgeLod: 1.6,
    faceOpacity: 0.86,
    faceMaxLumaComp: 0.04,
    faceCm: [
      [0.14, 0, 0, 0.85],
      [0, 0.14, 0, 0.83],
      [0, 0, 0.14, 0.78],
    ],
    edgeBleedOpacity: 0.05,
    ringShadowOpacity: 0.08,
  },
};

const MAX_SUBS = 10;

const VS_SOURCE = `#version 300 es
precision highp float;
const vec2 POS[3] = vec2[3](vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
out vec2 vUv;
void main() {
  vec2 p = POS[gl_VertexID];
  vUv = p * 0.5 + 0.5;
  gl_Position = vec4(p, 0.0, 1.0);
}
`;

const GLASS_FS_SOURCE = `#version 300 es
precision highp float;
in vec2 vUv;
out vec4 fragColor;

uniform sampler2D uBackdrop;
uniform sampler2D uMeadow;
uniform float uMeadowMode;
uniform vec4 uMeadowRect;

uniform vec2 uResolution;
uniform float uDpr;
uniform float uCornerRadius;
uniform vec2 uTexOrigin;
uniform vec2 uTexScale;
uniform float uLensZoom;

uniform float uInnerRefractionAmount;
uniform float uInnerRefractionHeight;
uniform float uOuterRefractionAmount;
uniform float uOuterRefractionHeight;
uniform float uRefractionThreshold0;
uniform float uRefractionThreshold1;
uniform float uRefractionOpacity;

uniform float uEdgeBleedAmount;
uniform float uEdgeBleedHeight;
uniform float uEdgeBleedBlur;
uniform float uEdgeBleedOpacity;

uniform float uAberrationAmount;
uniform float uAberrationHeight;
uniform vec2 uAberrationDir;

uniform float uFaceOpacity;
uniform float uFaceMaxLumaComp;
uniform float uFrostLod;
uniform float uFrostEdgeLod;
uniform vec4 uFaceCm0;
uniform vec4 uFaceCm1;
uniform vec4 uFaceCm2;
uniform vec4 uBleedCm0;
uniform vec4 uBleedCm1;
uniform vec4 uBleedCm2;

uniform vec2 uKeyFillDir;
uniform float uKeyFillHeight;
uniform float uKeyFillSpread;
uniform float uKeyFillAmount;
uniform float uKeyFillEffectOffset;
uniform float uKeyFillColorBias;
uniform float uKeyFillAdd;

uniform float uRingShadowStrokeWidth;
uniform float uRingShadowRadius;
uniform float uRingShadowOpacity;
uniform vec2 uRingShadowOffset;

uniform int uSubCount;
uniform vec4 uSubRects[${MAX_SUBS}];
uniform float uSubRadii[${MAX_SUBS}];

float sat(float x) { return clamp(x, 0.0, 1.0); }
vec2 sat(vec2 x) { return clamp(x, 0.0, 1.0); }
vec3 sat(vec3 x) { return clamp(x, 0.0, 1.0); }

vec4 sampleScene(vec2 uv, float lod) {
  if (uMeadowMode > 1.5) {
    return vec4(textureLod(uMeadow, clamp(uv, vec2(0.001), vec2(0.999)), lod).rgb, 1.0);
  }
  vec4 fg = textureLod(uBackdrop, clamp(uv, vec2(0.001), vec2(0.999)), lod);
  if (uMeadowMode > 0.5 && fg.a < 0.999) {
    vec2 mUv = (uv - uMeadowRect.xy) / max(uMeadowRect.zw, vec2(1e-5));
    if (mUv.x >= 0.0 && mUv.x <= 1.0 && mUv.y >= 0.0 && mUv.y <= 1.0) {
      vec3 bg = textureLod(uMeadow, clamp(mUv, vec2(0.001), vec2(0.999)), lod).rgb;
      return vec4(mix(bg, fg.rgb, fg.a), 1.0);
    }
  }
  return fg;
}

float glassProfile(float negD, float invH, float amount) {
  float t = sat(negD * invH);
  float curve = 1.0 - sqrt(max(0.0, t * (2.0 - t)));
  return amount * curve;
}

float appleGaussCdf(float x) {
  x = clamp(x, -3.5, 3.5);
  float x2 = x * x;
  float p = 0.002954483;
  p = p * x2 - 0.034454346;
  p = p * x2 + 0.168212891;
  p = p * x2 - 0.560546875;
  return sat(p * x + 0.5);
}

float appleSupercircleCorner(vec2 q, vec2 halfSize, float radius) {
  float r = min(radius, min(halfSize.x, halfSize.y));
  float eff = r * 1.528665;
  vec2 delta = q - halfSize + vec2(eff);
  vec2 p = max(vec2(0.0), delta / max(eff, 1e-4));
  float lenP = length(p);
  float mx = max(p.x, p.y);
  float mn = min(p.x, p.y);
  float ratio = mx > 0.0 ? sat(mn / mx) : 0.0;
  float poly = 3.156009912 - ratio * 0.926054001;
  poly = poly * ratio - 3.641220093;
  poly = poly * ratio + 1.268030047;
  poly = poly * ratio + 0.268530995;
  float denom = 1.0 - ratio * ratio * sat(lenP) * poly;
  float dSuper = lenP + 1.0 - 1.0 / max(denom, 1e-4);
  vec2 circ = max(vec2(0.0), p * 1.528665 - vec2(0.528665));
  float dCirc = length(circ) * 0.654165566 + 0.345834434;
  float k = sat((1.528665 - min(halfSize.x, halfSize.y) / max(r, 1e-4)) * 1.891557217);
  float blend = mix(dSuper, dCirc, k);
  float inside = min(max(q.x - halfSize.x + mix(eff, r, k), q.y - halfSize.y + mix(eff, r, k)), 0.0);
  return inside + eff * (blend - 1.0);
}

float evalBoxSdf(vec2 px, vec2 center, vec2 halfSize, float radius) {
  return appleSupercircleCorner(abs(px - center), halfSize, radius);
}

vec2 evalBoxGrad(vec2 px, vec2 center, vec2 halfSize, float radius) {
  float eps = 0.75;
  vec2 g = vec2(
    evalBoxSdf(px + vec2(eps, 0.0), center, halfSize, radius) - evalBoxSdf(px - vec2(eps, 0.0), center, halfSize, radius),
    evalBoxSdf(px + vec2(0.0, eps), center, halfSize, radius) - evalBoxSdf(px - vec2(0.0, eps), center, halfSize, radius)
  );
  float l = length(g);
  return l > 1e-5 ? g / l : vec2(0.0, 1.0);
}

float radiusToLod(float r) {
  if (r <= 0.05) return 0.0;
  float adj = r < 2.0 ? r * 0.5 + 1.0 : r;
  return max(0.0, log2(max(adj, 1.0)));
}

vec3 applyColorMatrix(vec3 c, vec4 m0, vec4 m1, vec4 m2) {
  return vec3(
    dot(c, m0.rgb) + m0.a,
    dot(c, m1.rgb) + m1.a,
    dot(c, m2.rgb) + m2.a
  );
}

vec3 applyFaceLumaComp(vec3 c, float comp) {
  if (comp <= 0.0) return c;
  float luma = dot(vec3(0.2126, 0.7152, 0.0722), c);
  float scale = sat(1.0 - luma * comp);
  vec3 scaled = c * scale;
  float satBoost = 1.0 + (1.0 - scale) * 0.3;
  return mix(vec3(scale * luma), scaled, satBoost);
}

vec4 sampleFrosted(vec2 uv, float lod) {
  if (lod < 0.1) return sampleScene(uv, 0.0);
  vec2 o = uTexScale * pow(2.0, lod) * 0.72;
  vec2 od = o * 0.78;
  vec4 acc = sampleScene(uv, lod) * 0.24;
  acc += sampleScene(uv + vec2(o.x, 0.0), lod) * 0.11;
  acc += sampleScene(uv - vec2(o.x, 0.0), lod) * 0.11;
  acc += sampleScene(uv + vec2(0.0, o.y), lod) * 0.11;
  acc += sampleScene(uv - vec2(0.0, o.y), lod) * 0.11;
  acc += sampleScene(uv + vec2(od.x, od.y), lod) * 0.08;
  acc += sampleScene(uv + vec2(-od.x, od.y), lod) * 0.08;
  acc += sampleScene(uv + vec2(od.x, -od.y), lod) * 0.08;
  acc += sampleScene(uv + vec2(-od.x, -od.y), lod) * 0.08;
  return acc;
}

vec4 aberrateBackdrop(vec2 uv, vec2 offsetUv, float lod) {
  vec4 acc = vec4(0.0);
  for (int i = 0; i < 3; i++) {
    float w = 1.0 - float(i) / 3.0;
    vec4 s = sampleFrosted(uv + offsetUv * w, lod);
    acc.r += s.r * w;
    acc.g += s.g * (1.0 - w);
    acc.a += s.a;
  }
  for (int i = 0; i < 4; i++) {
    float w = float(i) / 3.0;
    vec4 s = sampleFrosted(uv - offsetUv * w, lod);
    acc.g += s.g * (1.0 - w);
    acc.b += s.b * w;
    acc.a += s.a;
  }
  return vec4(acc.r * 0.5, acc.g * (1.0 / 3.0), acc.b * 0.5, acc.a * (1.0 / 7.0));
}

float computeKeyFillHighlight(float d, float fw, vec2 grad, float height, float spread, float amount, float effectOffset) {
  if (height <= 0.0) return 0.0;
  float dEff = d + effectOffset;
  float negD = -dEff;
  if (dEff >= 0.5 * fw || negD >= height + 0.5 * fw) return 0.0;
  float t = sat(negD / height);
  float falloff = mix(t < 1.0 ? 1.0 : 0.0, 1.0 - t, 0.75);
  float innerEdge = sat((dEff + height) / fw + 0.5);
  float outerEdge = sat(negD / fw + 0.5);
  float mask = falloff * innerEdge * outerEdge;
  float dirDot = dot(uKeyFillDir, grad);
  float invSpread = 1.0 / max(1.0 - spread, 1e-6);
  vec2 twoSide = sat((vec2(dirDot, -dirDot) - vec2(spread)) * invSpread) * mask;
  vec2 compressed = twoSide / max(vec2(1.0) + amount * (vec2(1.0) - twoSide), vec2(1e-6));
  return compressed.x + compressed.y;
}

vec3 shadeGlass(vec2 baseUv, float d, float fw, vec2 grad, float refractAmt, float bevelH, float aberrAmt, float keyFillH, float innerFrostLod, float edgeFrostLod) {
  vec2 dispVec = grad * uTexScale;
  float negD = -d;

  float invInnerH = 1.0 / max(bevelH, 1e-4);
  float innerDisp = glassProfile(negD, invInnerH, refractAmt);
  vec2 refrUv = baseUv + innerDisp * dispVec;
  float frostLod = mix(innerFrostLod, edgeFrostLod, sat((d + bevelH) / max(bevelH, 1.0)));

  vec3 refracted;
  if (aberrAmt > 0.001) {
    vec2 rotGrad = vec2(
      uAberrationDir.x * grad.x - uAberrationDir.y * grad.y,
      uAberrationDir.y * grad.x + uAberrationDir.x * grad.y
    );
    float invAberrH = 1.0 / max(bevelH * 0.85, 1e-4);
    float aberrMag = glassProfile(negD, invAberrH, aberrAmt);
    if (aberrMag > 0.05) {
      refracted = aberrateBackdrop(refrUv, aberrMag * rotGrad * uTexScale, frostLod).rgb;
    } else {
      refracted = sampleFrosted(refrUv, frostLod).rgb;
    }
  } else {
    refracted = sampleFrosted(refrUv, frostLod).rgb;
  }

  if (uRefractionOpacity > 0.0) {
    float thr0 = -max(4.0 * uDpr, bevelH * 0.3);
    float rimBand = sat((d - thr0) / max(uRefractionThreshold1 - thr0, 1e-4));
    if (rimBand > 0.001) {
      float invOuterH = 1.0 / max(max(4.0 * uDpr, bevelH * 0.34), 1e-4);
      float outerDisp = glassProfile(negD, invOuterH, refractAmt * 0.85);
      vec2 outerUv = baseUv - outerDisp * dispVec;
      vec3 outerCol = sampleFrosted(outerUv, radiusToLod(2.4 * uDpr)).rgb;
      refracted = mix(refracted, outerCol, rimBand * rimBand * uRefractionOpacity);
    }
  }

  if (uFaceOpacity > 0.0) {
    vec3 cAdj = applyFaceLumaComp(refracted, uFaceMaxLumaComp);
    vec3 cMat = applyColorMatrix(cAdj, uFaceCm0, uFaceCm1, uFaceCm2);
    refracted = mix(refracted, cMat, uFaceOpacity);
  }

  if (uEdgeBleedOpacity > 0.0) {
    float bleedH = bevelH * 0.65;
    float edgeBand = sat((d + bleedH) / max(bleedH, 1e-4));
    if (edgeBand > 0.001) {
      float bleedDisp = glassProfile(negD, 1.0 / max(bleedH, 1e-4), refractAmt * 1.15);
      vec2 bleedUv = baseUv + bleedDisp * dispVec;
      vec3 bleedSample = sampleFrosted(bleedUv, radiusToLod(uEdgeBleedBlur)).rgb;
      vec3 bleedColor = applyColorMatrix(bleedSample, uBleedCm0, uBleedCm1, uBleedCm2);
      refracted = mix(refracted, bleedColor, edgeBand * edgeBand * uEdgeBleedOpacity);
    }
  }

  vec3 col = refracted;

  if (uKeyFillColorBias > 0.0 || uKeyFillAdd > 0.0) {
    float hi = computeKeyFillHighlight(d, fw, grad, keyFillH, uKeyFillSpread, uKeyFillAmount, uKeyFillEffectOffset);
    if (hi > 1e-6) {
      vec3 sCurve = vec3(3.0) - 2.0 * sat(col);
      col = col * (vec3(1.0) + uKeyFillColorBias * hi * sCurve) + vec3(uKeyFillAdd * hi);
    }
  }

  return col;
}

void main() {
  vec2 px = vUv * uResolution;
  vec2 halfSize = uResolution * 0.5;
  vec2 zoomedPx = halfSize + (px - halfSize) / max(uLensZoom, 1.0);
  vec2 baseUv = uTexOrigin + zoomedPx * uTexScale;

  float d = evalBoxSdf(px, halfSize, halfSize, uCornerRadius);
  float fw = max(fwidth(d), 1e-4);
  float coverage = sat(0.5 - d / fw);
  if (coverage <= 0.001) {
    fragColor = vec4(0.0);
    return;
  }

  vec2 grad = evalBoxGrad(px, halfSize, halfSize, uCornerRadius);
  vec3 col = shadeGlass(baseUv, d, fw, grad, uInnerRefractionAmount, uInnerRefractionHeight, uAberrationAmount, uKeyFillHeight, uFrostLod, uFrostEdgeLod);

  if (uRingShadowOpacity > 0.0) {
    float dRing = evalBoxSdf(px + uRingShadowOffset, halfSize, halfSize, uCornerRadius);
    float invR = 1.0 / max(uRingShadowRadius, 1e-6);
    float band = sat(appleGaussCdf(dRing * invR * 0.7071) - appleGaussCdf((dRing + uRingShadowStrokeWidth) * invR * 0.7071));
    col *= (1.0 - uRingShadowOpacity * band);
  }

  for (int i = 0; i < ${MAX_SUBS}; i++) {
    if (i >= uSubCount) break;
    vec4 sr = uSubRects[i];
    vec2 sc = sr.xy;
    vec2 sh = sr.zw;
    if (abs(px.x - sc.x) > sh.x + 8.0 * uDpr || abs(px.y - sc.y) > sh.y + 8.0 * uDpr) continue;
    float sd = evalBoxSdf(px, sc, sh, uSubRadii[i]);
    float sfw = max(fwidth(sd), 1e-4);
    float subRing = sat(1.0 - max(sd, 0.0) / (4.0 * uDpr)) * step(0.0, sd);
    col *= (1.0 - 0.08 * subRing * subRing);
    float scov = sat(0.5 - sd / sfw);
    if (scov > 0.001) {
      float subScale = min(1.0, min(sh.x, sh.y) * 2.0 / (48.0 * uDpr));
      vec2 sgrad = evalBoxGrad(px, sc, sh, uSubRadii[i]);
      vec2 subZoomed = sc + (px - sc) / 1.06;
      vec2 subUv = uTexOrigin + (halfSize + (subZoomed - halfSize) / max(uLensZoom, 1.0)) * uTexScale;
      vec3 scol = shadeGlass(
        subUv,
        sd,
        sfw,
        sgrad,
        max(8.0 * uDpr, uInnerRefractionAmount * subScale * 0.75),
        max(8.0 * uDpr, uInnerRefractionHeight * subScale * 0.75),
        max(2.0 * uDpr, uAberrationAmount * subScale * 0.7),
        max(1.5 * uDpr, uKeyFillHeight * subScale),
        uFrostLod * 0.85,
        uFrostEdgeLod * 0.85
      );
      col = mix(col, scol, scov);
    }
  }

  fragColor = vec4(sat(col), coverage);
}
`;

const PAD_CSS = 36;
const MAX_DIM = 1400;
const STRIP_BUFFER_Y = 380;
const STRIP_MARGIN_Y = 120;

interface ParsedBgLayer {
  kind: "linear" | "url";
  raw: string;
  blend: GlobalCompositeOperation;
  size: string;
}

interface CachedBgStyle {
  hidden: boolean;
  bgColor: string | null;
  radius: number;
  layers: ParsedBgLayer[];
}

const imageCache = new Map<string, HTMLImageElement>();
const pendingImages = new Set<string>();
const dataUrlCache = new Map<string, string>();
const patternCache = new WeakMap<CanvasRenderingContext2D, Map<HTMLImageElement, CanvasPattern | null>>();
let bgStyleCache = new WeakMap<Element, CachedBgStyle>();
let cachedInlineCss: string | null = null;

function loadTextureImage(src: string, onLoad: () => void): HTMLImageElement | null {
  const existing = imageCache.get(src);
  if (existing) return existing.complete && existing.naturalWidth > 0 ? existing : null;
  if (pendingImages.has(src)) return null;
  pendingImages.add(src);
  const img = new Image();
  img.crossOrigin = "anonymous";
  img.onload = () => {
    pendingImages.delete(src);
    imageCache.set(src, img);
    onLoad();
  };
  img.onerror = () => {
    pendingImages.delete(src);
  };
  img.src = src;
  imageCache.set(src, img);
  return null;
}

function imageToDataUrl(img: HTMLImageElement): string | null {
  const key = img.currentSrc || img.src;
  if (!key || key.startsWith("data:")) return key || null;
  const cached = dataUrlCache.get(key);
  if (cached) return cached;
  if (!img.complete || img.naturalWidth <= 0 || img.naturalHeight <= 0) return null;
  try {
    const maxEdge = 420;
    const sc = Math.min(1, maxEdge / Math.max(img.naturalWidth, img.naturalHeight));
    const c = document.createElement("canvas");
    c.width = Math.max(1, Math.round(img.naturalWidth * sc));
    c.height = Math.max(1, Math.round(img.naturalHeight * sc));
    const ctx = c.getContext("2d");
    if (!ctx) return null;
    ctx.drawImage(img, 0, 0, c.width, c.height);
    const url = c.toDataURL("image/png");
    dataUrlCache.set(key, url);
    return url;
  } catch {
    return null;
  }
}

function getInlineCss(): string {
  if (cachedInlineCss !== null) return cachedInlineCss;
  const chunks: string[] = [];
  for (const sheet of document.styleSheets) {
    try {
      for (const rule of sheet.cssRules) {
        if (rule instanceof CSSFontFaceRule) continue;
        const text = rule.cssText.replace(/url\((?!['"]?data:)[^)]+\)/g, "none");
        chunks.push(text);
      }
    } catch {}
  }
  chunks.push(
    "[data-lg-strip-root]{position:relative;overflow:hidden;margin:0;padding:0;background:transparent!important}",
    "[data-lg-strip-root] > section,[data-lg-strip-root] > footer{background:transparent!important;background-image:none!important}",
    "[data-lg-strip-root] .lg-canvas,[data-lg-strip-root] [popover],[data-lg-strip-root] .scene{display:none!important}",
  );
  cachedInlineCss = chunks.join("\n").replace(/&/g, "&amp;").replace(/</g, "&lt;");
  return cachedInlineCss;
}

function getPattern(ctx: CanvasRenderingContext2D, img: HTMLImageElement): CanvasPattern | null {
  let map = patternCache.get(ctx);
  if (!map) {
    map = new Map();
    patternCache.set(ctx, map);
  }
  if (map.has(img)) return map.get(img) ?? null;
  const pat = ctx.createPattern(img, "repeat");
  map.set(img, pat);
  return pat;
}

function splitCssList(text: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (ch === "(") depth++;
    else if (ch === ")") depth--;
    else if (ch === "," && depth === 0) {
      parts.push(text.slice(start, i).trim());
      start = i + 1;
    }
  }
  const tail = text.slice(start).trim();
  if (tail) parts.push(tail);
  return parts;
}

function isOpaqueish(color: string): boolean {
  return !!color && color !== "transparent" && !/rgba?\([^)]*,\s*0\s*\)$/.test(color) && !/\/\s*0\s*\)$/.test(color);
}

function compositeOpFor(blend: string): GlobalCompositeOperation {
  switch (blend) {
    case "soft-light":
      return "soft-light";
    case "multiply":
      return "multiply";
    case "screen":
      return "screen";
    case "overlay":
      return "overlay";
    case "darken":
      return "darken";
    case "lighten":
      return "lighten";
    default:
      return "source-over";
  }
}

function getCachedBgStyle(el: Element): CachedBgStyle {
  const hit = bgStyleCache.get(el);
  if (hit) return hit;
  const style = getComputedStyle(el);
  const hidden = style.visibility === "hidden" || parseFloat(style.opacity) <= 0.01;
  const bgColor = isOpaqueish(style.backgroundColor) ? style.backgroundColor : null;
  const radius = parseFloat(style.borderTopLeftRadius) || 0;
  const layers: ParsedBgLayer[] = [];
  if (style.backgroundImage && style.backgroundImage !== "none") {
    const rawLayers = splitCssList(style.backgroundImage);
    const sizes = splitCssList(style.backgroundSize || "auto");
    const blends = splitCssList(style.backgroundBlendMode || "normal");
    for (let i = rawLayers.length - 1; i >= 0; i--) {
      const raw = rawLayers[i]!;
      if (raw === "none") continue;
      const blend = compositeOpFor(blends[i % blends.length] ?? "normal");
      const size = sizes[i % sizes.length] ?? "auto";
      if (raw.startsWith("linear-gradient(")) {
        layers.push({ kind: "linear", raw, blend, size });
      } else {
        const urlMatch = /^url\((['"]?)(.*?)\1\)$/.exec(raw);
        if (urlMatch?.[2]) layers.push({ kind: "url", raw: urlMatch[2], blend, size });
      }
    }
  }
  const parsed: CachedBgStyle = { hidden, bgColor, radius, layers };
  bgStyleCache.set(el, parsed);
  return parsed;
}

function paintLinearGradient(ctx: CanvasRenderingContext2D, raw: string, w: number, h: number) {
  const inner = raw.slice(raw.indexOf("(") + 1, raw.lastIndexOf(")"));
  const tokens = splitCssList(inner);
  let angleDeg = 180;
  let firstStop = 0;
  const first = tokens[0] ?? "";
  const degMatch = /^([-\d.]+)deg$/i.exec(first);
  if (degMatch) {
    angleDeg = Number(degMatch[1]);
    firstStop = 1;
  } else if (/^to\s+/i.test(first)) {
    const dir = first.toLowerCase();
    if (dir.includes("right") && !dir.includes("top") && !dir.includes("bottom")) angleDeg = 90;
    else if (dir.includes("left") && !dir.includes("top") && !dir.includes("bottom")) angleDeg = 270;
    else if (dir.includes("top")) angleDeg = 0;
    else angleDeg = 180;
    firstStop = 1;
  }
  const stops = tokens.slice(firstStop);
  if (!stops.length) return;
  const rad = ((angleDeg - 90) * Math.PI) / 180;
  const dx = Math.cos(rad);
  const dy = Math.sin(rad);
  const halfLen = (Math.abs(w * dx) + Math.abs(h * dy)) * 0.5;
  const cx = w * 0.5;
  const cy = h * 0.5;
  const grad = ctx.createLinearGradient(cx - dx * halfLen, cy - dy * halfLen, cx + dx * halfLen, cy + dy * halfLen);
  stops.forEach((stop, i) => {
    const m = /^(.*?)(?:\s+([-\d.]+)(%|px))?$/.exec(stop.trim());
    if (!m) return;
    const color = m[1]!.trim();
    const pos = m[2]
      ? m[3] === "%"
        ? Number(m[2]) / 100
        : Number(m[2]) / Math.max(halfLen * 2, 1)
      : stops.length === 1
        ? 0
        : i / (stops.length - 1);
    try {
      grad.addColorStop(Math.min(1, Math.max(0, pos)), color);
    } catch {}
  });
  ctx.fillStyle = grad;
  ctx.fillRect(0, 0, w, h);
}

function paintElementBackgroundInDoc(
  ctx: CanvasRenderingContext2D,
  el: Element,
  originDocX: number,
  originDocY: number,
  regionW: number,
  regionH: number,
  onImageReady: () => void,
) {
  const rect = el.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return;
  const elDocX = rect.left + window.scrollX;
  const elDocY = rect.top + window.scrollY;
  if (elDocX + rect.width <= originDocX || elDocX >= originDocX + regionW || elDocY + rect.height <= originDocY || elDocY >= originDocY + regionH) {
    return;
  }
  const parsed = getCachedBgStyle(el);
  if (parsed.hidden || (!parsed.bgColor && !parsed.layers.length)) return;

  const bx = elDocX - originDocX;
  const by = elDocY - originDocY;
  const bw = rect.width;
  const bh = rect.height;
  const radius = Math.min(parsed.radius, bw * 0.5, bh * 0.5);

  ctx.save();
  ctx.beginPath();
  if (radius > 0.5) ctx.roundRect(bx, by, bw, bh, radius);
  else ctx.rect(bx, by, bw, bh);
  ctx.clip();

  if (parsed.bgColor) {
    ctx.fillStyle = parsed.bgColor;
    ctx.fillRect(bx, by, bw, bh);
  }

  for (const layer of parsed.layers) {
    ctx.save();
    ctx.globalCompositeOperation = layer.blend;
    if (layer.kind === "linear") {
      ctx.translate(bx, by);
      paintLinearGradient(ctx, layer.raw, bw, bh);
    } else {
      const img = loadTextureImage(layer.raw, onImageReady);
      if (img) {
        const parts = layer.size.split(/\s+/);
        let tw = img.naturalWidth;
        let th = img.naturalHeight;
        if (parts[0] && parts[0].endsWith("px")) {
          tw = parseFloat(parts[0]);
          th = parts[1] && parts[1].endsWith("px") ? parseFloat(parts[1]) : (tw * img.naturalHeight) / img.naturalWidth;
        } else if (parts[0] === "cover") {
          const sc = Math.max(bw / img.naturalWidth, bh / img.naturalHeight);
          tw = img.naturalWidth * sc;
          th = img.naturalHeight * sc;
        }
        const pat = getPattern(ctx, img);
        if (pat && tw >= 4 && th >= 4) {
          pat.setTransform(new DOMMatrix().translate(bx, by).scale(tw / img.naturalWidth, th / img.naturalHeight));
          ctx.fillStyle = pat;
          ctx.fillRect(0, 0, regionW, regionH);
        }
      }
    }
    ctx.restore();
  }

  ctx.restore();
}

interface BackdropSceneCache {
  sections: Element[];
  meadowHost: HTMLElement | null;
  meadowCanvas: HTMLCanvasElement | null;
}

function buildSceneCache(): BackdropSceneCache {
  return {
    sections: [...document.querySelectorAll("main > section, footer.foot")],
    meadowHost: document.querySelector<HTMLElement>("[data-meadow]"),
    meadowCanvas: document.querySelector<HTMLCanvasElement>("[data-meadow-canvas]"),
  };
}

function paintStaticBackgroundsInDoc(
  ctx: CanvasRenderingContext2D,
  host: HTMLElement | null,
  originDocX: number,
  originDocY: number,
  regionW: number,
  regionH: number,
  scene: BackdropSceneCache,
  includeAllSections: boolean,
  leaveHeroTransparent: boolean,
  onImageReady: () => void,
) {
  ctx.clearRect(0, 0, regionW, regionH);
  const bodyParsed = getCachedBgStyle(document.body);
  ctx.fillStyle = bodyParsed.bgColor ?? "#1d2b4c";
  ctx.fillRect(0, 0, regionW, regionH);
  paintElementBackgroundInDoc(ctx, document.body, originDocX, originDocY, regionW, regionH, onImageReady);

  if (includeAllSections) {
    for (const sec of scene.sections) {
      if (host && sec === host) continue;
      if (leaveHeroTransparent && sec === scene.meadowHost) continue;
      paintElementBackgroundInDoc(ctx, sec, originDocX, originDocY, regionW, regionH, onImageReady);
    }
  } else if (host) {
    const ancestors: Element[] = [];
    let cur: Element | null = host.parentElement;
    while (cur && cur !== document.body && cur !== document.documentElement) {
      ancestors.unshift(cur);
      cur = cur.parentElement;
    }
    for (const anc of ancestors) {
      paintElementBackgroundInDoc(ctx, anc, originDocX, originDocY, regionW, regionH, onImageReady);
    }
  }

  if (leaveHeroTransparent && scene.meadowCanvas) {
    const mr = scene.meadowCanvas.getBoundingClientRect();
    const mDocX = mr.left + window.scrollX;
    const mDocY = mr.top + window.scrollY;
    if (mr.width > 0 && mr.height > 0 && mDocX + mr.width > originDocX && mDocX < originDocX + regionW && mDocY + mr.height > originDocY && mDocY < originDocY + regionH) {
      ctx.clearRect(mDocX - originDocX, mDocY - originDocY, mr.width, mr.height);
    }
  }
}

function rasterizeHtmlStrip(
  originDocX: number,
  originDocY: number,
  stripW: number,
  stripH: number,
  scene: BackdropSceneCache,
): Promise<HTMLImageElement | null> {
  const viewW = Math.max(window.innerWidth, originDocX + stripW);
  const root = document.createElement("div");
  root.setAttribute("xmlns", "http://www.w3.org/1999/xhtml");
  root.setAttribute("data-lg-strip-root", "");
  root.setAttribute(
    "style",
    `position:relative;width:${viewW}px;height:${stripH}px;overflow:hidden;font-family:-apple-system,BlinkMacSystemFont,"Helvetica Neue",sans-serif;`,
  );

  let added = 0;
  for (const sec of scene.sections) {
    const rect = sec.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) continue;
    const secDocX = rect.left + window.scrollX;
    const secDocY = rect.top + window.scrollY;
    if (secDocY + rect.height <= originDocY || secDocY >= originDocY + stripH) continue;
    if (secDocX + rect.width <= originDocX || secDocX >= originDocX + stripW) continue;

    const clone = sec.cloneNode(true) as HTMLElement;
    clone.querySelectorAll("script, iframe, canvas, [popover], .scene").forEach((n) => n.remove());

    const liveImgs = sec.querySelectorAll<HTMLImageElement>("img");
    const cloneImgs = clone.querySelectorAll<HTMLImageElement>("img");
    const count = Math.min(liveImgs.length, cloneImgs.length);
    for (let i = 0; i < count; i++) {
      const liveImg = liveImgs[i]!;
      const cloneImg = cloneImgs[i]!;
      const ir = liveImg.getBoundingClientRect();
      const ix = ir.left + window.scrollX;
      const iy = ir.top + window.scrollY;
      if (ir.width > 0 && ir.height > 0 && ix + ir.width > originDocX && ix < originDocX + stripW && iy + ir.height > originDocY && iy < originDocY + stripH) {
        const dataUrl = imageToDataUrl(liveImg);
        if (dataUrl) {
          cloneImg.removeAttribute("srcset");
          cloneImg.removeAttribute("loading");
          cloneImg.setAttribute("src", dataUrl);
          continue;
        }
      }
      cloneImg.remove();
    }

    clone.style.position = "absolute";
    clone.style.left = `${secDocX}px`;
    clone.style.top = `${secDocY - originDocY}px`;
    clone.style.width = `${rect.width}px`;
    clone.style.height = `${rect.height}px`;
    clone.style.margin = "0";
    clone.style.boxSizing = "border-box";
    root.appendChild(clone);
    added++;
  }

  if (!added) return Promise.resolve(null);

  const htmlEl = document.documentElement;
  const htmlAttrs = [...htmlEl.attributes]
    .filter((a) => a.name === "class" || a.name.startsWith("data-"))
    .map((a) => `${a.name}="${a.value.replace(/"/g, "&quot;")}"`)
    .join(" ");

  const serializer = new XMLSerializer();
  const bodyXhtml = serializer.serializeToString(root);
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${viewW}" height="${stripH}"><foreignObject width="100%" height="100%"><html xmlns="http://www.w3.org/1999/xhtml" ${htmlAttrs}><head><style>${getInlineCss()}</style></head><body style="margin:0;padding:0;background:transparent">${bodyXhtml}</body></html></foreignObject></svg>`;

  return new Promise((resolve) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => resolve(null);
    img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
  });
}

const UNIFORM_NAMES = [
  "uBackdrop",
  "uMeadow",
  "uMeadowMode",
  "uMeadowRect",
  "uResolution",
  "uDpr",
  "uCornerRadius",
  "uTexOrigin",
  "uTexScale",
  "uLensZoom",
  "uInnerRefractionAmount",
  "uInnerRefractionHeight",
  "uOuterRefractionAmount",
  "uOuterRefractionHeight",
  "uRefractionThreshold0",
  "uRefractionThreshold1",
  "uRefractionOpacity",
  "uEdgeBleedAmount",
  "uEdgeBleedHeight",
  "uEdgeBleedBlur",
  "uEdgeBleedOpacity",
  "uAberrationAmount",
  "uAberrationHeight",
  "uAberrationDir",
  "uFaceOpacity",
  "uFaceMaxLumaComp",
  "uFrostLod",
  "uFrostEdgeLod",
  "uFaceCm0",
  "uFaceCm1",
  "uFaceCm2",
  "uBleedCm0",
  "uBleedCm1",
  "uBleedCm2",
  "uKeyFillDir",
  "uKeyFillHeight",
  "uKeyFillSpread",
  "uKeyFillAmount",
  "uKeyFillEffectOffset",
  "uKeyFillColorBias",
  "uKeyFillAdd",
  "uRingShadowStrokeWidth",
  "uRingShadowRadius",
  "uRingShadowOpacity",
  "uRingShadowOffset",
  "uSubCount",
  "uSubRects[0]",
  "uSubRadii[0]",
] as const;

interface CachedStrip {
  originDocX: number;
  originDocY: number;
  stripW: number;
  stripH: number;
  texW: number;
  texH: number;
  dpr: number;
  htmlReady: boolean;
}

class QuartzGlPipeline {
  readonly gl: WebGL2RenderingContext;
  readonly canvas: HTMLCanvasElement;
  private prog: WebGLProgram;
  private U: Record<string, WebGLUniformLocation | null> = {};
  private vao: WebGLVertexArrayObject | null;
  private tex: WebGLTexture | null;
  private meadowTex: WebGLTexture | null;
  private texW = 0;
  private texH = 0;
  private meadowTexW = 0;
  private meadowTexH = 0;
  private hasMeadowTex = false;
  private snapCanvas: HTMLCanvasElement;
  private snapCtx: CanvasRenderingContext2D;
  private lumaCanvas: HTMLCanvasElement;
  private lumaCtx: CanvasRenderingContext2D;
  private subRectBuf = new Float32Array(MAX_SUBS * 4);
  private subRadiiBuf = new Float32Array(MAX_SUBS);
  private strip: CachedStrip | null = null;
  private stripGen = 0;
  private stripBusy = false;

  constructor(canvas: HTMLCanvasElement, preserveBuffer = false) {
    this.canvas = canvas;
    const gl = canvas.getContext("webgl2", {
      antialias: false,
      alpha: true,
      depth: false,
      stencil: false,
      premultipliedAlpha: true,
      preserveDrawingBuffer: preserveBuffer,
      powerPreference: "high-performance",
    });
    if (!gl) throw new Error("WebGL2 unavailable");
    this.gl = gl;
    this.prog = this.link(VS_SOURCE, GLASS_FS_SOURCE);
    for (const name of UNIFORM_NAMES) this.U[name] = gl.getUniformLocation(this.prog, name);
    this.vao = gl.createVertexArray();
    gl.bindVertexArray(this.vao);

    this.tex = gl.createTexture();
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([29, 43, 76, 255]));

    this.meadowTex = gl.createTexture();
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, this.meadowTex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([29, 43, 76, 255]));

    this.snapCanvas = document.createElement("canvas");
    const sctx = this.snapCanvas.getContext("2d");
    if (!sctx) throw new Error("2D context unavailable");
    this.snapCtx = sctx;

    this.lumaCanvas = document.createElement("canvas");
    this.lumaCanvas.width = 8;
    this.lumaCanvas.height = 8;
    const lctx = this.lumaCanvas.getContext("2d", { willReadFrequently: true });
    if (!lctx) throw new Error("2D luma context unavailable");
    this.lumaCtx = lctx;
  }

  private compile(type: number, src: string): WebGLShader {
    const s = this.gl.createShader(type)!;
    this.gl.shaderSource(s, src);
    this.gl.compileShader(s);
    if (!this.gl.getShaderParameter(s, this.gl.COMPILE_STATUS)) {
      throw new Error(this.gl.getShaderInfoLog(s) ?? "shader error");
    }
    return s;
  }

  private link(vs: string, fs: string): WebGLProgram {
    const p = this.gl.createProgram()!;
    this.gl.attachShader(p, this.compile(this.gl.VERTEX_SHADER, vs));
    this.gl.attachShader(p, this.compile(this.gl.FRAGMENT_SHADER, fs));
    this.gl.linkProgram(p);
    if (!this.gl.getProgramParameter(p, this.gl.LINK_STATUS)) {
      throw new Error(this.gl.getProgramInfoLog(p) ?? "program error");
    }
    return p;
  }

  invalidateStrip() {
    this.strip = null;
    this.stripGen++;
    this.stripBusy = false;
  }

  uploadMeadowDirect(source: HTMLCanvasElement) {
    if (source.width < 2 || source.height < 2) return;
    const gl = this.gl;
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, this.meadowTex);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
    if (this.meadowTexW !== source.width || this.meadowTexH !== source.height) {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
      this.meadowTexW = source.width;
      this.meadowTexH = source.height;
    } else {
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, source);
    }
    gl.generateMipmap(gl.TEXTURE_2D);
    this.hasMeadowTex = true;
  }

  private uploadSnapCanvas() {
    const gl = this.gl;
    const w = this.snapCanvas.width;
    const h = this.snapCanvas.height;
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
    if (this.texW !== w || this.texH !== h) {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, this.snapCanvas);
      this.texW = w;
      this.texH = h;
    } else {
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, this.snapCanvas);
    }
    gl.generateMipmap(gl.TEXTURE_2D);
  }

  updateToneFromSource(
    host: HTMLElement,
    source: CanvasImageSource,
    srcW: number,
    srcH: number,
    sx: number,
    sy: number,
    sw: number,
    sh: number,
  ) {
    const cx = Math.max(0, Math.min(srcW - 1, Math.round(sx)));
    const cy = Math.max(0, Math.min(srcH - 1, Math.round(sy)));
    const cw = Math.max(1, Math.min(srcW - cx, Math.round(sw)));
    const ch = Math.max(1, Math.min(srcH - cy, Math.round(sh)));
    this.lumaCtx.clearRect(0, 0, 8, 8);
    this.lumaCtx.drawImage(source, cx, cy, cw, ch, 0, 0, 8, 8);
    const data = this.lumaCtx.getImageData(0, 0, 8, 8).data;
    let sum = 0;
    let count = 0;
    for (let i = 0; i < data.length; i += 4) {
      if (data[i + 3]! < 16) continue;
      sum += (data[i]! * 0.2126 + data[i + 1]! * 0.7152 + data[i + 2]! * 0.0722) / 255;
      count++;
    }
    if (count > 0) host.dataset.lgTone = sum / count > 0.54 ? "light" : "dark";
  }

  private renderQuad(
    rect: DOMRect,
    style: CSSStyleDeclaration,
    mode: GlassMode,
    dpr: number,
    uOrigin: number,
    vOrigin: number,
    texScaleX: number,
    texScaleY: number,
    meadowMode: number,
    meadowRect: readonly [number, number, number, number],
    direct: boolean,
    lensZoom: number,
    subHosts?: HTMLElement[],
    outCanvas?: HTMLCanvasElement,
  ): boolean {
    const outW = Math.max(2, Math.round(rect.width * dpr));
    const outH = Math.max(2, Math.round(rect.height * dpr));
    const gl = this.gl;

    if (direct) {
      if (this.canvas.width !== outW || this.canvas.height !== outH) {
        this.canvas.width = outW;
        this.canvas.height = outH;
      }
    } else if (outW > this.canvas.width || outH > this.canvas.height) {
      this.canvas.width = Math.max(this.canvas.width, Math.ceil(outW / 256) * 256);
      this.canvas.height = Math.max(this.canvas.height, Math.ceil(outH / 256) * 256);
    }

    gl.bindVertexArray(this.vao);
    gl.viewport(0, 0, outW, outH);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.useProgram(this.prog);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, this.meadowTex);

    const p = PRESETS[mode];
    const radiusStr = style.borderTopLeftRadius || "0px";
    const radiusCss = radiusStr.endsWith("%")
      ? (Math.min(rect.width, rect.height) * parseFloat(radiusStr)) / 100
      : parseFloat(radiusStr) || 0;
    const cornerPx = Math.min(radiusCss, Math.min(rect.width, rect.height) * 0.5) * dpr;
    const scaleFactor = Math.min(1, Math.min(rect.width, rect.height) / 48);
    const bevelH = Math.max(8, p.height * scaleFactor) * dpr;
    const refractAmt = Math.max(8, p.refract * scaleFactor) * dpr;
    const aberrAmt = Math.max(2, p.aberr * scaleFactor) * dpr;

    gl.uniform1i(this.U.uBackdrop, 0);
    gl.uniform1i(this.U.uMeadow, 1);
    gl.uniform1f(this.U.uMeadowMode, meadowMode);
    gl.uniform4f(this.U.uMeadowRect, meadowRect[0], meadowRect[1], meadowRect[2], meadowRect[3]);

    gl.uniform2f(this.U.uResolution, outW, outH);
    gl.uniform1f(this.U.uDpr, dpr);
    gl.uniform1f(this.U.uCornerRadius, cornerPx);
    gl.uniform2f(this.U.uTexOrigin, uOrigin, vOrigin);
    gl.uniform2f(this.U.uTexScale, texScaleX, texScaleY);
    gl.uniform1f(this.U.uLensZoom, lensZoom);

    gl.uniform1f(this.U.uInnerRefractionAmount, refractAmt);
    gl.uniform1f(this.U.uInnerRefractionHeight, bevelH);
    gl.uniform1f(this.U.uOuterRefractionAmount, refractAmt * 0.85);
    gl.uniform1f(this.U.uOuterRefractionHeight, Math.max(4 * dpr, bevelH * 0.34));
    gl.uniform1f(this.U.uRefractionThreshold0, -Math.max(4 * dpr, bevelH * 0.3));
    gl.uniform1f(this.U.uRefractionThreshold1, -0.5 * dpr);
    gl.uniform1f(this.U.uRefractionOpacity, 0.24);

    gl.uniform1f(this.U.uEdgeBleedAmount, refractAmt * 1.15);
    gl.uniform1f(this.U.uEdgeBleedHeight, bevelH * 0.65);
    gl.uniform1f(this.U.uEdgeBleedBlur, 4.0 * dpr);
    gl.uniform1f(this.U.uEdgeBleedOpacity, p.edgeBleedOpacity);

    gl.uniform1f(this.U.uAberrationAmount, aberrAmt);
    gl.uniform1f(this.U.uAberrationHeight, bevelH * 0.85);
    gl.uniform2f(this.U.uAberrationDir, 0.88, 0.47);

    gl.uniform1f(this.U.uFaceOpacity, p.faceOpacity);
    gl.uniform1f(this.U.uFaceMaxLumaComp, p.faceMaxLumaComp);
    gl.uniform1f(this.U.uFrostLod, p.frostLod);
    gl.uniform1f(this.U.uFrostEdgeLod, p.frostEdgeLod);
    gl.uniform4f(this.U.uFaceCm0, p.faceCm[0][0]!, p.faceCm[0][1]!, p.faceCm[0][2]!, p.faceCm[0][3]!);
    gl.uniform4f(this.U.uFaceCm1, p.faceCm[1][0]!, p.faceCm[1][1]!, p.faceCm[1][2]!, p.faceCm[1][3]!);
    gl.uniform4f(this.U.uFaceCm2, p.faceCm[2][0]!, p.faceCm[2][1]!, p.faceCm[2][2]!, p.faceCm[2][3]!);
    gl.uniform4f(this.U.uBleedCm0, p.bleedCm[0][0]!, p.bleedCm[0][1]!, p.bleedCm[0][2]!, p.bleedCm[0][3]!);
    gl.uniform4f(this.U.uBleedCm1, p.bleedCm[1][0]!, p.bleedCm[1][1]!, p.bleedCm[1][2]!, p.bleedCm[1][3]!);
    gl.uniform4f(this.U.uBleedCm2, p.bleedCm[2][0]!, p.bleedCm[2][1]!, p.bleedCm[2][2]!, p.bleedCm[2][3]!);

    gl.uniform2f(this.U.uKeyFillDir, -0.7071, 0.7071);
    gl.uniform1f(this.U.uKeyFillHeight, Math.max(1.5, 1.9 * scaleFactor) * dpr);
    gl.uniform1f(this.U.uKeyFillSpread, 0.22);
    gl.uniform1f(this.U.uKeyFillAmount, p.rim);
    gl.uniform1f(this.U.uKeyFillEffectOffset, 0.3 * dpr);
    gl.uniform1f(this.U.uKeyFillColorBias, p.rimBias);
    gl.uniform1f(this.U.uKeyFillAdd, p.rimAdd);

    gl.uniform1f(this.U.uRingShadowStrokeWidth, 2.0 * dpr);
    gl.uniform1f(this.U.uRingShadowRadius, 8.0 * dpr);
    gl.uniform1f(this.U.uRingShadowOpacity, p.ringShadowOpacity);
    gl.uniform2f(this.U.uRingShadowOffset, 0.0, 1.5 * dpr);

    let subCount = 0;
    if (subHosts?.length) {
      for (const sh of subHosts) {
        if (subCount >= MAX_SUBS) break;
        const sr = sh.getBoundingClientRect();
        if (sr.width < 6 || sr.height < 6) continue;
        const sst = getComputedStyle(sh);
        if (sst.display === "none" || sst.visibility === "hidden") continue;
        const cx = (sr.left - rect.left + sr.width * 0.5) * dpr;
        const cy = (rect.bottom - (sr.top + sr.height * 0.5)) * dpr;
        const hw = sr.width * 0.5 * dpr;
        const hh = sr.height * 0.5 * dpr;
        const rStr = sst.borderTopLeftRadius || "0px";
        const rCss = rStr.endsWith("%") ? (Math.min(sr.width, sr.height) * parseFloat(rStr)) / 100 : parseFloat(rStr) || 0;
        const base = subCount * 4;
        this.subRectBuf[base] = cx;
        this.subRectBuf[base + 1] = cy;
        this.subRectBuf[base + 2] = hw;
        this.subRectBuf[base + 3] = hh;
        this.subRadiiBuf[subCount] = Math.min(rCss, Math.min(sr.width, sr.height) * 0.5) * dpr;
        sh.setAttribute("data-lg-ready", "");
        subCount++;
      }
    }
    gl.uniform1i(this.U.uSubCount, subCount);
    if (subCount > 0) {
      gl.uniform4fv(this.U["uSubRects[0]"], this.subRectBuf);
      gl.uniform1fv(this.U["uSubRadii[0]"], this.subRadiiBuf);
    }

    gl.drawArrays(gl.TRIANGLES, 0, 3);

    if (!direct && outCanvas) {
      if (outCanvas.width !== outW || outCanvas.height !== outH) {
        outCanvas.width = outW;
        outCanvas.height = outH;
      }
      const outCtx = outCanvas.getContext("2d");
      if (!outCtx) return false;
      outCtx.clearRect(0, 0, outW, outH);
      outCtx.drawImage(this.canvas, 0, this.canvas.height - outH, outW, outH, 0, 0, outW, outH);
    }
    return true;
  }

  prewarmPopoverStrip(
    host: HTMLElement,
    estRect: { left: number; top: number; width: number; height: number },
    scene: BackdropSceneCache,
    onImageReady: () => void,
  ) {
    const popDocX = estRect.left + window.scrollX;
    const popDocY = estRect.top + window.scrollY;
    const s = this.strip;
    if (
      s &&
      s.htmlReady &&
      popDocX - PAD_CSS >= s.originDocX &&
      popDocX + estRect.width + PAD_CSS <= s.originDocX + s.stripW &&
      popDocY - s.originDocY >= STRIP_MARGIN_Y &&
      s.originDocY + s.stripH - (popDocY + estRect.height) >= STRIP_MARGIN_Y
    ) {
      return;
    }
    if (this.stripBusy) return;
    this.stripBusy = true;
    const gen = ++this.stripGen;
    const dpr = Math.min(window.devicePixelRatio || 1, 1.5);
    const originDocX = Math.floor(popDocX - PAD_CSS - 12);
    const originDocY = Math.max(0, Math.floor(popDocY - STRIP_BUFFER_Y));
    const stripW = Math.ceil(estRect.width + (PAD_CSS + 12) * 2);
    const stripH = Math.ceil(estRect.height + STRIP_BUFFER_Y * 2);
    void rasterizeHtmlStrip(originDocX, originDocY, stripW, stripH, scene).then((htmlImg) => {
      if (gen !== this.stripGen) return;
      this.stripBusy = false;
      const texW = Math.max(4, Math.round(stripW * dpr));
      const texH = Math.max(4, Math.round(stripH * dpr));
      if (this.snapCanvas.width !== texW || this.snapCanvas.height !== texH) {
        this.snapCanvas.width = texW;
        this.snapCanvas.height = texH;
      }
      this.snapCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
      paintStaticBackgroundsInDoc(this.snapCtx, host, originDocX, originDocY, stripW, stripH, scene, true, true, onImageReady);
      if (htmlImg) this.snapCtx.drawImage(htmlImg, originDocX, 0, stripW, stripH, 0, 0, stripW, stripH);
      this.uploadSnapCanvas();
      this.strip = { originDocX, originDocY, stripW, stripH, texW, texH, dpr, htmlReady: true };
    });
  }

  drawPopoverWithHtmlStrip(
    host: HTMLElement,
    mode: GlassMode,
    scene: BackdropSceneCache,
    subHosts: HTMLElement[],
    liveMeadowSource: HTMLCanvasElement | null,
    onStripReady: () => void,
    onImageReady: () => void,
  ): boolean {
    const rect = host.getBoundingClientRect();
    if (rect.width < 6 || rect.height < 6) return false;
    const style = getComputedStyle(host);
    if (style.display === "none" || style.visibility === "hidden") return false;

    const popDocX = rect.left + window.scrollX;
    const popDocY = rect.top + window.scrollY;
    const s = this.strip;
    const insideStrip =
      s !== null &&
      popDocX - PAD_CSS >= s.originDocX &&
      popDocX + rect.width + PAD_CSS <= s.originDocX + s.stripW &&
      popDocY - PAD_CSS >= s.originDocY &&
      popDocY + rect.height + PAD_CSS <= s.originDocY + s.stripH;

    const nearEdge =
      s === null ||
      popDocY - s.originDocY < STRIP_MARGIN_Y ||
      s.originDocY + s.stripH - (popDocY + rect.height) < STRIP_MARGIN_Y;

    if (!insideStrip) {
      const dpr = Math.min(window.devicePixelRatio || 1, 1.5);
      const originDocX = Math.floor(popDocX - PAD_CSS - 12);
      const originDocY = Math.max(0, Math.floor(popDocY - STRIP_BUFFER_Y));
      const stripW = Math.ceil(rect.width + (PAD_CSS + 12) * 2);
      const stripH = Math.ceil(rect.height + STRIP_BUFFER_Y * 2);
      const texW = Math.max(4, Math.round(stripW * dpr));
      const texH = Math.max(4, Math.round(stripH * dpr));
      if (this.snapCanvas.width !== texW || this.snapCanvas.height !== texH) {
        this.snapCanvas.width = texW;
        this.snapCanvas.height = texH;
      }
      this.snapCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
      paintStaticBackgroundsInDoc(this.snapCtx, host, originDocX, originDocY, stripW, stripH, scene, true, true, onImageReady);
      this.uploadSnapCanvas();
      this.strip = { originDocX, originDocY, stripW, stripH, texW, texH, dpr, htmlReady: false };
    }

    if ((nearEdge || !this.strip!.htmlReady) && !this.stripBusy) {
      this.stripBusy = true;
      const gen = ++this.stripGen;
      const dpr = Math.min(window.devicePixelRatio || 1, 1.5);
      const originDocX = Math.floor(popDocX - PAD_CSS - 12);
      const originDocY = Math.max(0, Math.floor(popDocY - STRIP_BUFFER_Y));
      const stripW = Math.ceil(rect.width + (PAD_CSS + 12) * 2);
      const stripH = Math.ceil(rect.height + STRIP_BUFFER_Y * 2);
      void rasterizeHtmlStrip(originDocX, originDocY, stripW, stripH, scene).then((htmlImg) => {
        if (gen !== this.stripGen) return;
        this.stripBusy = false;
        const texW = Math.max(4, Math.round(stripW * dpr));
        const texH = Math.max(4, Math.round(stripH * dpr));
        if (this.snapCanvas.width !== texW || this.snapCanvas.height !== texH) {
          this.snapCanvas.width = texW;
          this.snapCanvas.height = texH;
        }
        this.snapCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
        paintStaticBackgroundsInDoc(this.snapCtx, host, originDocX, originDocY, stripW, stripH, scene, true, true, onImageReady);
        if (htmlImg) this.snapCtx.drawImage(htmlImg, originDocX, 0, stripW, stripH, 0, 0, stripW, stripH);
        this.uploadSnapCanvas();
        this.strip = { originDocX, originDocY, stripW, stripH, texW, texH, dpr, htmlReady: true };
        onStripReady();
      });
    }

    const active = this.strip!;
    const uOrigin = (popDocX - active.originDocX) / active.stripW;
    const vOrigin = (active.originDocY + active.stripH - (popDocY + rect.height)) / active.stripH;

    let meadowMode = 0;
    let meadowRect: [number, number, number, number] = [0, 0, 1, 1];
    if (this.hasMeadowTex && scene.meadowCanvas) {
      const mr = scene.meadowCanvas.getBoundingClientRect();
      if (mr.width > 0 && mr.height > 0 && mr.bottom > rect.top - PAD_CSS && mr.top < rect.bottom + PAD_CSS) {
        const mDocX = mr.left + window.scrollX;
        const mDocY = mr.top + window.scrollY;
        meadowMode = 1;
        meadowRect = [
          (mDocX - active.originDocX) / active.stripW,
          (active.originDocY + active.stripH - (mDocY + mr.height)) / active.stripH,
          mr.width / active.stripW,
          mr.height / active.stripH,
        ];
      }
    }

    if (meadowMode === 1 && liveMeadowSource && scene.meadowCanvas) {
      const mr = scene.meadowCanvas.getBoundingClientRect();
      if (mr.width > 0 && mr.height > 0) {
        const sx = ((rect.left - mr.left) / mr.width) * liveMeadowSource.width;
        const sy = ((rect.top - mr.top) / mr.height) * liveMeadowSource.height;
        const sw = (rect.width / mr.width) * liveMeadowSource.width;
        const sh = (rect.height / mr.height) * liveMeadowSource.height;
        this.updateToneFromSource(host, liveMeadowSource, liveMeadowSource.width, liveMeadowSource.height, sx, sy, sw, sh);
      }
    } else if (meadowMode === 0) {
      this.updateToneFromSource(
        host,
        this.snapCanvas,
        this.snapCanvas.width,
        this.snapCanvas.height,
        (popDocX - active.originDocX) * active.dpr,
        (popDocY - active.originDocY) * active.dpr,
        rect.width * active.dpr,
        rect.height * active.dpr,
      );
    }

    return this.renderQuad(
      rect,
      style,
      mode,
      active.dpr,
      uOrigin,
      vOrigin,
      1.0 / active.texW,
      1.0 / active.texH,
      meadowMode,
      meadowRect,
      true,
      1.09,
      subHosts,
    );
  }

  drawFromMeadowDirect(
    host: HTMLElement,
    mode: GlassMode,
    meadowEl: HTMLCanvasElement,
    outCanvas: HTMLCanvasElement,
  ): boolean {
    if (!this.hasMeadowTex) return false;
    const rect = host.getBoundingClientRect();
    if (rect.width < 6 || rect.height < 6) return false;
    const style = getComputedStyle(host);
    if (style.display === "none" || style.visibility === "hidden") return false;
    const mr = meadowEl.getBoundingClientRect();
    if (mr.width < 2 || mr.height < 2) return false;

    const dpr = Math.min(window.devicePixelRatio || 1, 1.5);
    const uOrigin = (rect.left - mr.left) / mr.width;
    const vOrigin = (mr.bottom - rect.bottom) / mr.height;

    return this.renderQuad(
      rect,
      style,
      mode,
      dpr,
      uOrigin,
      vOrigin,
      1.0 / (mr.width * dpr),
      1.0 / (mr.height * dpr),
      2,
      [0, 0, 1, 1],
      false,
      PRESETS[mode].zoom,
      undefined,
      outCanvas,
    );
  }

  drawSingle(
    host: HTMLElement,
    mode: GlassMode,
    scene: BackdropSceneCache,
    outCanvas: HTMLCanvasElement,
    includeAllSections: boolean,
    onImageReady: () => void,
  ): boolean {
    const rect = host.getBoundingClientRect();
    if (rect.width < 6 || rect.height < 6) return false;
    const style = getComputedStyle(host);
    if (style.display === "none" || style.visibility === "hidden") return false;

    const rawDpr = Math.min(window.devicePixelRatio || 1, 1.5);
    const maxScale = Math.min(rawDpr, MAX_DIM / Math.max(rect.width + PAD_CSS * 2, rect.height + PAD_CSS * 2));
    const dpr = Math.max(1, maxScale);
    const texCssW = rect.width + PAD_CSS * 2;
    const texCssH = rect.height + PAD_CSS * 2;
    const texW = Math.max(4, Math.round(texCssW * dpr));
    const texH = Math.max(4, Math.round(texCssH * dpr));
    const padPx = Math.round(PAD_CSS * dpr);
    const originDocX = rect.left + window.scrollX - PAD_CSS;
    const originDocY = rect.top + window.scrollY - PAD_CSS;

    if (this.snapCanvas.width !== texW || this.snapCanvas.height !== texH) {
      this.snapCanvas.width = texW;
      this.snapCanvas.height = texH;
    }
    this.snapCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
    paintStaticBackgroundsInDoc(this.snapCtx, host, originDocX, originDocY, texCssW, texCssH, scene, includeAllSections, false, onImageReady);
    if (includeAllSections && scene.meadowCanvas && scene.meadowCanvas.width > 0 && scene.meadowCanvas.height > 0) {
      const mr = scene.meadowCanvas.getBoundingClientRect();
      const mDocX = mr.left + window.scrollX;
      const mDocY = mr.top + window.scrollY;
      if (mr.width > 0 && mr.height > 0 && mDocX + mr.width > originDocX && mDocX < originDocX + texCssW && mDocY + mr.height > originDocY && mDocY < originDocY + texCssH) {
        if (mode === "popover") {
          this.snapCtx.fillStyle = "#192440";
          this.snapCtx.fillRect(mDocX - originDocX, mDocY - originDocY, mr.width, mr.height);
        }
        try {
          this.snapCtx.drawImage(scene.meadowCanvas, mDocX - originDocX, mDocY - originDocY, mr.width, mr.height);
        } catch {}
      }
    }
    this.uploadSnapCanvas();
    return this.renderQuad(
      rect,
      style,
      mode,
      dpr,
      padPx / texW,
      padPx / texH,
      1.0 / texW,
      1.0 / texH,
      0,
      [0, 0, 1, 1],
      false,
      PRESETS[mode].zoom,
      undefined,
      outCanvas,
    );
  }
}

interface GlassEntry {
  host: HTMLElement;
  canvas: HTMLCanvasElement;
  mode: GlassMode;
  media: MediaQueryList | null;
  directPipeline: QuartzGlPipeline | null;
  subHosts: HTMLElement[];
  isPopoverRoot: boolean;
  isInfoCard: boolean;
  inMeadow: boolean;
  visible: boolean;
  dirty: boolean;
}

export function initLiquidGlass() {
  const hosts = [...document.querySelectorAll<HTMLElement>("[data-liquid-glass]")];
  if (!hosts.length) return;

  let sharedPipeline: QuartzGlPipeline;
  try {
    sharedPipeline = new QuartzGlPipeline(document.createElement("canvas"));
  } catch {
    return;
  }

  const { isPopoverOpen, inOpenPopover } = popoverChecks(document.documentElement);
  let scene = buildSceneCache();
  const entries: GlassEntry[] = [];
  const meadowHost = scene.meadowHost;
  let rafId = 0;
  let scrollListening = false;
  let lastToneCheckAt = 0;
  let lastMeadowCaptureAt = 0;
  let scrollingUntil = 0;
  let scrollResumeTimer = 0;

  const schedule = () => {
    if (rafId) return;
    rafId = requestAnimationFrame(flush);
  };

  const onGlobalScroll = () => {
    scrollingUntil = performance.now() + 180;
    clearTimeout(scrollResumeTimer);
    scrollResumeTimer = window.setTimeout(() => {
      scrollResumeTimer = 0;
      if (entries.some((e) => e.dirty && (e.visible || e.isInfoCard || (e.isPopoverRoot && isPopoverOpen(e.host))))) {
        schedule();
      }
    }, 200);
  };
  window.addEventListener("scroll", onGlobalScroll, { passive: true });

  const markAllDirty = () => {
    bgStyleCache = new WeakMap();
    for (const entry of entries) {
      entry.directPipeline?.invalidateStrip();
      entry.dirty = true;
    }
    schedule();
  };

  const renderPopoverEntry = (entry: GlassEntry, liveMeadowSource: HTMLCanvasElement | null) => {
    if (!isPopoverOpen(entry.host)) return;
    entry.dirty = false;
    const ok = (entry.directPipeline ?? sharedPipeline).drawPopoverWithHtmlStrip(
      entry.host,
      entry.mode,
      scene,
      entry.subHosts,
      liveMeadowSource,
      () => {
        entry.dirty = true;
        schedule();
      },
      markAllDirty,
    );
    if (ok) entry.host.setAttribute("data-lg-ready", "");
  };

  const flush = () => {
    rafId = 0;
    const now = performance.now();
    const scrolling = now < scrollingUntil;
    const deadline = now + 4.5;
    let drawnStatic = 0;
    let morePending = false;
    for (const entry of entries) {
      if (entry.media && !entry.media.matches) {
        if (entry.host.hasAttribute("data-lg-ready")) {
          entry.host.removeAttribute("data-lg-ready");
          if (!entry.directPipeline) entry.canvas.getContext("2d")?.clearRect(0, 0, entry.canvas.width, entry.canvas.height);
        }
        entry.dirty = false;
        continue;
      }
      if (!entry.dirty) continue;
      if (entry.isPopoverRoot) {
        renderPopoverEntry(entry, null);
        continue;
      }
      if (entry.inMeadow) {
        entry.dirty = false;
        continue;
      }
      if (!entry.visible && !entry.isInfoCard) continue;
      if (scrolling && !entry.isInfoCard) continue;
      if (!entry.isInfoCard && (drawnStatic >= 2 || (drawnStatic > 0 && performance.now() >= deadline))) {
        morePending = true;
        continue;
      }
      entry.dirty = false;
      const popRoot = entry.isInfoCard ? entry.host.closest<HTMLElement>("[popover][data-liquid-glass]") : null;
      const isLightPop = Boolean(popRoot && popRoot.dataset.lgTone === "light");
      const effectiveMode: GlassMode = isLightPop ? "popover-light" : entry.mode;
      const ok = sharedPipeline.drawSingle(entry.host, effectiveMode, scene, entry.canvas, entry.isInfoCard, markAllDirty);
      if (ok) {
        if (entry.isInfoCard) entry.host.dataset.lgTone = isLightPop ? "light" : "dark";
        entry.host.setAttribute("data-lg-ready", "");
      }
      if (!entry.isInfoCard) drawnStatic++;
    }
    if (morePending) schedule();
  };

  const io = new IntersectionObserver(
    (items) => {
      let wake = false;
      for (const item of items) {
        const entry = entries.find((e) => e.host === item.target);
        if (!entry) continue;
        entry.visible = item.isIntersecting;
        if (entry.visible && !entry.host.hasAttribute("data-lg-ready") && !entry.inMeadow) {
          entry.dirty = true;
          wake = true;
        }
      }
      if (wake) schedule();
    },
    { rootMargin: "200px 0px" },
  );

  const ro = new ResizeObserver((items) => {
    let wake = false;
    for (const item of items) {
      const entry = entries.find((e) => e.host === item.target);
      if (entry && !entry.inMeadow && (entry.visible || (entry.isPopoverRoot && isPopoverOpen(entry.host)))) {
        entry.dirty = true;
        wake = true;
      }
    }
    if (wake) schedule();
  });

  const popoverSubMap = new Map<HTMLElement, HTMLElement[]>();
  for (const host of hosts) {
    if (host.hasAttribute("popover") || host.classList.contains("info-card")) continue;
    const popRoot = host.closest<HTMLElement>("[popover][data-liquid-glass]");
    if (!popRoot) continue;
    let list = popoverSubMap.get(popRoot);
    if (!list) {
      list = [];
      popoverSubMap.set(popRoot, list);
    }
    list.push(host);
  }

  for (const host of hosts) {
    const isPopoverRoot = host.hasAttribute("popover");
    const isInfoCard = host.classList.contains("info-card");
    if (!isPopoverRoot && !isInfoCard && host.closest("[popover][data-liquid-glass]")) continue;

    const raw = host.dataset.liquidGlass;
    const mode: GlassMode =
      raw === "light" ||
      raw === "dropdown" ||
      raw === "popover" ||
      raw === "popover-light" ||
      raw === "btn-primary" ||
      raw === "btn-secondary"
        ? raw
        : "dark";
    const mediaQuery = host.dataset.liquidGlassMedia;
    const media = mediaQuery ? matchMedia(mediaQuery) : null;
    const canvas = document.createElement("canvas");
    canvas.className = "lg-canvas";
    canvas.setAttribute("aria-hidden", "true");
    host.prepend(canvas);

    let directPipeline: QuartzGlPipeline | null = null;
    if (isPopoverRoot) {
      host.setAttribute("data-lg-managed", "");
      try {
        directPipeline = new QuartzGlPipeline(canvas, true);
      } catch {
        directPipeline = null;
      }
    }

    const entry: GlassEntry = {
      host,
      canvas,
      mode,
      media,
      directPipeline,
      subHosts: isPopoverRoot ? (popoverSubMap.get(host) ?? []) : [],
      isPopoverRoot,
      isInfoCard,
      inMeadow: !!(meadowHost && meadowHost.contains(host)),
      visible: false,
      dirty: !isPopoverRoot,
    };
    if (media) {
      media.addEventListener("change", () => {
        entry.dirty = true;
        schedule();
      });
    }
    entries.push(entry);
    if (!isPopoverRoot) io.observe(host);
    ro.observe(host);
  }

  const onPopoverScroll = () => {
    let anyOpen = false;
    for (const entry of entries) {
      if (entry.isPopoverRoot && isPopoverOpen(entry.host)) {
        entry.dirty = true;
        anyOpen = true;
      } else if (entry.isInfoCard && inOpenPopover(entry.host)) {
        entry.dirty = true;
      }
    }
    if (anyOpen) schedule();
  };

  const syncScrollListener = () => {
    const hasOpen = entries.some((e) => e.isPopoverRoot && isPopoverOpen(e.host));
    if (hasOpen && !scrollListening) {
      window.addEventListener("scroll", onPopoverScroll, { passive: true });
      scrollListening = true;
    } else if (!hasOpen && scrollListening) {
      window.removeEventListener("scroll", onPopoverScroll);
      scrollListening = false;
    }
  };

  const heroEntries = entries.filter((e) => e.inMeadow);
  const popoverEntries = entries.filter((e) => e.isPopoverRoot);

  if (meadowHost) {
    (window as unknown as { __lgMeadowCapture?: (c: HTMLCanvasElement) => void }).__lgMeadowCapture = (source) => {
      const now = performance.now();
      const scrolling = now < scrollingUntil;
      const allReady = heroEntries.every((e) => !e.visible || (e.media && !e.media.matches) || e.host.hasAttribute("data-lg-ready"));
      if (scrolling && allReady) return;
      if (allReady && now - lastMeadowCaptureAt < 66) return;
      lastMeadowCaptureAt = now;

      const shouldSampleTone = !scrolling && now - lastToneCheckAt >= 400;
      if (shouldSampleTone) lastToneCheckAt = now;

      let uploadedShared = false;
      for (const entry of heroEntries) {
        if (entry.media && !entry.media.matches) {
          if (entry.host.hasAttribute("data-lg-ready")) {
            entry.host.removeAttribute("data-lg-ready");
            entry.canvas.getContext("2d")?.clearRect(0, 0, entry.canvas.width, entry.canvas.height);
          }
          continue;
        }
        if (!entry.visible) continue;
        if (!uploadedShared) {
          sharedPipeline.uploadMeadowDirect(source);
          uploadedShared = true;
        }
        const ok = sharedPipeline.drawFromMeadowDirect(entry.host, entry.mode, source, entry.canvas);
        if (ok) entry.host.setAttribute("data-lg-ready", "");
      }

      for (const entry of popoverEntries) {
        if (!entry.directPipeline) continue;
        const isOpen = isPopoverOpen(entry.host);
        const primed = entry.host.hasAttribute("data-lg-meadow-primed");
        if (!isOpen && primed) continue;
        const heroVisible = meadowHost.getBoundingClientRect().bottom > 0;
        if (!heroVisible) continue;
        if (isOpen) {
          entry.directPipeline.uploadMeadowDirect(source);
          renderPopoverEntry(entry, shouldSampleTone ? source : null);
        } else {
          entry.directPipeline.uploadMeadowDirect(source);
          entry.host.setAttribute("data-lg-meadow-primed", "");
        }
      }
    };
  }

  const prewarmDonatePopover = () => {
    for (const entry of popoverEntries) {
      if (!entry.directPipeline || isPopoverOpen(entry.host)) continue;
      const gutter = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--gutter")) || 32;
      const width = Math.min(440, window.innerWidth - 2 * gutter);
      const left = Math.max(gutter, window.innerWidth - gutter - width);
      entry.directPipeline.prewarmPopoverStrip(entry.host, { left, top: 68, width, height: 310 }, scene, markAllDirty);
    }
  };
  for (const trigger of document.querySelectorAll<HTMLElement>("[popovertarget]")) {
    trigger.addEventListener("pointerenter", prewarmDonatePopover, { passive: true });
    trigger.addEventListener("focus", prewarmDonatePopover, { passive: true });
  }

  const demoControls = document.querySelector<HTMLElement>("[data-demo-controls]");
  if (demoControls) {
    const demoObserver = new MutationObserver(() => {
      for (const entry of entries) {
        if (demoControls.contains(entry.host)) {
          entry.visible = true;
          entry.dirty = true;
        }
      }
      schedule();
    });
    demoObserver.observe(demoControls, { attributes: true, attributeFilter: ["hidden"] });
  }

  let resizeTimer = 0;
  window.addEventListener(
    "resize",
    () => {
      clearTimeout(resizeTimer);
      resizeTimer = window.setTimeout(() => {
        bgStyleCache = new WeakMap();
        scene = buildSceneCache();
        for (const entry of entries) {
          entry.directPipeline?.invalidateStrip();
          if (entry.visible || (entry.isPopoverRoot && isPopoverOpen(entry.host))) entry.dirty = true;
        }
        schedule();
      }, 90);
    },
    { passive: true },
  );

  document.addEventListener(
    "beforetoggle",
    (e) => {
      const target = e.target as Element | null;
      const ev = e as ToggleEvent;
      if (!target || ev.newState !== "open") return;
      queueMicrotask(() => {
        syncScrollListener();
        for (const entry of popoverEntries) {
          if (entry.host === target) renderPopoverEntry(entry, null);
        }
      });
    },
    true,
  );

  document.addEventListener(
    "toggle",
    (e) => {
      const target = e.target as Element | null;
      if (!target) return;
      syncScrollListener();
      if (isPopoverOpen(target)) {
        for (const entry of popoverEntries) {
          if (entry.host === target) renderPopoverEntry(entry, null);
        }
      }
    },
    true,
  );

  const wakeInfoCard = (e: Event) => {
    const info = (e.target as Element | null)?.closest?.("[data-donate-info]");
    if (!info) return;
    for (const entry of entries) {
      if (info.contains(entry.host) && entry.isInfoCard) entry.dirty = true;
    }
    schedule();
  };
  document.addEventListener("pointerenter", wakeInfoCard, true);
  document.addEventListener("focusin", wakeInfoCard, true);
  document.addEventListener("click", wakeInfoCard, true);

  const infoObserver = new MutationObserver((records) => {
    let wake = false;
    for (const record of records) {
      const target = record.target as Element;
      for (const entry of entries) {
        if (target.contains(entry.host) && entry.isInfoCard) {
          entry.dirty = true;
          wake = true;
        }
      }
    }
    if (wake) schedule();
  });
  for (const wrap of document.querySelectorAll("[data-donate-info]")) {
    infoObserver.observe(wrap, { attributes: true, attributeFilter: ["data-open"] });
  }

  const toneObserver = new MutationObserver((records) => {
    let wake = false;
    for (const record of records) {
      const target = record.target as Element;
      for (const entry of entries) {
        if (entry.isInfoCard && target.contains(entry.host)) {
          entry.dirty = true;
          wake = true;
        }
      }
    }
    if (wake) schedule();
  });
  for (const pop of popoverEntries) {
    toneObserver.observe(pop.host, { attributes: true, attributeFilter: ["data-lg-tone"] });
  }

  const floorObserver = new MutationObserver(() => {
    for (const entry of entries) {
      if (entry.isPopoverRoot && isPopoverOpen(entry.host)) {
        renderPopoverEntry(entry, null);
      } else if (entry.host.closest(".donate")) {
        entry.visible = true;
        entry.dirty = true;
      }
    }
    schedule();
  });
  floorObserver.observe(document.documentElement, { attributes: true, attributeFilter: ["data-donate-floor"] });

  document.addEventListener(
    "change",
    (e) => {
      const donate = (e.target as Element | null)?.closest?.(".donate");
      if (!donate) return;
      for (const entry of entries) {
        if (entry.isPopoverRoot && entry.host.contains(donate)) {
          renderPopoverEntry(entry, null);
        } else if (donate.contains(entry.host)) {
          entry.visible = true;
          entry.dirty = true;
        }
      }
      schedule();
    },
    true,
  );

  if (document.fonts?.ready) {
    void document.fonts.ready.then(markAllDirty);
  }
  schedule();
}

initLiquidGlass();
