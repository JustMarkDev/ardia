(() => {
  const KEPT = Symbol.for("ardia.find-field");
  const OUT_OF_REACH = Symbol();
  const focused = () => {
    let el = document.activeElement;
    for (;;) {
      if (el && el.shadowRoot && el.shadowRoot.activeElement) el = el.shadowRoot.activeElement;
      else if (el && (el.tagName === "IFRAME" || el.tagName === "FRAME")) {
        try { el = el.contentDocument.activeElement; } catch { return OUT_OF_REACH; }
      } else return el;
    }
  };
  const isTextField = (el) =>
    (el.tagName === "TEXTAREA" || (el.tagName === "INPUT" && /^(text|search|url|email|tel|)$/i.test(el.getAttribute("type") || ""))) &&
    !el.readOnly && !el.matches(":disabled");
  const editable = (el) => (el && (isTextField(el) || el.isContentEditable) ? el : null);
  const kept = () => {
    const el = globalThis[KEPT];
    return el?.isConnected && el.ownerDocument.defaultView ? editable(el) : null;
  };
  const field = () => {
    const at = focused();
    if (at === OUT_OF_REACH || (at && !editable(at) && /^(TEXTAREA|INPUT)$/.test(at.tagName))) {
      delete globalThis[KEPT];
      return null;
    }
    const el = editable(at);
    if (!el) return kept();
    globalThis[KEPT] = el;
    return el;
  };
  const remember = () => !!field();
  const forget = () => delete globalThis[KEPT];
  const fold = (text) => Array.from(text, (c) => (c.toLowerCase().length === c.length ? c.toLowerCase() : c)).join("").replaceAll("\u03c2", "\u03c3");
  const replace = (query, replacement, all) => {
    const el = field();
    const done = (found, count) => ({ field: found, count });
    const q = fold(query);
    if (!el || !q) return done(false, 0);
    const doc = el.ownerDocument, win = doc.defaultView;
    if (isTextField(el)) {
      const selects = el.selectionStart !== null;
      const insert = (start, end, text) => {
        el.focus();
        if (selects) el.setSelectionRange(start, end);
        else {
          text = el.value.slice(0, start) + text + el.value.slice(end);
          [start, end] = [0, el.value.length];
          el.select();
        }
        if (!doc.execCommand("insertText", false, text)) {
          if (selects) el.setRangeText(text, start, end, "end");
          else el.value = text;
          el.dispatchEvent(new win.InputEvent("input", { bubbles: true, inputType: "insertReplacementText", data: text }));
        }
      };
      const value = el.value, lower = fold(value);
      if (all) {
        let out = "", last = 0, count = 0;
        for (let i = lower.indexOf(q); i !== -1; i = lower.indexOf(q, i + q.length), count++) {
          out += value.slice(last, i) + replacement;
          last = i + q.length;
        }
        if (count) insert(0, value.length, out + value.slice(last));
        return done(true, count);
      }
      const selected = lower.slice(el.selectionStart, el.selectionEnd) === q;
      let at = selected ? el.selectionStart : lower.indexOf(q, el.selectionEnd);
      if (at === -1) at = lower.indexOf(q);
      if (at === -1) return done(true, 0);
      insert(at, at + q.length, replacement);
      const after = fold(el.value);
      let next = after.indexOf(q, at + replacement.length);
      if (next === -1) next = after.indexOf(q);
      if (selects && next !== -1) el.setSelectionRange(next, next + q.length);
      return done(true, 1);
    }
    const matches = () => {
      const found = [];
      const walker = doc.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      for (let n; (n = walker.nextNode()); ) {
        const t = fold(n.data);
        for (let i = t.indexOf(q); i !== -1; i = t.indexOf(q, i + q.length)) {
          const r = doc.createRange();
          r.setStart(n, i);
          r.setEnd(n, i + q.length);
          found.push(r);
        }
      }
      return found;
    };
    const root = el.getRootNode();
    const sel = root.getSelection ? root.getSelection() : win.getSelection();
    const select = (r) => {
      sel.removeAllRanges();
      sel.addRange(r);
    };
    const replace = (r) => {
      select(r);
      if (!doc.execCommand("insertText", false, replacement)) {
        r.deleteContents();
        r.insertNode(doc.createTextNode(replacement));
      }
    };
    el.focus();
    const found = matches();
    if (all) {
      for (const r of found.reverse()) replace(r);
      return done(true, found.length);
    }
    const current = sel.rangeCount ? sel.getRangeAt(0) : null;
    const isCurrent = (r) => current && r.compareBoundaryPoints(Range.START_TO_START, current) === 0 && r.compareBoundaryPoints(Range.END_TO_END, current) === 0;
    const target = found.find(isCurrent) || (current && found.find((r) => r.compareBoundaryPoints(Range.START_TO_START, current) >= 0)) || found[0];
    if (!target) return done(true, 0);
    replace(target);
    const caret = sel.rangeCount ? sel.getRangeAt(0) : null;
    const rest = matches();
    const next = (caret && rest.find((r) => r.compareBoundaryPoints(Range.START_TO_END, caret) >= 0)) || rest[0];
    if (next) select(next);
    return done(true, 1);
  };
  return { remember, forget, replace };
})()
