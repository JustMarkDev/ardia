import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";

const INSTALL = readFileSync(new URL("./page_translator.js", import.meta.url), "utf8");
const TOKEN = "t-1";
const REQUEST_MS = 20000;

function playwrightChromes() {
  const out = [];
  for (const cache of [join(homedir(), "Library/Caches/ms-playwright"), join(homedir(), ".cache/ms-playwright")]) {
    if (!existsSync(cache)) continue;
    for (const dir of readdirSync(cache).sort().reverse()) {
      out.push(join(cache, dir, "chrome-headless-shell-mac-arm64", "chrome-headless-shell"));
      out.push(join(cache, dir, "chrome-headless-shell-linux64", "chrome-headless-shell"));
      out.push(join(cache, dir, "chrome-mac", "Chromium.app", "Contents", "MacOS", "Chromium"));
      out.push(join(cache, dir, "chrome-linux", "chrome"));
    }
  }
  return out;
}

function findChrome() {
  return [
    process.env.ARDIA_TEST_CHROMIUM,
    "/usr/bin/google-chrome",
    "/usr/bin/google-chrome-stable",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    ...playwrightChromes(),
  ].find((path) => path && existsSync(path));
}

class Browser {
  static async launch(path) {
    const profile = mkdtempSync(join(tmpdir(), "ardia-translate-"));
    const child = spawn(path, ["--headless=new", "--no-sandbox", "--disable-gpu", "--no-first-run", "--no-default-browser-check", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
    const url = await new Promise((resolve, reject) => {
      let seen = "";
      const timer = setTimeout(() => reject(new Error(`Chrome didn't open DevTools:\n${seen}`)), 30000);
      child.stderr.on("data", (chunk) => {
        seen += chunk;
        const found = seen.match(/DevTools listening on (ws:\/\/\S+)/);
        if (found) {
          clearTimeout(timer);
          resolve(found[1]);
        }
      });
      child.on("exit", (code) => reject(new Error(`Chrome exited (${code}):\n${seen}`)));
    });
    const socket = new WebSocket(url);
    await new Promise((resolve, reject) => {
      socket.onopen = resolve;
      socket.onerror = reject;
    });
    return new Browser(child, socket, profile);
  }

  constructor(child, socket, profile) {
    this.child = child;
    this.socket = socket;
    this.profile = profile;
    this.seq = 0;
    this.waiting = new Map();
    this.gone = null;
    const fail = (why) => {
      this.gone ??= new Error(why);
      for (const waiter of this.waiting.values()) waiter.reject(this.gone);
      this.waiting.clear();
    };
    socket.onclose = () => fail("Chrome closed the DevTools connection");
    socket.onerror = () => fail("the DevTools connection failed");
    child.on("exit", (code) => fail(`Chrome exited (${code})`));
    socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      const waiter = this.waiting.get(message.id);
      if (!waiter) return;
      this.waiting.delete(message.id);
      if (message.error) waiter.reject(new Error(message.error.message));
      else waiter.resolve(message.result);
    };
  }

  send(method, params = {}, sessionId) {
    if (this.gone) return Promise.reject(this.gone);
    const id = ++this.seq;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.waiting.delete(id);
        reject(new Error(`${method} got no answer from Chrome in ${REQUEST_MS} ms`));
      }, REQUEST_MS);
      const settle = (done) => (value) => {
        clearTimeout(timer);
        done(value);
      };
      this.waiting.set(id, { resolve: settle(resolve), reject: settle(reject) });
      this.socket.send(JSON.stringify({ id, method, params, sessionId }));
    });
  }

  async page(html) {
    const { targetId } = await this.send("Target.createTarget", { url: "about:blank" });
    const { sessionId } = await this.send("Target.attachToTarget", { targetId, flatten: true });
    const page = new Page(this, sessionId);
    await this.send("Emulation.setDeviceMetricsOverride", { width: 1000, height: 700, deviceScaleFactor: 1, mobile: false }, sessionId);
    await page.eval(`document.open(); document.write(${JSON.stringify(html)}); document.close(); true`);
    await page.frames();
    return page;
  }

  close() {
    this.socket.close();
    this.child.kill("SIGKILL");
    rmSync(this.profile, { recursive: true, force: true });
  }
}

