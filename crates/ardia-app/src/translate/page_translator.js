const KEY = Symbol.for("ardia.translator");
if (!window[KEY]) {
  const SKIP = "script,style,noscript,template,code,pre,kbd,samp,var,textarea,input,select,option,svg,math,iframe,[contenteditable]:not([contenteditable=false]),[translate=no],.notranslate";
  const BLOCK = "p,li,dd,dt,td,th,caption,figcaption,blockquote,h1,h2,h3,h4,h5,h6,summary,legend,label,button,div,section,article,aside,header,footer,main,nav,form,fieldset,details,dialog,body";
  const LETTER = /\p{L}/u;
  const MAX_WATCHED = 20000;
  const MAX_TEXT = 20000;
  const MAX_PIECES = 40;
  const MAX_RETRIES = 2;
  const MARGIN = 300;
  const COMPACT_AT = 1024;
  const MAX_SORTED = 2000;
  const EAGER_CHARS = 150000;
  const EAGER_BLOCKS = 3000;
  const ENDS_IN_SPACE = /\s$/;
  const STARTS_WITH_SPACE = /^\s/;
  const SPACE_RUN = /[ \t\n\r\f]+/g;
  const PRESERVED = /^(pre|break-spaces)/;
  const skipCache = new WeakMap();
  const skipped = (el) => {
    if (!el) return true;
    let v = skipCache.get(el);
    if (v === undefined) skipCache.set(el, (v = !!el.closest(SKIP)));
    return v;
  };
  let spaceCache = new WeakMap();
  const preservesSpace = (el) => {
    if (!el) return false;
    let v = spaceCache.get(el);
    if (v === undefined) spaceCache.set(el, (v = PRESERVED.test(getComputedStyle(el).whiteSpace)));
    return v;
  };
  const blockCache = new WeakMap();
  const blockOf = (el) => {
    let b = blockCache.get(el);
    if (b === undefined) blockCache.set(el, (b = el.closest(BLOCK) || document.documentElement));
    return b;
  };
  const nearScreen = (r, margin) => r.bottom >= -margin && r.top <= innerHeight + margin && r.right >= 0 && r.left <= innerWidth;
  const eligible = (n) => n.nodeType === 3 && n.nodeValue.length <= MAX_TEXT && LETTER.test(n.nodeValue) && !skipped(n.parentElement);
  const root = () => document.body || document.documentElement;
  const t = (window[KEY] = {
    active: false,
    token: null,
    seq: 0,
    done: 0,
    records: new Map(),
    byId: new Map(),
    front: [],
    soon: [],
    queue: [],
    head: 0,
    behind: [],
    queued: new Set(),
    deferred: new Set(),
    eagerChars: 0,
    eagerBlocks: 0,
    reserved: new WeakSet(),
    retries: new WeakMap(),
    watched: new WeakSet(),
    watchedCount: 0,
    observer: null,
    visibility: null,
    holds(token) {
      return this.active && this.token === token;
    },
    sample() {
      const w = document.createTreeWalker(root(), NodeFilter.SHOW_TEXT);
      let text = "";
      for (let n = w.nextNode(), i = 0; n && text.length < 2500 && i < 20000; n = w.nextNode(), i++) if (eligible(n)) text += n.nodeValue.trim() + " ";
      return { lang: document.documentElement.lang || "", text, active: this.active };
    },
    enqueue(block, eager, size, later) {
      if (this.queued.has(block)) return;
      const r = block.getBoundingClientRect();
      const shown = r.width || r.height;
      if (shown && nearScreen(r, MARGIN)) {
        this.queued.add(block);
        (nearScreen(r, 0) ? this.front : this.soon).push(block);
        return;
      }
      later.push({ block, size, shown: eager && shown, above: r.bottom < -MARGIN });
    },
    reserve(block, size) {
      if (this.reserved.has(block)) return true;
      if (this.eagerBlocks >= EAGER_BLOCKS || this.eagerChars + size > EAGER_CHARS) return false;
      this.reserved.add(block);
      this.eagerBlocks++;
      this.eagerChars += size;
      return true;
    },
    admit(later) {
      const shown = later.filter((entry) => entry.shown);
      for (const entry of shown) this.watch(entry.block);
      for (const entry of later) if (!entry.shown) this.watch(entry.block);
      const admitted = (list) =>
        list
          .filter(({ block, size }) => {
            if (!this.reserve(block, size)) return false;
            this.queued.add(block);
            return true;
          })
          .map(({ block }) => block);
      this.queue.push(...admitted(shown.filter((entry) => !entry.above)));
      this.behind.push(...admitted(shown.filter((entry) => entry.above).reverse()).reverse());
    },
    watch(block) {
      if (!this.watched.has(block) && this.watchedCount < MAX_WATCHED) {
        this.watched.add(block);
        this.watchedCount++;
        this.visibility.observe(block);
      }
    },
    unwatch(block) {
      if (!this.watched.delete(block)) return;
      this.watchedCount--;
      this.visibility.unobserve(block);
    },
    refresh() {
      const near = this.front.concat(this.soon).filter((block) => this.queued.has(block));
      const sorted = near.slice(0, MAX_SORTED);
      const visible = new Set(sorted.filter((block) => block.isConnected && nearScreen(block.getBoundingClientRect(), 0)));
      this.front = [...visible];
      this.soon = near.filter((block) => !visible.has(block));
    },
    onScreen() {
      return this.front.concat(this.soon).filter((block) => this.queued.has(block)).length;
    },
    take(screen) {
      for (const near of [this.front, this.soon]) {
        while (near.length) {
          const block = near.shift();
          if (this.queued.has(block)) return block;
        }
      }
      if (screen) return null;
      while (this.head < this.queue.length) {
        const block = this.queue[this.head++];
        if (this.head >= COMPACT_AT && this.head * 2 >= this.queue.length) {
          this.queue = this.queue.slice(this.head);
          this.head = 0;
        }
        if (this.queued.has(block)) return block;
      }
      while (this.behind.length) {
        const block = this.behind.pop();
        if (this.queued.has(block)) return block;
      }
      return null;
    },
    track(node, eager) {
      const blocks = new Map();
      const add = (n) => {
        const b = blockOf(n.parentElement);
        blocks.set(b, (blocks.get(b) || 0) + n.nodeValue.length);
      };
      if (node.nodeType === 3) {
        if (eligible(node)) add(node);
      } else if (node.nodeType === 1 && !skipped(node)) {
        const w = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
        for (let n = w.nextNode(); n; n = w.nextNode()) if (eligible(n)) add(n);
      }
      const later = [];
      for (const [b, size] of blocks) this.enqueue(b, eager, size, later);
      this.admit(later);
    },
    pieces(block, screen) {
      if (screen && block.tagName === "DETAILS" && !block.open && getComputedStyle(block, "::details-content").contentVisibility === "hidden") {
        this.deferred.add(block);
        return [];
      }
      const range = screen && document.createRange();
      const out = [];
      const w = document.createTreeWalker(block, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
      let separated = false;
      for (let n = w.nextNode(); n; n = w.nextNode()) {
        if (n.nodeType === 1) {
          if (n.tagName === "BR") separated = true;
        } else if (eligible(n) && !this.records.has(n) && blockOf(n.parentElement) === block) {
          if (range) {
            range.selectNodeContents(n);
            if (!range.getClientRects().length) {
              this.deferred.add(block);
              continue;
            }
          }
          const previous = out[out.length - 1];
          const gap = !!previous && separated && !ENDS_IN_SPACE.test(previous.node.nodeValue) && !STARTS_WITH_SPACE.test(n.nodeValue);
          out.push({ node: n, gap });
          separated = false;
        } else if (n.nodeValue.length) separated = true;
      }
      return out;
    },
    release(node) {
      this.records.delete(node);
      const tries = (this.retries.get(node) || 0) + 1;
      this.retries.set(node, tries);
      if (tries <= MAX_RETRIES && node.isConnected) this.track(node, true);
    },
    start(token) {
      if (this.active) return this.token === token;
      spaceCache = new WeakMap();
      this.active = true;
      this.token = token;
      this.visibility = new IntersectionObserver((entries) => {
        const seen = [];
        for (const e of entries) {
          if (!e.isIntersecting) continue;
          this.unwatch(e.target);
          this.queued.add(e.target);
          seen.push(e.target);
        }
        this.front.unshift(...seen);
      }, { rootMargin: MARGIN + "px 0px" });
      this.track(root(), true);
      this.observer = new MutationObserver((mutations) => {
        for (const m of mutations) {
          if (m.type === "characterData") {
            const rec = this.records.get(m.target);
            if (rec && m.target.nodeValue === rec.applied) continue;
            if (rec) this.records.delete(m.target);
            this.track(m.target);
          } else for (const n of m.addedNodes) this.track(n);
        }
      });
      this.observer.observe(document.documentElement, { childList: true, subtree: true, characterData: true });
      return true;
    },
    next(token, max, maxChars, screen) {
      if (!this.active || this.token !== token) return { passages: [], more: false, gone: true, done: 0, total: 0 };
      if (!screen && this.deferred.size) {
        for (const block of this.deferred) {
          if (this.queued.has(block)) continue;
          this.queued.add(block);
          this.soon.push(block);
        }
        this.deferred.clear();
      }
      this.refresh();
      const passages = [];
      let chars = 0;
      while (this.queued.size && passages.length < max && chars < maxChars) {
        const block = this.take(screen);
        if (!block) break;
        this.queued.delete(block);
        this.unwatch(block);
        if (!block.isConnected) continue;
        const nodes = this.pieces(block, screen);
        const links = block.matches("nav,[role=navigation]") && nodes.map(({ node }) => node.parentElement.closest("a[href]"));
        const labels = links && links.every(Boolean);
        for (let i = 0; i < nodes.length;) {
          if (passages.length >= max) {
            this.front.unshift(block);
            this.queued.add(block);
            break;
          }
          const pieces = [];
          let previous = null;
          let attempt = 0;
          const start = i;
          while (i < nodes.length && i - start < MAX_PIECES && (!labels || links[i] === links[start])) {
            const { node, gap } = nodes[i++];
            attempt = Math.max(attempt, this.retries.get(node) || 0);
            const id = ++this.seq;
            const spaced = gap && previous !== null;
            if (spaced) previous.gapAfter = true;
            previous = { orig: node.nodeValue, applied: null, gapBefore: spaced, gapAfter: false };
            this.byId.set(id, node);
            this.records.set(node, previous);
            const text = preservesSpace(node.parentElement) ? node.nodeValue : node.nodeValue.replace(SPACE_RUN, " ");
            pieces.push([id, spaced ? " " + text : text]);
            chars += node.nodeValue.length;
          }
          pieces[0][1] = pieces[0][1].trimStart();
          pieces[pieces.length - 1][1] = pieces[pieces.length - 1][1].trimEnd();
          passages.push([++this.seq, pieces, attempt]);
        }
      }
      this.done += passages.length;
      const left = screen ? this.onScreen() : this.queued.size;
      return { passages, more: left > 0, gone: false, done: this.done, total: this.done + left };
    },
    apply(token, results) {
      if (!this.active || this.token !== token) return false;
      for (const [id, text] of results) {
        const node = this.byId.get(id);
        this.byId.delete(id);
        const rec = node && this.records.get(node);
        if (!rec || rec.applied !== null || !node.isConnected || node.nodeValue !== rec.orig) continue;
        if (typeof text !== "string") {
          this.release(node);
          continue;
        }
        const [, textLead, body, textTrail] = text.match(/^(\s*)([\s\S]*?)(\s*)$/);
        const origLead = rec.orig.match(/^\s*/)[0];
        const origTrail = rec.orig.match(/\s*$/)[0];
        rec.applied = (origLead || (rec.gapBefore ? "" : textLead)) + body + (origTrail || (rec.gapAfter ? "" : textTrail));
        node.nodeValue = rec.applied;
      }
      return true;
    },
    revert(token) {
      if (token && this.token !== token) return false;
      this.active = false;
      this.token = null;
      if (this.observer) this.observer.disconnect();
      if (this.visibility) this.visibility.disconnect();
      this.observer = this.visibility = null;
      this.front = [];
      this.soon = [];
      this.queue = [];
      this.head = 0;
      this.behind = [];
      this.queued = new Set();
      this.deferred.clear();
      this.eagerChars = this.eagerBlocks = 0;
      this.reserved = new WeakSet();
      this.watched = new WeakSet();
      this.retries = new WeakMap();
      this.watchedCount = this.done = 0;
      for (const [node, rec] of this.records) if (rec.applied !== null && node.nodeValue === rec.applied) node.nodeValue = rec.orig;
      this.records.clear();
      this.byId.clear();
      return true;
    },
  });
}
