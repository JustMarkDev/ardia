import Foundation

nonisolated public enum ElementZapCommand: String, Hashable, Sendable {
  case apply
  case start
  case highlight
  case hide
  case restore
  case stop
}

nonisolated public enum ElementZapScript {
  public typealias Command = ElementZapCommand

  public static let worldName = "ArdiaElementZap"
  public static let handler = "ardiaElementZap"
  public static let styleID = "ardia-hidden-elements"
  public static let mark = "data-ardia-zapped"

  public static func arguments(_ command: Command, selectors: [String] = [], selector: String = "") -> [String: Any] {
    ["command": command.rawValue, "selectors": selectors, "selector": selector]
  }

  static func source(for command: Command, selectors: [String]) -> String {
    if command == .apply, selectors.isEmpty { return "return window.__ardiaZap?.apply([]) ?? 0;" }
    return source
  }

  public static let source = #"""
    if (!window.__ardiaZap) {
      const STYLE_ID = 'ardia-hidden-elements';
      const MARK = 'data-ardia-zapped';
      const FADING = 'data-ardia-zap-fading';
      const FADED = ['opacity', 'transform', 'transition'];
      const LONGEST = 512;
      const DEEPEST = 12;
      const REFUSED = /[{};<>\\`@]/;
      const COMMENTISH = /[/][*]|[*][/]/;
      const PRINTABLE = /^[\x20-\x7e]+$/;
      const SAFE_NAME = /^[A-Za-z_][A-Za-z0-9_-]{0,63}$/;
      const GENERATED = /[0-9]{3,}/;
      const state = { selectors: [], observer: null, queued: false, picking: false, picked: null, box: null, start: null, watchingRestore: false, saved: new WeakMap(), fades: new WeakMap(), pending: new Set() };
      const post = (body) => { try { window.webkit.messageHandlers.ardiaElementZap.postMessage(body); } catch (error) {} };
      const valid = (selector) => typeof selector === 'string' && selector.length > 0 && selector.length <= LONGEST
        && PRINTABLE.test(selector) && !REFUSED.test(selector) && !COMMENTISH.test(selector);
      const all = (selector) => { try { return Array.from(document.querySelectorAll(selector)); } catch (error) { return []; } };
      const unique = (selector, el) => { const found = all(selector); return found.length === 1 && found[0] === el; };
      const outside = (node) => !node || node === document.body || node === document.documentElement;
      const quiet = () => window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
      const segment = (el) => {
        const tag = el.localName;
        if (!SAFE_NAME.test(tag)) { return null; }
        const classes = Array.from(el.classList).filter((name) => SAFE_NAME.test(name) && !GENERATED.test(name)).slice(0, 2);
        let text = tag + classes.map((name) => '.' + name).join('');
        const parent = el.parentElement;
        if (parent) {
          const same = Array.from(parent.children).filter((child) => child.localName === tag);
          if (same.length > 1) { text += ':nth-of-type(' + (same.indexOf(el) + 1) + ')'; }
        }
        return text;
      };
      const byId = (el) => el.id && SAFE_NAME.test(el.id) && !GENERATED.test(el.id) && unique('#' + el.id, el) ? '#' + el.id : null;
      const selectorFor = (el) => {
        const own = byId(el);
        if (own) { return own; }
        const parts = [];
        let node = el;
        while (!outside(node)) {
          const anchor = node === el ? null : byId(node);
          if (anchor) {
            parts.unshift(anchor);
            break;
          }
          const part = segment(node);
          if (!part) { return null; }
          parts.unshift(part);
          const candidate = parts.join(' ');
          if (candidate.length > LONGEST) { return null; }
          if (unique(candidate, el)) { return candidate; }
          node = node.parentElement;
        }
        const full = parts.join(' ');
        return valid(full) && unique(full, el) ? full : null;
      };
      const chainFrom = (el) => {
        const chain = [];
        let node = el;
        while (!outside(node) && chain.length < DEEPEST) {
          const selector = selectorFor(node);
          if (selector && valid(selector) && !chain.includes(selector)) { chain.push(selector); }
          node = node.parentElement;
        }
        return chain;
      };
      const mark = (el) => {
        if (el.hasAttribute(MARK)) { return; }
        state.saved.set(el, [el.style.getPropertyValue('display'), el.style.getPropertyPriority('display')]);
        el.style.setProperty('display', 'none', 'important');
        el.setAttribute(MARK, '1');
      };
      const unmark = (el) => {
        const saved = state.saved.get(el);
        if (saved && saved[0]) { el.style.setProperty('display', saved[0], saved[1]); } else { el.style.removeProperty('display'); }
        el.removeAttribute(MARK);
      };
      const unmarkAll = () => {
        for (const el of document.querySelectorAll('[' + MARK + ']')) { unmark(el); }
      };
      const fadeOut = (el) => {
        if (el.hasAttribute(FADING)) { return; }
        state.fades.set(el, FADED.map((name) => [name, el.style.getPropertyValue(name), el.style.getPropertyPriority(name)]));
        el.setAttribute(FADING, '1');
        el.style.setProperty('transition', 'opacity 0.18s ease-out, transform 0.18s ease-out', 'important');
        el.style.setProperty('opacity', '0', 'important');
        el.style.setProperty('transform', 'scale(0.98)', 'important');
      };
      const stillFading = (el) => Array.from(state.pending).some((selector) => { try { return el.matches(selector); } catch (error) { return false; } });
      const clearFades = () => {
        for (const el of document.querySelectorAll('[' + FADING + ']')) {
          if (stillFading(el)) { continue; }
          for (const [name, value, priority] of state.fades.get(el) || []) {
            if (value) { el.style.setProperty(name, value, priority); } else { el.style.removeProperty(name); }
          }
          el.removeAttribute(FADING);
        }
      };
      const enforce = () => {
        state.queued = false;
        const matched = new Set();
        for (const selector of state.selectors) {
          for (const el of all(selector)) { matched.add(el); }
        }
        for (const el of document.querySelectorAll('[' + MARK + ']')) {
          if (!matched.has(el)) { unmark(el); }
        }
        for (const el of matched) { mark(el); }
      };
      const watch = (on) => {
        if (!on) {
          if (state.observer) { state.observer.disconnect(); state.observer = null; }
          return;
        }
        if (state.observer || !document.documentElement) { return; }
        state.observer = new MutationObserver(() => {
          if (state.queued) { return; }
          state.queued = true;
          requestAnimationFrame(enforce);
        });
        state.observer.observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ['id', 'class'] });
      };
      const apply = (selectors) => {
        state.selectors = (Array.isArray(selectors) ? selectors : []).filter(valid).slice(0, 100);
        const root = document.head || document.documentElement;
        if (!root) {
          document.addEventListener('DOMContentLoaded', () => apply(state.selectors), { once: true });
          return 0;
        }
        let style = document.getElementById(STYLE_ID);
        if (!style && state.selectors.length > 0) {
          style = document.createElement('style');
          style.id = STYLE_ID;
          root.appendChild(style);
        }
        if (style) { style.textContent = state.selectors.map((selector) => selector + ' { display: none !important; }').join('\n'); }
        unmarkAll();
        const blocked = state.selectors.length > 0 && (!style || !style.sheet || style.sheet.cssRules.length === 0);
        if (blocked) { enforce(); }
        watch(blocked);
        clearFades();
        place();
        return state.selectors.length;
      };
      const box = () => {
        if (state.box && state.box.isConnected) { return state.box; }
        const el = document.createElement('ardia-zap-box');
        el.setAttribute('aria-hidden', 'true');
        el.style.cssText = 'position:fixed;z-index:2147483647;pointer-events:none;box-sizing:border-box;display:none;'
          + 'border:2px solid #ff2d55;outline:2px solid rgba(255,255,255,0.92);border-radius:4px;'
          + 'background:rgba(255,45,85,0.16);box-shadow:0 0 0 9999px rgba(0,0,0,0.12);'
          + (quiet() ? '' : 'transition:left 0.12s ease-out,top 0.12s ease-out,width 0.12s ease-out,height 0.12s ease-out;');
        (document.documentElement || document).appendChild(el);
        state.box = el;
        return el;
      };
      const place = () => {
        if (!state.picking) { return; }
        const el = box();
        const target = state.picked ? all(state.picked)[0] : null;
        if (!target) {
          el.style.display = 'none';
          return;
        }
        const rect = target.getBoundingClientRect();
        el.style.display = 'block';
        el.style.left = rect.left + 'px';
        el.style.top = rect.top + 'px';
        el.style.width = Math.max(rect.width, 2) + 'px';
        el.style.height = Math.max(rect.height, 2) + 'px';
      };
      const swallow = (event) => {
        if (!state.picking) { return; }
        event.preventDefault();
        event.stopPropagation();
        event.stopImmediatePropagation();
      };
      const down = (event) => {
        if (!state.picking || !event.isPrimary) { return; }
        state.start = { x: event.clientX, y: event.clientY, moved: false };
        event.stopPropagation();
        event.stopImmediatePropagation();
      };
      const move = (event) => {
        const start = state.start;
        if (start && Math.hypot(event.clientX - start.x, event.clientY - start.y) > 10) { start.moved = true; }
      };
      const cancel = () => { state.start = null; };
      const pickAt = (x, y) => {
        const el = document.elementFromPoint(x, y);
        post({ type: 'pick', chain: outside(el) ? [] : chainFrom(el) });
      };
      const up = (event) => {
        const start = state.start;
        state.start = null;
        if (!state.picking || !start || start.moved || !event.isPrimary) { return; }
        swallow(event);
        state.pickedAt = Date.now();
        pickAt(event.clientX, event.clientY);
      };
      const tapped = (event) => {
        swallow(event);
        if (!state.picking) { return; }
        if (state.pickedAt && Date.now() - state.pickedAt < 400) { return; }
        pickAt(event.clientX, event.clientY);
      };
      const reflow = () => { if (state.picking) { requestAnimationFrame(place); } };
      const listeners = [
        ['pointerdown', down], ['pointermove', move], ['pointercancel', cancel], ['pointerup', up],
        ['click', tapped], ['dblclick', swallow], ['auxclick', swallow], ['contextmenu', swallow],
        ['mousedown', swallow], ['mouseup', swallow], ['touchend', swallow], ['submit', swallow],
        ['scroll', reflow], ['resize', reflow],
      ];
      const start = () => {
        if (state.picking) { return true; }
        state.picking = true;
        state.picked = null;
        state.pickedAt = 0;
        for (const [name, handler] of listeners) { window.addEventListener(name, handler, { capture: true, passive: false }); }
        if (!state.watchingRestore) {
          state.watchingRestore = true;
          window.addEventListener('pageshow', (event) => { if (event.persisted && state.picking) { stop(); } }, { capture: true });
        }
        place();
        return true;
      };
      const stop = () => {
        state.picking = false;
        state.picked = null;
        state.start = null;
        state.pickedAt = 0;
        for (const [name, handler] of listeners) { window.removeEventListener(name, handler, { capture: true }); }
        if (state.box) { state.box.remove(); }
        state.box = null;
        return true;
      };
      const highlight = (selector) => {
        state.picked = valid(selector) ? selector : null;
        place();
        return state.picked ? all(state.picked).length : 0;
      };
      const adding = (selector) => state.selectors.includes(selector) ? state.selectors : state.selectors.concat([selector]);
      const hide = (selector) => {
        if (!valid(selector)) { return 0; }
        const found = all(selector);
        state.picked = null;
        place();
        if (quiet() || found.length === 0) {
          apply(adding(selector));
          return found.length;
        }
        state.pending.add(selector);
        for (const el of found) { fadeOut(el); }
        setTimeout(() => { if (state.pending.delete(selector)) { apply(adding(selector)); } }, 190);
        return found.length;
      };
      const restore = (selector) => {
        state.pending.delete(selector);
        return apply(state.selectors.filter((kept) => kept !== selector));
      };
      window.__ardiaZap = { apply, start, stop, highlight, hide, restore };
    }
    const zap = window.__ardiaZap;
    switch (command) {
      case 'apply': return zap.apply(selectors);
      case 'start': return zap.start();
      case 'highlight': return zap.highlight(selector);
      case 'hide': return zap.hide(selector);
      case 'restore': return zap.restore(selector);
      case 'stop': return zap.stop();
      default: return null;
    }
    """#
}