class Page {
  constructor(browser, sessionId) {
    this.browser = browser;
    this.sessionId = sessionId;
  }

  async eval(expression) {
    const answer = await this.browser.send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true }, this.sessionId);
    if (answer.exceptionDetails) throw new Error(answer.exceptionDetails.exception?.description ?? answer.exceptionDetails.text);
    return answer.result.value;
  }

  async call(op, ...args) {
    const text = await this.eval(`(() => {\n${INSTALL}\nreturn JSON.stringify(window[Symbol.for("ardia.translator")].${op}(...${JSON.stringify(args)}));\n})()`);
    return JSON.parse(text);
  }

  frames() {
    return this.eval("new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done(true))))");
  }

  async batch(max = 24, maxChars = 600, screen = false) {
    const batch = await this.call("next", TOKEN, max, maxChars, screen);
    const results = batch.passages.flatMap(([, pieces]) => pieces.map(([id, text]) => [id, `EN:${text}`]));
    await this.call("apply", TOKEN, results);
    return batch;
  }

  async drain(screen = false, maxChars = 600) {
    const passages = [];
    for (let round = 0; round < 500; round++) {
      const batch = await this.batch(24, maxChars, screen);
      passages.push(...batch.passages.map(([, pieces]) => pieces.map(([, text]) => text)));
      if (!batch.more) return passages;
    }
    throw new Error("the page never ran out of passages");
  }

  untranslated() {
    return this.eval(`(() => {
      const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
      const left = [];
      for (let n = w.nextNode(); n; n = w.nextNode()) if (/\\p{L}/u.test(n.nodeValue) && n.parentElement.getClientRects().length && !n.nodeValue.trim().startsWith("EN:")) left.push(n.nodeValue.trim());
      return left;
    })()`);
  }
}

const SECTIONS = 40;
const LONG_PAGE = `<!doctype html><html lang="es"><head><style>body{margin:0;font:16px/1.4 sans-serif}header{display:flex;gap:12px;height:40px}p{margin:0 0 320px}</style></head><body>
<div style="position:absolute;top:820px;left:600px">Justo debajo de la pantalla</div>
<header><a href="#">Inicio</a><a href="#">Guías</a></header>
<nav hidden><a href="#">Menú escondido</a></nav>
<main>${Array.from({ length: SECTIONS }, (_, i) => `<p id="p${i}">Párrafo número ${i} con <a href="#">un enlace</a> dentro.</p>`).join("")}
<div style="display:flex">Publicado por <a href="#">usuario</a> hace tres horas</div>
<div style="display:flex;gap:4px"><span>Escrito por</span> <a href="#">autora</a> <span>hace dos días</span></div>
<h2><span style="display:block">Datos para enriquecer</span> <span style="display:block">tu negocio</span></h2>
<p><span style="float:left">E</span>ra una vez un pueblo pequeño.</p>
<div id="clock" hidden>Faltan diez segundos</div></main></body></html>`;

const at = (passages, needle) => passages.findIndex((pieces) => pieces.join("").includes(needle));

let browser = null;
const chrome = findChrome();

before(async () => {
  if (!chrome) {
    assert.ok(!process.env.CI, "CI needs Chrome or Chromium for the page translation script tests (set ARDIA_TEST_CHROMIUM)");
    return;
  }
  browser = await Browser.launch(chrome);
});

after(() => browser?.close());

const pageTest = (name, body, html = LONG_PAGE) =>
  test(name, async () => {
    if (!browser) return console.log(`no Chrome or Chromium here, so "${name}" didn't run`);
    await body(await browser.page(html));
  });

