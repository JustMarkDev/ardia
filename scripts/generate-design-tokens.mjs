import { existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

export const root = fileURLToPath(new URL("../", import.meta.url));
export const source = "spec/design-tokens/tokens.json";

const space = {
  none: "NONE", micro: "XXS", hairline: "XS", tight: "M", small: "L",
  page: "XL", medium: "XXL", large: "XXXL", section: "HUGE",
};
const colors = ["formAccent", "destructive"];
const modes = ["light", "dark"];
const keys = Object.keys(space);
const kebab = name => name.replace(/[A-Z]/g, c => "-" + c.toLowerCase());
const hex = value => value.replace("#", "0x");

function requireKeys(group, names, path) {
  if (!group || typeof group !== "object" || Array.isArray(group)
    || Object.keys(group).length !== names.length || !names.every(name => Object.hasOwn(group, name))) {
    throw new Error(`${path} must contain exactly ${names.join(", ")}`);
  }
}

function validate(tokens) {
  requireKeys(tokens, ["spacing", "colors"], source);
  requireKeys(tokens.spacing, keys, "spacing");
  requireKeys(tokens.colors, colors, "colors");
  let previous = -1;
  for (const name of keys) {
    const value = tokens.spacing[name];
    if (!Number.isInteger(value) || value > 1024 || value <= previous
      || (name === "none" && value !== 0) || (name === "micro" && value <= 1)) {
      throw new Error(`Invalid spacing.${name} in the increasing integer scale`);
    }
    previous = value;
  }
  const { hairline, tight, small } = tokens.spacing;
  if (!(hairline < 6 && 6 < tight && tight < 10 && 10 < small)) {
    throw new Error("Invalid spacing around desktop steps S and ML");
  }
  for (const name of colors) {
    const pair = tokens.colors[name];
    requireKeys(pair, modes, `colors.${name}`);
    for (const mode of modes) {
      if (typeof pair[mode] !== "string" || !/^#[0-9A-F]{6}$/.test(pair[mode])) {
        throw new Error(`Invalid colors.${name}.${mode}, expected #RRGGBB`);
      }
    }
  }
}

export function render(tokens) {
  validate(tokens);
  const { spacing, colors: palette } = tokens;
  const lines = (names, format) => names.map(format).join("\n");
  const rust = `use crate::color::RgbaColor;

pub mod space {
${lines(keys, n => `    pub const ${space[n]}: f32 = ${spacing[n]}.0;`)}
}

${lines(colors, n => lines(modes, m => `pub const ${kebab(n).replaceAll("-", "_").toUpperCase()}_${m.toUpperCase()}: RgbaColor = RgbaColor::hex(${hex(palette[n][m])});`))}
`;
  const swift = `import CoreGraphics

nonisolated public enum Spacing {
${lines(keys, n => `  public static let ${n}: CGFloat = ${spacing[n]}`)}
  public static let scale: [CGFloat] = [none, 1, ${keys.slice(1).join(", ")}]
}

nonisolated enum SharedColors {
${lines(colors, n => `  static let ${n} = SchemeColor(light: RGBA(hex: ${hex(palette[n].light)}), dark: RGBA(hex: ${hex(palette[n].dark)}))`)}
}
`;
  const kotlin = `package com.ardia.design

import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

object Spacing {
${lines(keys, n => `    val ${n} = ${spacing[n]}.dp`)}
    val scale: List<Dp> = listOf(${keys.join(", ")})
}

internal object SharedColors {
${lines(colors, n => `    val ${n} = adaptive(ardiaColor(${hex(palette[n].light)}), ardiaColor(${hex(palette[n].dark)}))`)}
}
`;
  const css = `:root {
${lines(keys, n => `  --ardia-space-${n}: ${spacing[n]}px;`)}
${lines(colors, n => lines(modes, m => `  --ardia-${kebab(n)}-${m}: ${palette[n][m]};`))}
}
`;
  return {
    "crates/ardia-theme/src/tokens/shared.rs": rust,
    "apps/iphone/ArdiaUI/Sources/ArdiaDesign/Tokens/Spacing.swift": swift,
    "apps/android/design/src/main/java/com/ardia/design/SharedTokens.kt": kotlin,
    "apps/site/src/styles/design-tokens.css": css,
  };
}

export function outputs(directory = root) {
  return render(JSON.parse(readFileSync(join(directory, source), "utf8")));
}

export function staleOutputs(directory = root) {
  return Object.entries(outputs(directory)).filter(([path, expected]) => {
    const file = join(directory, path);
    return !existsSync(file) || readFileSync(file, "utf8") !== expected;
  });
}

export function generate(directory = root) {
  for (const [path, text] of staleOutputs(directory)) {
    const file = join(directory, path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, text);
  }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) generate();
