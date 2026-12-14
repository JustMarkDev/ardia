package com.ardia.android.browse

data class ZapNode(val tag: String, val id: String = "", val classes: List<String> = emptyList(), val nth: Int = 1)

object ZapSelector {
    const val LONGEST = 512
    private const val MOST_SEGMENTS = 4
    private const val MOST_CLASSES = 2
    private const val LONGEST_NAME = 64
    private val refused = setOf('{', '}', ';', '<', '>', '\\', '`', '@')
    private val ident = Regex("-?[A-Za-z_][A-Za-z0-9_-]*")
    private val tagName = Regex("[a-z][a-z0-9-]*")
    private val outerTags = setOf("html", "body", "head")

    fun isIdent(name: String): Boolean = name.length <= LONGEST_NAME && ident.matches(name) && !name.startsWith("--")

    fun segment(node: ZapNode): String? {
        val tag = node.tag.lowercase().takeIf { tagName.matches(it) && it !in outerTags } ?: return null
        if (isIdent(node.id)) return "#${node.id}"
        val classes = node.classes.filter(::isIdent).distinct().take(MOST_CLASSES)
        if (classes.isNotEmpty()) return tag + classes.joinToString("") { ".$it" }
        return if (node.nth > 1) "$tag:nth-of-type(${node.nth})" else tag
    }

    fun usable(chain: List<ZapNode>): List<ZapNode> = chain.takeWhile { segment(it) != null }

    fun build(chain: List<ZapNode>, depth: Int): String? {
        val nodes = usable(chain)
        if (depth !in nodes.indices) return null
        val parts = ArrayList<String>()
        for (node in nodes.drop(depth)) {
            val part = segment(node) ?: break
            parts.add(0, part)
            if (part.startsWith("#") || parts.size >= MOST_SEGMENTS) break
        }
        while (parts.isNotEmpty()) {
            val selector = parts.joinToString(" ")
            if (isClean(selector)) return selector
            parts.removeAt(0)
        }
        return null
    }

    fun isClean(selector: String): Boolean {
        val trimmed = selector.trim(' ', '\t', '\n', '\u000c', '\r')
        if (trimmed.isEmpty() || trimmed != selector) return false
        if (trimmed.toByteArray(Charsets.UTF_8).size > LONGEST) return false
        if (!trimmed.all { it == ' ' || it.code in 0x21..0x7e }) return false
        if (trimmed.any { it in refused } || "/*" in trimmed || "*/" in trimmed) return false
        return balanced(trimmed)
    }

    private fun balanced(selector: String): Boolean {
        val open = ArrayDeque<Char>()
        var quote: Char? = null
        for (c in selector) {
            when {
                quote != null -> if (c == quote) quote = null
                c == '"' || c == '\'' -> quote = c
                c == '(' || c == '[' -> open.addLast(c)
                c == ')' -> if (open.removeLastOrNull() != '(') return false
                c == ']' -> if (open.removeLastOrNull() != '[') return false
            }
        }
        return quote == null && open.isEmpty()
    }
}

class ZapSession(val host: String) {
    var chain: List<ZapNode> = emptyList()
        private set
    var depth: Int = 0
        private set
    private val hidden = ArrayDeque<String>()

    val selector: String? get() = ZapSelector.build(chain, depth)
    val canWider: Boolean get() = ZapSelector.build(chain, depth + 1) != null
    val canNarrower: Boolean get() = depth > 0 && ZapSelector.build(chain, depth - 1) != null
    val canUndo: Boolean get() = hidden.isNotEmpty()
    val hiddenCount: Int get() = hidden.size

    fun pick(nodes: List<ZapNode>): String? {
        chain = ZapSelector.usable(nodes)
        depth = 0
        return selector
    }

    fun wider(): String? {
        if (canWider) depth++
        return selector
    }

    fun narrower(): String? {
        if (canNarrower) depth--
        return selector
    }

    fun hid(selector: String) {
        hidden.addLast(selector)
        chain = emptyList()
        depth = 0
    }

    fun undo(): String? = hidden.removeLastOrNull()
}

object ZapScripts {
    const val STYLE_ID = "ardia-hidden-elements"
    const val MARKER = "__ardiaZap"
    const val HIDDEN_ATTRIBUTE = "data-ardia-hidden"

    fun jsString(value: String): String = buildString {
        append('"')
        for (c in value) {
            when {
                c == '"' -> append("\\\"")
                c == '\\' -> append("\\\\")
                c == '\n' -> append("\\n")
                c == '\r' -> append("\\r")
                c.code < 0x20 || c == ' ' || c == ' ' || c == '<' -> append("\\u%04x".format(c.code))
                else -> append(c)
            }
        }
        append('"')
    }