pageTest("the first pass stops at the screen and the next pass takes the whole page", async (page) => {
  assert.equal(await page.call("start", TOKEN), true);
  const first = await page.batch(24, 60, true);
  assert.ok(first.more);
  const onScreen = [...first.passages.map(([, pieces]) => pieces.map(([, text]) => text)), ...(await page.drain(true))];
  assert.ok(at(onScreen, "número 0 ") >= 0);
  assert.equal(at(onScreen, "número 5 "), -1, "the first pass leaves what's off screen for the next one");
  assert.ok(at(onScreen, "Justo debajo") > at(onScreen, "número 1 "), "text just below the screen comes after everything on it");
  assert.ok((await page.untranslated()).some((text) => text.includes("número 39")));
  const rest = await page.call("next", TOKEN, 24, 60, false);
  assert.ok(rest.total >= SECTIONS + 4, "every block on the page is queued from the start");
  await page.call("apply", TOKEN, rest.passages.flatMap(([, pieces]) => pieces.map(([id, text]) => [id, `EN:${text}`])));
  await page.drain();
  assert.deepEqual(await page.untranslated(), []);
});

pageTest("what's on screen goes first and what's above it goes last, nearest first", async (page) => {
  await page.eval(`scrollTo(0, document.getElementById("p20").offsetTop); true`);
  await page.frames();
  await page.call("start", TOKEN);
  const passages = await page.drain();
  assert.ok(at(passages, "número 20 ") < at(passages, "número 25 "));
  assert.ok(at(passages, "número 39 ") < at(passages, "número 19 "));
  assert.ok(at(passages, "número 19 ") < at(passages, "número 0 "));
  assert.ok(at(passages, "número 0 ") < at(passages, "Inicio"));
  assert.equal(at(passages, "Menú escondido"), -1, "hidden text waits until it is shown");
  assert.deepEqual(await page.untranslated(), []);
  await page.eval(`scrollTo(0, 0); document.querySelector("nav").hidden = false; true`);
  await page.frames();
  assert.ok(at(await page.drain(), "Menú escondido") >= 0);
});

pageTest("blocks that scroll onto the screen go before what scrolled off it", async (page) => {
  await page.call("start", TOKEN);
  await page.batch(1);
  await page.eval(`scrollBy(0, 700); true`);
  await page.frames();
  const next = (await page.batch(3)).passages.map(([, pieces]) => pieces.map(([, text]) => text).join(""));
  assert.ok(next.length > 0);
  assert.ok(!next.some((text) => /número [01] /.test(text)), `what scrolled off waits for what scrolled on: ${JSON.stringify(next)}`);
  assert.ok(next.some((text) => /número 2 /.test(text)), `the paragraph that came from the margin is on screen now: ${JSON.stringify(next)}`);
});

pageTest("a block scrolled into view jumps ahead of the rest of the page", async (page) => {
  await page.call("start", TOKEN);
  await page.batch(2);
  await page.eval(`scrollTo(0, document.getElementById("p33").offsetTop); true`);
  await page.frames();
  const next = await page.batch(1);
  assert.match(next.passages[0][1].map(([, text]) => text).join(""), /número 33 /);
});

pageTest("inline links, flex rows, block spans and drop caps stay in their sentence", async (page) => {
  await page.call("start", TOKEN);
  const passages = await page.drain();
  assert.deepEqual(passages[at(passages, "Escrito por")], ["Escrito por", " autora", " hace dos días"]);
  assert.deepEqual(passages[at(passages, "tu negocio")], ["Datos para enriquecer", " tu negocio"]);
  assert.deepEqual(passages[at(passages, "Publicado por")], ["Publicado por ", "usuario", " hace tres horas"], "a link in a flex row stays in its sentence");
  assert.deepEqual(passages[at(passages, "pueblo pequeño")], ["E", "ra una vez un pueblo pequeño."], "a drop cap stays in its sentence");
  assert.deepEqual(passages[at(passages, "número 7 ")], ["Párrafo número 7 con ", "un enlace", " dentro."]);
  assert.equal(await page.eval(`document.getElementById("p7").innerHTML`), 'EN:Párrafo número 7 con <a href="#">EN:un enlace</a> EN: dentro.');
});

