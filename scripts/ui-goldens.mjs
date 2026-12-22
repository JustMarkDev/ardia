#!/usr/bin/env node
// Compare Ardia's rendered views with their reference images, or accept a change to them.
//
//   scripts/ui-goldens.mjs check  [--only <text>] [--out <dir>]
//   scripts/ui-goldens.mjs update [--only <text>] [--out <dir>]
//   scripts/ui-goldens.mjs accept <dir>     take the after images of a CI run's ui-goldens-<os> artifact, and delete
//                                           the references its obsolete.txt names
//
// Draws sidebar, toolbar, command bar, New Tab and Settings offscreen through crates/ardia-ui/tests/shots/golden.rs and
// compares them with crates/ardia-ui/tests/shots/goldens/<os>. Each changed image gets a before, an after and a diff
// PNG in the output folder (default target/ui-goldens) and a row in its index.html. References are per OS because text
// and blending differ between Metal and Vulkan; use accept for an OS you can't run.
import { copyFileSync, constants, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const REPO = fileURLToPath(new URL("../", import.meta.url));
const REFERENCES = "crates/ardia-ui/tests/shots/goldens";
const OPERATING_SYSTEMS = ["linux", "macos", "windows"];

const OBSOLETE = "obsolete.txt";
const IMAGE_NAME = /^[a-z0-9]+(?:-[a-z0-9.]+)*$/;

function plainFolder(root, path) {
  let folder = root;
  for (const part of path.split("/")) {
    folder = join(folder, part);
    if (!lstatSync(folder, { throwIfNoEntry: false })) mkdirSync(folder);
    if (!lstatSync(folder).isDirectory()) throw new Error(`${folder} isn't a plain folder, so nothing is written through it`);
  }
  return folder;
}

const escape = (text) => text.replace(/[&<>"]/g, (char) => `&#${char.charCodeAt(0)};`);

export function changedImages(dir) {
  const files = existsSync(dir) ? readdirSync(dir) : [];
  return files
    .filter((file) => file.endsWith(".after.png"))
    .map((file) => file.slice(0, -".after.png".length))
    .sort()
    .map((name) => ({ name, isNew: !files.includes(`${name}.before.png`), hasDiff: files.includes(`${name}.diff.png`) }));
}

export function reviewPage(images) {
  const cell = (label, file) => `<figure><figcaption>${label}</figcaption><img src="${escape(file)}" alt=""></figure>`;
  const rows = images.map(({ name, isNew, hasDiff }) =>
    `<section><h2>${escape(name)}${isNew ? " (new)" : ""}</h2><div>${[
      isNew ? "" : cell("Before", `${name}.before.png`),
      cell("After", `${name}.after.png`),
      hasDiff ? cell("Changed pixels", `${name}.diff.png`) : "",
    ].join("")}</div></section>`);
  return `<!doctype html><meta charset="utf-8"><title>UI reference images</title>
<style>body{font:14px system-ui;margin:24px;background:#8a8f98}h1,h2{font-size:15px}section{margin:0 0 32px}
div{display:flex;gap:16px;overflow-x:auto}figure{margin:0}img{max-width:560px}</style>
<h1>${images.length} changed</h1>${rows.join("\n")}\n`;
}

function regularFile(dir, file) {
  const path = join(dir, file);
  if (!lstatSync(path).isFile()) throw new Error(`${file} isn't a regular file`);
  return path;
}

export function obsoleteNames(dir) {
  if (!lstatSync(join(dir, OBSOLETE), { throwIfNoEntry: false })) return [];
  return readFileSync(regularFile(dir, OBSOLETE), "utf8").split("\n").filter(Boolean);
}

export function acceptFrom(dir, root = REPO) {
  const os = OPERATING_SYSTEMS.find((name) => basename(resolve(dir)) === `ui-goldens-${name}`);
  if (!os) throw new Error(`name the folder ui-goldens-<${OPERATING_SYSTEMS.join("|")}>, as CI names the artifact, so its images go to the right OS`);
  const images = changedImages(dir).map(({ name }) => name);
  const obsolete = obsoleteNames(dir);
  if (!images.length && !obsolete.length) throw new Error(`${dir} holds no after images and names no obsolete ones`);
  for (const name of [...images, ...obsolete]) {
    if (!IMAGE_NAME.test(name)) throw new Error(`${JSON.stringify(name)} isn't a reference image name`);
  }
  const both = images.find((name) => obsolete.includes(name));
  if (both) throw new Error(`${both} is both a new image and an obsolete one`);
  for (const name of images) regularFile(dir, `${name}.after.png`);
  const target = plainFolder(root, `${REFERENCES}/${os}`);
  for (const name of images) {
    const reference = join(target, `${name}.png`);
    rmSync(reference, { force: true });
    copyFileSync(join(dir, `${name}.after.png`), reference, constants.COPYFILE_EXCL);
  }
  const removed = obsolete.filter((name) => lstatSync(join(target, `${name}.png`), { throwIfNoEntry: false }));
  for (const name of removed) rmSync(join(target, `${name}.png`));
  const paths = (names) => names.map((name) => `${REFERENCES}/${os}/${name}.png`);
  return { accepted: paths(images), removed: paths(removed) };
}

function option(args, name) {
  const at = args.indexOf(name);
  return at < 0 ? undefined : args[at + 1];
}

function draw(mode, args) {
  const out = resolve(option(args, "--out") ?? join(REPO, "target/ui-goldens"));
  for (const { name } of changedImages(out)) {
    for (const kind of ["before", "after", "diff"]) rmSync(join(out, `${name}.${kind}.png`), { force: true });
  }
  rmSync(join(out, OBSOLETE), { force: true });
  const command = ["test", "-p", "ardia-ui", "--test", "shots"];
  if (process.platform === "darwin" && spawnSync("xcrun", ["--find", "metal"], { stdio: "ignore" }).status !== 0) {
    command.push("--features", "gpui_platform/runtime_shaders");
  }
  const run = spawnSync("cargo", command, {
    cwd: REPO,
    stdio: "inherit",
    env: { ...process.env, ARDIA_GOLDENS: mode, ARDIA_GOLDENS_OUT: out, ARDIA_GOLDENS_ONLY: option(args, "--only") ?? "" },
  });
  if (run.error) throw run.error;
  const images = changedImages(out);
  if (images.length) {
    writeFileSync(join(out, "index.html"), reviewPage(images));
    console.log(`${images.length} changed. Review ${join(out, "index.html")}`);
  }
  return run.status ?? 1;
}

export function main([mode, ...args]) {
  if (mode === "check" || mode === "update") return draw(mode, args);
  if (mode === "accept" && args[0]) {
    const { accepted, removed } = acceptFrom(args[0]);
    for (const file of accepted) console.log(`accepted ${file}`);
    for (const file of removed) console.log(`removed ${file}`);
    return 0;
  }
  const help = readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1);
  console.log(help.slice(0, help.findIndex((line) => !line.startsWith("//"))).map((line) => line.replace(/^\/\/ ?/, "")).join("\n"));
  return mode === "--help" || mode === "-h" ? 0 : 2;
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (error) {
    console.error(`ui-goldens: ${error.message}`);
    process.exitCode = 1;
  }
}