    fun jsArray(values: List<String>): String = values.joinToString(",", "[", "]", transform = ::jsString)

    fun hide(selectors: List<String>): String = """
(function (selectors) {
  var root = document.documentElement;
  if (!root) return 0;
  var valid = selectors.filter(function (s) { try { document.querySelector(s); return true; } catch (e) { return false; } });
  var marked = document.querySelectorAll("[$HIDDEN_ATTRIBUTE]");
  for (var i = 0; i < marked.length; i++) { marked[i].style.removeProperty("display"); marked[i].removeAttribute("$HIDDEN_ATTRIBUTE"); }
  var style = document.getElementById("$STYLE_ID");
  if (!valid.length) { if (style) style.remove(); window.__ardiaHiddenSelectors = []; return 0; }
  if (!style) { style = document.createElement("style"); style.id = "$STYLE_ID"; (document.head || root).appendChild(style); }
  style.textContent = valid.map(function (s) { return s + "{display:none!important}"; }).join("\n");
  var applied = false;
  try { applied = !!(style.sheet && style.sheet.cssRules && style.sheet.cssRules.length === valid.length); } catch (e) { applied = false; }
  window.__ardiaHiddenSelectors = valid;
  var inline = function () {
    var list = window.__ardiaHiddenSelectors || [];
    for (var j = 0; j < list.length; j++) {
      var found = document.querySelectorAll(list[j]);
      for (var k = 0; k < found.length; k++) { found[k].style.setProperty("display", "none", "important"); found[k].setAttribute("$HIDDEN_ATTRIBUTE", ""); }
    }
  };
  if (!applied) {
    inline();
    if (!window.__ardiaHiddenWatch) { window.__ardiaHiddenWatch = new MutationObserver(inline); window.__ardiaHiddenWatch.observe(root, { childList: true, subtree: true }); }
  }
  return valid.length;
})(${jsArray(selectors)})
""".trim()

    val picker: String = """
(function () {
  if (window.$MARKER) { window.$MARKER.start(); return true; }
  var active = false, serial = 0, chain = null, outlined = [];
  var chainOf = function (el) {
    var out = [];
    for (var node = el; node && node.nodeType === 1 && node !== document.documentElement && out.length < 16; node = node.parentElement) {
      var nth = 1;
      for (var s = node.previousElementSibling; s; s = s.previousElementSibling) if (s.tagName === node.tagName) nth++;
      out.push({ tag: node.tagName.toLowerCase(), id: node.id || "", classes: Array.prototype.slice.call(node.classList, 0, 8), nth: nth });
    }
    return out;
  };
  var unmark = function () {
    for (var i = 0; i < outlined.length; i++) { var o = outlined[i]; o.el.style.outline = o.outline; o.el.style.outlineOffset = o.offset; o.el.style.boxShadow = o.shadow; }
    outlined = [];
  };
  var stop = function (e) { if (!active) return; e.preventDefault(); e.stopPropagation(); if (e.stopImmediatePropagation) e.stopImmediatePropagation(); };
  var tap = function (e) { if (!active) return; stop(e); var target = e.target && e.target.nodeType === 1 ? e.target : e.target && e.target.parentElement; if (!target) return; chain = chainOf(target); serial++; };
  window.addEventListener("click", tap, true);
  window.addEventListener("submit", stop, true);
  window.$MARKER = {
    start: function () { active = true; chain = null; },
    stop: function () { active = false; chain = null; unmark(); },
    poll: function () { return { serial: serial, chain: chain }; },
    mark: function (selector) {
      unmark();
      var found;
      try { found = document.querySelectorAll(selector); } catch (e) { return 0; }
      for (var i = 0; i < found.length && i < 64; i++) {
        var el = found[i];
        outlined.push({ el: el, outline: el.style.outline, offset: el.style.outlineOffset, shadow: el.style.boxShadow });
        el.style.outline = "3px solid #ff2d55";
        el.style.outlineOffset = "-3px";
        el.style.boxShadow = "inset 0 0 0 5px rgba(255,255,255,0.9)";
      }
      return found.length;
    },
  };
  window.$MARKER.start();
  return true;
})()
""".trim()

    const val POLL = "window.$MARKER ? window.$MARKER.poll() : null"
    const val STOP = "window.$MARKER && window.$MARKER.stop()"

    fun mark(selector: String?): String = "window.$MARKER ? window.$MARKER.mark(${jsString(selector.orEmpty())}) : 0"
}