pageTest("show original puts every block back, and text added while translating is translated too", async (page) => {
  const original = await page.eval("document.body.innerHTML");
  await page.call("start", TOKEN);
  await page.batch();
  await page.eval(`document.querySelector("main").insertAdjacentHTML("afterbegin", "<p id='late'>Texto nuevo arriba.</p>"); true`);
  const passages = await page.drain();
  assert.ok(at(passages, "Texto nuevo arriba.") >= 0);
  assert.deepEqual(await page.untranslated(), []);
  await page.eval(`document.getElementById("late").remove(); true`);
  assert.equal(await page.call("revert"), true);
  assert.equal(await page.eval("document.body.innerHTML"), original);
  assert.equal((await page.call("next", TOKEN, 24, 600)).gone, true);
});

pageTest("a late show original for an earlier run leaves a newer run translated", async (page) => {
  const original = await page.eval("document.body.innerHTML");
  assert.equal(await page.call("start", "t-0"), true);
  assert.equal(await page.call("revert", ""), true);
  assert.equal(await page.call("start", TOKEN), true);
  await page.drain();
  assert.equal(await page.call("revert", "t-0"), false);
  assert.equal(await page.call("holds", TOKEN), true);
  assert.deepEqual(await page.untranslated(), []);
  assert.equal(await page.call("revert", TOKEN), true);
  assert.equal(await page.eval("document.body.innerHTML"), original);
});

pageTest("text that keeps changing off screen or hidden waits until it comes into view", async (page) => {
  await page.call("start", TOKEN);
  await page.drain();
  assert.deepEqual(await page.untranslated(), []);
  await page.eval(`document.getElementById("clock").textContent = "Faltan nueve segundos"; document.getElementById("p30").firstChild.nodeValue = "Párrafo cambiado treinta con "; true`);
  await page.frames();
  assert.deepEqual((await page.drain()).flat(), [], "a hidden countdown or a changed paragraph far below costs no model call");
  await page.eval(`scrollTo(0, document.getElementById("p30").offsetTop); document.getElementById("clock").hidden = false; true`);
  await page.frames();
  const shown = await page.drain();
  assert.ok(at(shown, "Párrafo cambiado treinta") >= 0);
  await page.eval(`scrollTo(0, document.body.scrollHeight); true`);
  await page.frames();
  assert.ok(at(await page.drain(), "Faltan nueve segundos") >= 0);
  assert.deepEqual(await page.untranslated(), []);
});

const LONG_PARAGRAPH = "Este párrafo tiene suficiente texto para contar en el presupuesto de la traducción de fondo. ";
const HUGE_PAGE = `<!doctype html><html lang="es"><body style="margin:0;font:16px/1.4 sans-serif">
${Array.from({ length: 2000 }, (_, i) => `<p id="h${i}">${i} ${LONG_PARAGRAPH}</p>`).join("")}
${Array.from({ length: 3000 }, (_, i) => `<div hidden>Bloque escondido ${i}</div>`).join("")}</body></html>`;

pageTest(
  "a huge page is translated in the background only up to its budget, and the rest waits for the reader",
  async (page) => {
    await page.call("start", TOKEN);
    await page.drain(true, 100000);
    const background = await page.drain(false, 100000);
    const chars = background.flat().join("").length;
    assert.ok(chars <= 150000, `the background pass stays within its character budget: ${chars}`);
    assert.ok(chars >= 100000, `the background pass still covers a long article and more: ${chars}`);
    assert.equal(at(background, "Bloque escondido"), -1, "hidden blocks are never translated in the background");
    assert.equal(at(background, "1999 "), -1, "text past the budget is left for the reader");
    await page.eval(`document.getElementById("h1999").scrollIntoView(); true`);
    await page.frames();
    assert.ok(at(await page.drain(false, 100000), "1999 ") >= 0, "text past the budget is translated once the reader gets there");
  },
  HUGE_PAGE,
);

