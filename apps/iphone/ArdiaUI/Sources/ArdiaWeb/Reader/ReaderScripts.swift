import Foundation

nonisolated public enum ReaderScripts {
  public static let worldName = "ArdiaReader"

  public static let extract = #"""
  const LIMIT_BLOCKS = 2000;
  const skip = /comment|footer|footnote|masthead|related|share|social|sponsor|promo|sidebar|nav|menu|banner|cookie|subscribe|newsletter|advert/i;
  const textOf = (node) => (node.innerText || node.textContent || '').trim();
  const score = (node) => {
    let total = 0;
    for (const p of node.querySelectorAll('p')) {
      const length = textOf(p).length;
      if (length > 40) { total += Math.min(length, 1000) + 20 * (textOf(p).split(',').length); }
    }
    const tag = node.tagName;
    if (tag === 'ARTICLE') { total *= 1.4; }
    if (tag === 'MAIN' || node.getAttribute('role') === 'main') { total *= 1.2; }
    if (skip.test((node.className || '') + ' ' + (node.id || ''))) { total *= 0.3; }
    return total;
  };
  let best = null;
  let bestScore = 0;
  for (const node of document.querySelectorAll('article, main, [role=main], section, div')) {
    const value = score(node);
    if (value > bestScore * 1.05 || (value >= bestScore && best && best.contains(node) && value > bestScore * 0.92)) {
      best = node;
      bestScore = value;
    }
  }
  if (!best || bestScore < 400) { return { blocks: [] }; }
  const blocks = [];
  const taken = [];
  const rejected = (element) => {
    for (let node = element; node && node !== best; node = node.parentElement) {
      if (/^(NAV|ASIDE|FOOTER|FORM|BUTTON|FIGCAPTION)$/.test(node.tagName)) { return true; }
      if (skip.test((typeof node.className === 'string' ? node.className : '') + ' ' + (node.id || ''))) { return true; }
    }
    const style = getComputedStyle(element);
    return style.display === 'none' || style.visibility === 'hidden';
  };
  for (const element of best.querySelectorAll('h1, h2, h3, h4, h5, h6, p, blockquote, li, pre, img')) {
    if (blocks.length >= LIMIT_BLOCKS) { break; }
    if (taken.some((parent) => parent.contains(element)) || rejected(element)) { continue; }
    const tag = element.tagName;
    if (/^H[1-6]$/.test(tag)) {
      blocks.push({ k: tag.toLowerCase(), t: textOf(element) });
    } else if (tag === 'P') {
      blocks.push({ k: 'p', t: textOf(element) });
    } else if (tag === 'BLOCKQUOTE') {
      blocks.push({ k: 'q', t: textOf(element) });
    } else if (tag === 'LI') {
      blocks.push({ k: element.parentElement && element.parentElement.tagName === 'OL' ? 'oli' : 'li', t: textOf(element) });
    } else if (tag === 'PRE') {
      blocks.push({ k: 'pre', t: element.textContent || '' });
    } else if (tag === 'IMG') {
      if (element.naturalWidth < 200) { continue; }
      const figure = element.closest('figure');
      const caption = figure && figure.querySelector('figcaption');
      blocks.push({ k: 'img', src: element.currentSrc || element.src, t: caption ? textOf(caption) : (element.alt || '') });
      continue;
    }
    taken.push(element);
  }
  const meta = (name) => {
    const element = document.querySelector(`meta[property="${name}"], meta[name="${name}"]`);
    return element ? (element.getAttribute('content') || '') : '';
  };
  const heading = best.querySelector('h1');
  return {
    title: meta('og:title') || (heading ? textOf(heading) : document.title),
    byline: meta('author') || meta('article:author'),
    site: meta('og:site_name'),
    lead: meta('og:image'),
    blocks
  };
  """#
}
