((clearanceDp) => {
  const links = [...document.querySelectorAll('link[rel~="icon"], link[rel="apple-touch-icon"], link[rel="apple-touch-icon-precomposed"], link[rel="shortcut icon"]')];
  const scored = links.filter(l => l.href).map(l => {
    const rel = (l.getAttribute('rel') || '').toLowerCase();
    const size = parseInt((l.getAttribute('sizes') || '').split('x')[0], 10) || (rel.includes('apple') ? 180 : 16);
    const svg = (l.getAttribute('type') || '').includes('svg') || l.href.endsWith('.svg');
    return { href: l.href, score: svg ? 0 : Math.abs(96 - size) };
  }).sort((a, b) => a.score - b.score);
  const resolve = (value) => {
    if (!value || !document.documentElement) return null;
    const probe = document.createElement('i');
    probe.style.color = value;
    if (!probe.style.color) return null;
    probe.style.display = 'none';
    document.documentElement.appendChild(probe);
    const color = getComputedStyle(probe).color;
    probe.remove();
    return color;
  };
  const metas = [...document.querySelectorAll('meta[name="theme-color"]')];
  const meta = metas.find(m => { const media = m.getAttribute('media'); return media && matchMedia(media).matches; }) || metas.find(m => !m.getAttribute('media'));
  const opaque = (color) => color && !/^rgba\(.*,\s*0\)$/.test(color) && color !== 'transparent' ? color : null;
  const background = [document.body, document.documentElement].map(el => el && opaque(getComputedStyle(el).backgroundColor)).find(Boolean) || null;
  const body = document.body;
  const content = !!body && ((body.innerText || '').trim().length > 0 || !!body.querySelector('img,svg,video,canvas,picture,iframe'));
  const scrollRoot = document.scrollingElement || document.documentElement;
  const composedParent = el => el.assignedSlot || el.parentElement || el.getRootNode?.().host || null;
  const dialog = 'dialog[open],[role="dialog"],[role="alertdialog"],[aria-modal="true"]';
  const translucentBackdrop = (color) => {
    if (!color || color === 'transparent') return false;
    const match = /^rgba\(\s*[\d.]+\s*,\s*[\d.]+\s*,\s*[\d.]+\s*,\s*([\d.]+)\s*\)$/.exec(color);
    if (!match) return false;
    const alpha = parseFloat(match[1]);
    return alpha > 0.05 && alpha < 0.98;
  };
  const collectHits = (x, y) => {
    const hits = [];
    const visitedRoots = new Set();
    const walk = (root, depth) => {
      if (!root?.elementsFromPoint || visitedRoots.has(root) || depth > 6) return;
      visitedRoots.add(root);
      for (const el of root.elementsFromPoint(x, y)) {
        if (el.shadowRoot) walk(el.shadowRoot, depth + 1);
        hits.push(el);
      }
    };
    walk(document, 0);
    return hits;
  };
  const detectBottom = () => {
    const w = window.innerWidth;
    const h = window.innerHeight;
    const viewportLocked = !!scrollRoot && scrollRoot.scrollHeight <= h + 12;
    if (w > 0 && h > 0 && document.elementsFromPoint) {
      const xs = [0.1, 0.28, 0.5, 0.72, 0.9].map(f => Math.round(w * f));
      const spacing = Math.max(40, Math.ceil(w / 30));
      let left = 0;
      for (const right of [...xs, w]) {
        const gap = right - left;
        const steps = Math.ceil(gap / spacing);
        for (let i = 1; i < steps; i++) xs.push(left + Math.round(gap * i / steps));
        left = right;
      }
      const ys = [h - 8, h - 24, h - 44, h - 64].filter(y => y >= 0);
      const seen = new Set();
      const interactive = 'a,button,input,select,textarea,[role="button"],[role="tab"],[role="link"],[role="navigation"],[role="tablist"],[role="toolbar"],[role="menuitem"],nav';
      const visible = (style) => style.display !== 'none' && style.visibility !== 'hidden' && parseFloat(style.opacity || '1') > 0.05;
      for (const y of ys) {
        for (const x of xs) {
          for (const hit of collectHits(x, y)) {
            let el = hit;
            let sheetPanel = null;
            let sheetPanelColor = null;
            for (let depth = 0; el && depth < 14; depth++) {
              if (seen.has(el)) break;
              seen.add(el);
              if (el === document.body || el === document.documentElement) break;
              const style = getComputedStyle(el);
              if (!visible(style) || el.closest?.('[hidden],[inert],[aria-hidden="true"]')) break;
              const pos = style.position;
              const r = el.getBoundingClientRect();
              const bg = opaque(style.backgroundColor);
              const hasAction = el.matches?.(interactive) || !!el.querySelector?.(interactive);
              if (r.bottom >= h - 24 && r.top >= 40 && r.height >= 20 && r.height <= h * 0.92 && r.width >= w * 0.4) {
                if (bg && (!sheetPanel || !sheetPanelColor)) {
                  sheetPanel = el;
                  sheetPanelColor = bg;
                } else if (!sheetPanel && hasAction) {
                  sheetPanel = el;
                }
              }
              if (pos === 'fixed' && r.bottom >= h - 16 && r.top < h && r.height >= 20 && r.width >= w * 0.4) {
                if (el.matches?.(dialog)) {
                  return { element: sheetPanel || el, color: sheetPanelColor || bg };
                }
                if (r.top >= 40 && r.height <= h * 0.92 && (bg || hasAction)) {
                  return { element: el, color: bg || sheetPanelColor };
                }
                if (sheetPanel && r.top <= 40 && r.width >= w * 0.9 && translucentBackdrop(style.backgroundColor)) {
                  return { element: sheetPanel, color: sheetPanelColor };
                }
              }
              const nearBottom = r.bottom >= h - 48 && r.top < h && r.height >= 20 && r.height <= h * 0.45 && r.top >= h * 0.5;
              if ((pos === 'fixed' || pos === 'sticky') && nearBottom && hasAction &&
                  style.pointerEvents !== 'none' && r.right > 12 && r.left < w - 12) {
                return { element: el, color: bg };
              }
              if (viewportLocked && style.pointerEvents !== 'none' && r.bottom >= h - 72 && r.top < h && r.height >= 16 && r.height <= h * 0.35 && el.matches?.(interactive)) {
                return { element: el, color: bg };
              }
              if (pos === 'absolute' && nearBottom && r.width >= w * 0.35 && hasAction) {
                let parent = el.parentElement;
                for (let p = 0; parent && p < 6; p++, parent = parent.parentElement) {
                  const ps = getComputedStyle(parent);
                  const pr = parent.getBoundingClientRect();
                  if ((ps.position === 'fixed' || ps.overflowY === 'hidden' || ps.overflowY === 'clip') && pr.height >= h * 0.85 && pr.bottom >= h - 8) {
                    return { element: el, color: bg || opaque(ps.backgroundColor) };
                  }
                }
              }
              el = composedParent(el);
            }
          }
        }
      }
    }
    return { element: null, color: null };
  };
  const measureBottom = () => {
    const next = detectBottom();
    const previous = window.__ardiaDockViewport;
    const width = window.innerWidth;
    const height = window.innerHeight;
    const shrank = previous && previous.width === width && height < previous.height &&
      previous.height - height <= Math.ceil(clearanceDp / (window.visualViewport?.scale || 1)) + 2;
    const retained = previous?.element;
    const dismissed = !retained || retained.isConnected === false ||
      retained.closest?.('[hidden],[inert],[aria-hidden="true"],dialog:not([open])') ||
      retained.style?.display === 'none' || retained.style?.visibility === 'hidden';
    if (shrank && !next.element && !dismissed && height < previous.seenHeight && getComputedStyle(retained).position !== 'sticky') {
      return { element: null, color: previous.color, docked: true };
    }
    if (next.element) {
      window.__ardiaDockViewport = { width, height: shrank ? previous.height : height, seenHeight: height, color: next.color, element: next.element };
    } else {
      delete window.__ardiaDockViewport;
    }
    return { ...next, docked: !!next.element };
  };
  const scale = window.visualViewport?.scale;
  const current = measureBottom();
  const bottomBar = current.docked;
  let needsNativeClearance = false;
  const bottomBarColor = current.color;
  const isViewportLocked = () => !!scrollRoot && scrollRoot.scrollHeight <= window.innerHeight + 12;
  const viewportLocked = isViewportLocked();
  if (window.ardiaPage?.postMessage && window.MutationObserver) {
    if (typeof window.__ardiaStopBottomWatch === 'function') window.__ardiaStopBottomWatch();
    let timer = 0;
    const check = () => {
      timer = 0;
      const next = measureBottom();
      if (window.visualViewport?.scale !== scale || next.docked !== bottomBar || next.color !== current.color ||
          (next.element && next.element !== current.element) || isViewportLocked() !== viewportLocked) {
        window.ardiaPage.postMessage('bottomControlsChanged');
      }
    };
    const schedule = () => {
      if (!timer) timer = window.setTimeout(check, 80);
    };
    const observer = new MutationObserver(schedule);
    const observeOpts = {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ['class', 'style', 'hidden', 'inert', 'aria-hidden', 'open'],
    };
    if (body) observer.observe(body, observeOpts);
    for (let node = current.element; node; node = composedParent(node)) {
      if (node.parentNode?.host) observer.observe(node.parentNode, observeOpts);
      if (node !== body) observer.observe(node, observeOpts);
    }
    let settled = 0;
    let late = 0;
    let viewport = 0;
    const onViewport = () => {
      window.clearTimeout(viewport);
      viewport = window.setTimeout(check, 150);
    };
    const onInteract = () => {
      delete window.__ardiaDockViewport;
      schedule();
      window.clearTimeout(settled);
      window.clearTimeout(late);
      settled = window.setTimeout(check, 450);
      late = window.setTimeout(check, 950);
    };
    document.addEventListener('click', onInteract, true);
    document.addEventListener('pointerup', onInteract, true);
    window.addEventListener('resize', onViewport);
    window.visualViewport?.addEventListener?.('resize', onViewport);
    document.addEventListener('scroll', schedule, true);
    const events = ['close', 'toggle'];
    for (const event of events) document.addEventListener(event, schedule, true);
    document.addEventListener('transitionend', schedule, { capture: true });
    document.addEventListener('animationend', schedule, { capture: true });
    window.__ardiaStopBottomWatch = () => {
      observer.disconnect();
      window.clearTimeout(timer);
      window.clearTimeout(settled);
      window.clearTimeout(late);
      window.clearTimeout(viewport);
      document.removeEventListener('click', onInteract, { capture: true });
      document.removeEventListener('pointerup', onInteract, { capture: true });
      window.removeEventListener('resize', onViewport);
      window.visualViewport?.removeEventListener?.('resize', onViewport);
      document.removeEventListener('scroll', schedule, { capture: true });
      for (const event of events) document.removeEventListener(event, schedule, { capture: true });
      document.removeEventListener('transitionend', schedule, { capture: true });
      document.removeEventListener('animationend', schedule, { capture: true });
    };
  }
  const padId = '__ardia_bottom_pad';
  let padStyle = document.getElementById(padId);
  if (padStyle?.ardiaMatchFooter) {
    window.removeEventListener('scroll', padStyle.ardiaMatchFooter);
    window.removeEventListener('resize', padStyle.ardiaMatchFooter);
  }
  const needsClearance = clearanceDp > 0 && !bottomBar && !viewportLocked && body;
  const clearance = Math.ceil(clearanceDp / (scale > 0 && scale < 1 ? scale : 1));
  const overflowing = needsClearance && body.scrollHeight > body.clientHeight + 1;
  let spacer = body?.ardiaBottomSpacer;
  if (overflowing) {
    if (!spacer) {
      spacer = document.createElement('div');
      body.ardiaBottomSpacer = spacer;
      spacer.setAttribute('aria-hidden', 'true');
      spacer.style.cssText = 'all:initial;display:block;clear:both;flex:none;pointer-events:none;';
    }
    if (spacer.style.height !== clearance + 'px') spacer.style.height = clearance + 'px';
    if (body.lastElementChild !== spacer) body.appendChild(spacer);
  } else {
    spacer?.remove();
    if (body) delete body.ardiaBottomSpacer;
  }
  if (needsClearance && !overflowing) {
    const existing = parseFloat(getComputedStyle(body).paddingBottom || '0') || 0;
    const base = Number(body.dataset.ardiaBasePad ?? existing);
    body.dataset.ardiaBasePad = String(base);
    const total = Math.round(base + clearance);
    const rule = `body{padding-bottom:${total}px !important;}`;
    if (!padStyle) {
      padStyle = document.createElement('style');
      padStyle.id = padId;
      (document.head || document.documentElement).appendChild(padStyle);
    }
    if (padStyle.textContent !== rule) padStyle.textContent = rule;
    const applied = getComputedStyle(body);
    needsNativeClearance = !(parseFloat(applied.paddingBottom) >= total - 0.5);
    const originalShadow = applied.boxShadow;
    let matchedHeight = 0;
    const matchFooter = event => {
      if (!padStyle.isConnected) return;
      const height = scrollRoot.scrollHeight;
      if (height - scrollRoot.scrollTop - window.innerHeight > clearance) {
        matchedHeight = 0;
        return;
      }
      if (event?.type === 'scroll' && matchedHeight === height) return;
      const y = body.getBoundingClientRect().bottom - total - 2;
      if (y < 0 || y >= window.innerHeight) return;
      matchedHeight = height;
      const width = document.documentElement.clientWidth;
      const at = x => {
        for (const el of document.elementsFromPoint(x, y)) {
          if (el === body || el === document.documentElement) break;
          const style = getComputedStyle(el);
          if (style.position === 'fixed' || style.position === 'sticky') continue;
          const color = opaque(style.backgroundColor);
          if (color && el.getBoundingClientRect().width >= width * 0.9) return color;
        }
        return null;
      };
      const color = at(width * 0.1);
      const match = color && color !== background && color === at(width * 0.9);
      const shadow = originalShadow === 'none' ? '' : ', ' + originalShadow;
      const css = match ? rule + `body{box-shadow:inset 0 -${clearance}px 0 ${color}${shadow} !important;}` : rule;
      if (padStyle.textContent !== css) padStyle.textContent = css;
    };
    if (!needsNativeClearance) {
      padStyle.ardiaMatchFooter = matchFooter;
      window.addEventListener('scroll', matchFooter, { passive: true });
      window.addEventListener('resize', matchFooter);
      matchFooter();
    }
  } else if (padStyle) {
    padStyle.remove();
    if (body) delete body.dataset.ardiaBasePad;
  }
  return JSON.stringify({ icon: scored.length ? scored[0].href : null, theme: meta ? resolve(meta.getAttribute('content')) : null, background, content, bottomBar: bottomBar || needsNativeClearance, bottomBarColor });
})