const TINY_PAGE = `<!doctype html><html lang="es"><body style="margin:0;font:16px/1.4 sans-serif">
${Array.from({ length: 4000 }, (_, i) => `<p id="t${i}">Hola ${i}</p>`).join("")}</body></html>`;

pageTest(
  "a page of thousands of tiny blocks is translated in the background only up to its block budget",
  async (page) => {
    await page.call("start", TOKEN);
    const onScreen = await page.drain(true, 100000);
    const background = await page.drain(false, 100000);
    assert.ok(background.length <= 3000, `the background pass stays within its block budget: ${background.length}`);
    assert.ok(background.length + onScreen.length < 4000);
    assert.equal(at(background, "Hola 3999"), -1);
    await page.eval(`document.getElementById("t3999").scrollIntoView(); true`);
    await page.frames();
    assert.ok(at(await page.drain(false, 100000), "Hola 3999") >= 0);
  },
  TINY_PAGE,
);

const startingWith = (passages, prefix) => passages.findIndex((pieces) => pieces.join("").startsWith(prefix));

pageTest(
  "a reader deep in a huge page gets the text below them before the text above them",
  async (page) => {
    await page.eval(`document.getElementById("h1500").scrollIntoView(); true`);
    await page.frames();
    await page.call("start", TOKEN);
    await page.drain(true, 100000);
    const background = await page.drain(false, 100000);
    assert.ok(startingWith(background, "1999 ") >= 0, "the end of the page, below the reader, is inside the budget");
    assert.ok(startingWith(background, "1999 ") < startingWith(background, "1490 "), "below the reader goes before above");
    assert.ok(startingWith(background, "1490 ") < startingWith(background, "900 "), "above the reader goes nearest first");
    assert.equal(startingWith(background, "0 "), -1, "the top of the page, farthest above the reader, waits for the reader");
  },
  HUGE_PAGE,
);

pageTest(
  "a background passage that fails gets back in line even when the budget is spent",
  async (page) => {
    await page.call("start", TOKEN);
    await page.drain(true, 100000);
    const failed = await page.call("next", TOKEN, 3, 100000, false);
    const texts = failed.passages.map(([, pieces]) => pieces.map(([, text]) => text).join(""));
    assert.equal(texts.length, 3);
    await page.call("apply", TOKEN, failed.passages.flatMap(([, pieces]) => pieces.map(([id]) => [id, null])));
    const retried = await page.drain(false, 100000);
    for (const text of texts) assert.ok(retried.some((pieces) => pieces.join("") === text), `retried in the background: ${text}`);
  },
  HUGE_PAGE,
);

pageTest("an untranslated fallback after an apply that landed keeps the text and doesn't queue it again", async (page) => {
  await page.call("start", TOKEN);
  const sent = await page.call("next", TOKEN, 1, 600, false);
  const ids = sent.passages.flatMap(([, pieces]) => pieces.map(([id]) => id));
  const texts = sent.passages.map(([, pieces]) => pieces.map(([, text]) => text).join(""));
  assert.equal(texts.length, 1);
  await page.call("apply", TOKEN, sent.passages.flatMap(([, pieces]) => pieces.map(([id, text]) => [id, `EN:${text}`])));
  const landed = await page.eval("document.body.innerHTML");
  assert.equal(await page.call("apply", TOKEN, ids.map((id) => [id, null])), true);
  assert.equal(await page.eval("document.body.innerHTML"), landed, "the fallback leaves the translated text in place");
  await page.frames();
  const rest = await page.drain();
  const again = rest.filter((pieces) => pieces.map((text) => text.replace(/^EN:/, "")).join("") === texts[0]);
  assert.deepEqual(again, [], `the landed passage is not queued again: ${texts[0]}`);
  assert.deepEqual(await page.untranslated(), []);
});

