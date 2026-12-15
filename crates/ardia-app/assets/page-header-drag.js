((fx, fy, anySite) => {
  const viewport = window.visualViewport;
  if (viewport && (viewport.scale !== 1 || viewport.offsetLeft !== 0 || viewport.offsetTop !== 0)) return null;
  const x = fx * innerWidth;
  const y = fy * innerHeight;
  const element = document.elementFromPoint(x, y);
  const layoutElements = new Set(["HTML", "BODY", "DIV", "HEADER", "NAV", "MAIN", "SECTION", "ARTICLE", "ASIDE", "FOOTER"]);
  if (!element || document.pointerLockElement) return null;
  if (!layoutElements.has(element.tagName) && (!anySite || element.matches("img, picture"))) return null;
  const interactive = "a, area, button, input, textarea, select, label, summary, details, dialog, [popover], audio, video, canvas, svg, iframe, object, embed, [tabindex], [draggable], [contenteditable], [aria-controls], [aria-haspopup]";
  const widgetRoles = new Set(["alertdialog", "application", "button", "checkbox", "columnheader", "combobox", "dialog", "grid", "gridcell", "link", "listbox", "menu", "menubar", "menuitem", "menuitemcheckbox", "menuitemradio", "option", "radio", "radiogroup", "rowheader", "scrollbar", "searchbox", "separator", "slider", "spinbutton", "switch", "tab", "tablist", "textbox", "tree", "treegrid", "treeitem"]);
  for (let ancestor = element; ancestor; ancestor = ancestor.parentElement) {
    if (ancestor.matches(interactive) || ancestor.isContentEditable) return null;
    const roles = (ancestor.getAttribute("role") || "").toLowerCase().split(/\s+/);
    if (roles.some((role) => widgetRoles.has(role))) return null;
    const touchAction = getComputedStyle(ancestor).touchAction;
    const root = ancestor === document.body || ancestor === document.documentElement;
    const ownGesture = root ? touchAction === "none" : !["auto", "manipulation"].includes(touchAction);
    if (ownGesture) return null;
  }
  const style = getComputedStyle(element);
  if (style.cursor !== "auto" && style.cursor !== "default") return null;
  if (style.userSelect === "none") return [element, x, y];
  const range = document.createRange();
  for (const child of element.childNodes) {
    if (child.nodeType !== Node.TEXT_NODE || !child.textContent.trim()) continue;
    range.selectNodeContents(child);
    for (const rect of range.getClientRects()) {
      if (rect.left <= x && x < rect.right && rect.top <= y && y < rect.bottom) return null;
    }
  }
  return [element, x, y];
})(__X__, __Y__, __ANY_SITE__)