pageTest("an untranslated fallback for a pack that never landed puts its text back in line", async (page) => {
  await page.call("start", TOKEN);
  const sent = await page.call("next", TOKEN, 1, 600, false);
  const texts = sent.passages.map(([, pieces]) => pieces.map(([, text]) => text).join(""));
  assert.equal(texts.length, 1);
  await page.call("apply", TOKEN, sent.passages.flatMap(([, pieces]) => pieces.map(([id]) => [id, null])));
  await page.frames();
  const rest = await page.drain();
  assert.ok(rest.some((pieces) => pieces.join("") === texts[0]), `queued again: ${texts[0]}`);
  assert.deepEqual(await page.untranslated(), []);
});

const CROWDED_PAGE = `<!doctype html><html lang="es"><body style="margin:0;font:16px/1.4 sans-serif">
${Array.from({ length: 2000 }, (_, i) => `<p id="c${i}">${i} ${LONG_PARAGRAPH}</p>`).join("")}
${Array.from({ length: 20000 }, (_, i) => `<div hidden>Escondido ${i}</div>`).join("")}</body></html>`;

pageTest(
  "hidden blocks can't take the watch slots that paragraphs past the budget need",
  async (page) => {
    await page.call("start", TOKEN);
    await page.drain(true, 100000);
    const background = await page.drain(false, 100000);
    assert.equal(startingWith(background, "1999 "), -1, "the last paragraph is past the budget");
    await page.eval(`document.getElementById("c1999").scrollIntoView(); true`);
    await page.frames();
    assert.ok(startingWith(await page.drain(false, 100000), "1999 ") >= 0, "it is translated once the reader scrolls to it");
  },
  CROWDED_PAGE,
);

pageTest(
  "hidden inline alternatives wait behind every rendered passage and still translate",
  async (page) => {
    const original = await page.eval("document.body.innerHTML");
    await page.call("start", TOKEN);
    const first = await page.drain(true);
    assert.deepEqual(first, [["Noticias", " de hoy"], ["Una frase ", "con enlace", " al final."], ["Ver respuestas"]]);
    assert.equal(await page.eval("document.querySelector('small').textContent"), "Archivo completo");
    await page.eval("document.querySelector('small').hidden = false; document.querySelector('details').open = true; true");
    await page.frames();
    assert.deepEqual((await page.drain()).flat(), ["Archivo completo", "Respuesta larga"]);
    assert.deepEqual(await page.untranslated(), []);
    await page.call("revert");
    await page.eval("document.querySelector('small').hidden = true; document.querySelector('details').open = false; true");
    assert.equal(await page.eval("document.body.innerHTML"), original);
  },
  '<nav>Noticias<small hidden>Archivo completo</small><span style="display:contents"> de hoy</span></nav><p>Una frase <a href="#">con enlace</a> al final.</p><details><summary>Ver respuestas</summary>Respuesta larga</details>',
);

pageTest(
  "navigation links pack as individual labels without fragmenting any link or prose",
  async (page) => {
    const original = await page.eval("document.body.innerHTML");
    await page.call("start", TOKEN);
    const first = await page.batch(2, 600, true);
    assert.deepEqual(first.passages.map(([, pieces]) => pieces.map(([, text]) => text)), [["Noticias"], ["Última ", "hora"]]);
    assert.deepEqual(await page.drain(true), [["Mi cuenta"], ["Vuelve a ", "la página de inicio", " para continuar."]]);
    assert.deepEqual(await page.untranslated(), []);
    await page.call("revert");
    assert.equal(await page.eval("document.body.innerHTML"), original);
  },
  '<nav><a href="#">Noticias</a><a href="#">Última <b>hora</b></a> <a href="#">Mi cuenta</a></nav><nav>Vuelve a <a href="#">la página de inicio</a> para continuar.</nav>',
);
