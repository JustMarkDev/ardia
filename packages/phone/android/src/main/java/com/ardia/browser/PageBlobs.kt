package com.ardia.browser

import java.io.IOException
import java.io.InputStream
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

class PageBlobs(
    private val onMain: (Runnable) -> Unit,
    private val firstAnswerMillis: Long = FIRST_ANSWER_MILLIS,
    private val chunkIdleMillis: Long = CHUNK_IDLE_MILLIS,
    private val totalMillis: Long = TOTAL_MILLIS,
    private val now: () -> Long = { System.nanoTime() / 1_000_000 },
) {
    private class Frame(val origin: String, val isMain: Boolean, val send: (String) -> Unit)

    private class Named(val name: String, val at: Long)

    private class Pin(val token: String, val frames: Map<Any, Frame>) {
        var released = false
    }

    private sealed interface Piece {
        data class Start(val message: BlobMessage.Start) : Piece

        data class Chunk(val base64: String) : Piece

        data object AllMissing : Piece

        data object Failed : Piece

        data object Cancelled : Piece

        data object Closed : Piece
    }

    private inner class Request(val token: String, val url: String, val origin: String, val asked: Map<Any, Frame>) {
        val pieces = LinkedBlockingQueue<Piece>(QUEUED_PIECES)
        var bound: Any? = null
        var boundSend: ((String) -> Unit)? = null
        val missing: MutableSet<Any> = java.util.Collections.newSetFromMap(java.util.IdentityHashMap())
        var awaiting = -1
        var ended = false
        var terminated = false

        fun finish(piece: Piece) {
            if (terminated) return
            terminated = true
            pieces.offer(piece)
        }

        fun heard(message: BlobMessage.ForRequest, key: Any, send: (String) -> Unit) {
            when (message) {
                is BlobMessage.Missing -> if (bound == null && asked.containsKey(key) && missing.add(key) && missing.size >= asked.size) finish(Piece.AllMissing)
                is BlobMessage.Start -> when {
                    bound == null && !terminated -> {
                        bound = key
                        boundSend = send
                        pieces.offer(Piece.Start(message))
                    }
                    bound !== key -> runCatching { send("${PageMadeDownloads.PREFIX}cancel $token") }
                }
                is BlobMessage.Chunk -> if (bound === key && message.index == awaiting) {
                    awaiting = -1
                    pieces.offer(Piece.Chunk(message.base64))
                }
                is BlobMessage.Fail -> if (bound === key) finish(Piece.Failed)
            }
        }
    }

    private val lock = Any()
    private val frames = LinkedHashMap<Any, Frame>()
    private val names = LinkedHashMap<String, Named>()
    private val requests = HashMap<String, Request>()

    internal val queuedPieces: Int get() = synchronized(lock) { requests.values.sumOf { it.pieces.size } }

    fun heard(text: String?, sourceOrigin: String, isMainFrame: Boolean, key: Any, send: (String) -> Unit): Boolean {
        if (text == null || !text.startsWith(PageMadeDownloads.PREFIX)) return false
        if (text.length - PageMadeDownloads.PREFIX.length > PageMadeDownloads.MAX_MESSAGE_CHARS) return true
        val origin = PageMadeDownloads.webOrigin(sourceOrigin) ?: return true
        val message = PageMadeDownloads.parse(text.substring(PageMadeDownloads.PREFIX.length)) ?: return true
        synchronized(lock) {
            when (message) {
                BlobMessage.Hello -> remember(key, Frame(origin, isMainFrame, send))
                BlobMessage.Bye -> frames.remove(key)
                is BlobMessage.Name -> {
                    heardFrom(key, Frame(origin, isMainFrame, send))
                    val fromItsOrigin = if (PageMadeDownloads.isBlob(message.key)) PageMadeDownloads.blobOrigin(message.key) == origin else isMainFrame
                    if (fromItsOrigin) {
                        names.remove(message.key)
                        names[message.key] = Named(message.name, now())
                        while (names.size > MAX_NAMES) names.remove(names.keys.first())
                    }
                }
                is BlobMessage.ForRequest -> {
                    heardFrom(key, Frame(origin, isMainFrame, send))
                    val request = requests[message.token]
                    when {
                        request != null && request.origin == origin -> request.heard(message, key, send)
                        message is BlobMessage.Start -> runCatching { send("${PageMadeDownloads.PREFIX}cancel ${message.token}") }
                    }
                }
            }
        }
        return true
    }

    private fun remember(key: Any, frame: Frame) {
        frames.remove(key)
        if (frame.isMain) frames.entries.removeAll { it.value.isMain }
        frames[key] = frame
        while (frames.size > MAX_FRAMES) frames.remove(evictable() ?: break)
    }

    private fun heardFrom(key: Any, frame: Frame) {
        val known = frames.remove(key)
        if (known != null) frames[key] = known else remember(key, frame)
    }

    private fun evictable(): Any? {
        val counts = frames.values.groupingBy { it.origin }.eachCount()
        val crowded = counts.filterValues { it > 1 }.maxByOrNull { it.value }?.key
        val candidates = frames.entries.filter { !it.value.isMain }
        return (candidates.firstOrNull { it.value.origin == crowded } ?: candidates.firstOrNull())?.key
    }

    fun announcedName(url: String): String? {
        val key = PageMadeDownloads.nameKey(url) ?: return null
        synchronized(lock) {
            val named = names.remove(key) ?: return null
            return named.name.takeIf { now() - named.at <= NAME_KEEP_MILLIS }
        }
    }

    fun sourceFor(url: String): DownloadSource? {
        val origin = PageMadeDownloads.blobOrigin(url) ?: return null
        val pin = synchronized(lock) {
            val targets = frames.filterValues { it.origin == origin }
            if (targets.isEmpty()) null else Pin(PageMadeDownloads.newToken(), targets)
        } ?: return null
        onMain(Runnable { for (frame in pin.frames.values) runCatching { frame.send("${PageMadeDownloads.PREFIX}keep ${pin.token} $url") } })
        return object : DownloadSource {
            override fun open(call: DownloadCall): DownloadResponse = try {
                this@PageBlobs.open(url, origin, call)
            } finally {
                unpin(pin)
            }

            override fun release() = unpin(pin)
        }
    }

    private fun unpin(pin: Pin) {
        val first = synchronized(lock) { if (pin.released) false else { pin.released = true; true } }
        if (first) onMain(Runnable { for (frame in pin.frames.values) runCatching { frame.send("${PageMadeDownloads.PREFIX}let ${pin.token}") } })
    }

    fun reset() {
        synchronized(lock) {
            frames.clear()
            names.clear()
            for (request in requests.values) {
                request.finish(Piece.Closed)
                if (!request.ended) {
                    request.ended = true
                    WebViewTimerHolds.release()
                }
            }
            requests.clear()
        }
    }

    private fun open(url: String, origin: String, call: DownloadCall): DownloadResponse {
        val token = PageMadeDownloads.newToken()
        WebViewTimerHolds.hold()
        val request = synchronized(lock) {
            val targets = frames.filterValues { it.origin == origin }
            if (targets.isEmpty()) {
                WebViewTimerHolds.release()
                throw DownloadRefused(DownloadFailure.Server)
            }
            Request(token, url, origin, targets).also { requests[token] = it }
        }
        try {
            call.register {
                synchronized(lock) { request.finish(Piece.Cancelled) }
                end(request, "cancel")
            }
            onMain(Runnable { for (frame in request.asked.values) runCatching { frame.send("${PageMadeDownloads.PREFIX}fetch $token $url") } })
            val start = awaitStart(request, call)
            if (start.size > PageMadeDownloads.MAX_BYTES) throw DownloadRefused(DownloadFailure.Unsupported)
            val headers = buildMap<String, List<String>> {
                put("content-length", listOf(start.size.toString()))
                start.mimeType?.let { put("content-type", listOf(it)) }
                start.name?.let { put("content-disposition", listOf(PageMadeDownloads.dispositionFor(it))) }
            }
            return DownloadResponse(200, headers, Body(request, start.size, call)) { end(request, "done") }
        } catch (error: Exception) {
            end(request, "cancel")
            throw error
        }
    }

    private fun awaitStart(request: Request, call: DownloadCall): BlobMessage.Start {
        val deadline = now() + firstAnswerMillis
        while (true) {
            val left = deadline - now()
            val piece = if (left > 0) request.pieces.poll(left, TimeUnit.MILLISECONDS) else null
            when (piece) {
                is Piece.Start -> return piece.message
                Piece.AllMissing -> throw DownloadRefused(DownloadFailure.Server)
                Piece.Cancelled -> throw DownloadCancelled()
                null -> {
                    call.ensureActive()
                    val anyMissing = synchronized(lock) { request.missing.isNotEmpty() }
                    throw DownloadRefused(if (anyMissing) DownloadFailure.Server else DownloadFailure.Network)
                }
                else -> throw DownloadRefused(DownloadFailure.Network)
            }
        }
    }

    private fun end(request: Request, verb: String) {
        val sends = synchronized(lock) {
            if (request.ended) return
            request.ended = true
            requests.remove(request.token)
            val bound = request.bound
            request.asked.filterKeys { it !== bound }.values.map { it.send to "cancel" } +
                listOfNotNull(request.boundSend?.let { it to verb })
        }
        WebViewTimerHolds.release()
        onMain(Runnable { for ((send, said) in sends) runCatching { send("${PageMadeDownloads.PREFIX}$said ${request.token}") } })
    }

    private inner class Body(private val request: Request, private val size: Long, private val call: DownloadCall) : InputStream() {
        private val deadline = now() + totalMillis
        private var received = 0L
        private var nextIndex = 0
        private var current = ByteArray(0)
        private var position = 0

        override fun read(): Int {
            val one = ByteArray(1)
            return if (read(one, 0, 1) < 0) -1 else one[0].toInt() and 0xff
        }

        override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
            if (length == 0) return 0
            if (position >= current.size) {
                if (received >= size) return -1
                fill()
            }
            val count = minOf(length, current.size - position)
            System.arraycopy(current, position, buffer, offset, count)
            position += count
            return count
        }

        private fun fill() {
            call.ensureActive()
            if (now() > deadline) throw IOException("the page took too long")
            val index = nextIndex++
            val send = synchronized(lock) {
                if (request.ended) throw IOException("the request ended")
                request.awaiting = index
                request.boundSend
            } ?: throw IOException("no frame")
            onMain(Runnable { runCatching { send("${PageMadeDownloads.PREFIX}next ${request.token} $index") } })
            val wait = minOf(chunkIdleMillis, (deadline - now()).coerceAtLeast(1))
            when (val piece = request.pieces.poll(wait, TimeUnit.MILLISECONDS)) {
                is Piece.Chunk -> {
                    val bytes = PageMadeDownloads.decodeChunk(piece.base64) ?: throw IOException("a malformed chunk")
                    if (received + bytes.size > size) throw IOException("more bytes than the page declared")
                    received += bytes.size
                    current = bytes
                    position = 0
                }
                Piece.Cancelled -> throw DownloadCancelled()
                null -> {
                    call.ensureActive()
                    throw IOException("the page stopped answering")
                }
                else -> throw IOException("the page could not read the file")
            }
        }
    }

    companion object {
        const val FIRST_ANSWER_MILLIS = 5_000L
        const val CHUNK_IDLE_MILLIS = 15_000L
        const val TOTAL_MILLIS = 10 * 60_000L
        const val NAME_KEEP_MILLIS = 30_000L
        private const val MAX_FRAMES = 128
        private const val MAX_NAMES = 16
        private const val QUEUED_PIECES = 4
        private const val KEEP_AFTER_REVOKE_MILLIS = 60_000
        private const val KEPT_AFTER_REVOKE_BYTES = 64L * 1024 * 1024
        private const val KEPT_AFTER_REVOKE_COUNT = 16
        private const val MOST_PINNED = 16
        private const val SENDING_IDLE_MILLIS = 60_000

        val script: String = """
(() => {
  if (window.__ardiaBlobs || typeof ardiaPage === "undefined") return;
  Object.defineProperty(window, "__ardiaBlobs", { value: true });
  const bridge = ardiaPage;
  const prefix = "${PageMadeDownloads.PREFIX}";
  const chunkBytes = ${PageMadeDownloads.CHUNK_BYTES};
  const edge = ${PageMadeDownloads.DATA_KEY_EDGE};
  const keepAfterRevoke = $KEEP_AFTER_REVOKE_MILLIS;
  const keptBytesCap = $KEPT_AFTER_REVOKE_BYTES;
  const keptCountCap = $KEPT_AFTER_REVOKE_COUNT;
  const pinCap = $MOST_PINNED;
  const sendingIdle = $SENDING_IDLE_MILLIS;
  const nameChars = ${PageMadeDownloads.MAX_NAME_CHARS};
  const nameEncoded = ${PageMadeDownloads.MAX_NAME_FIELD_CHARS};
  const made = new Map();
  const kept = [];
  const pins = new Map();
  let keptBytes = 0;
  const named = new Map();
  const sending = new Map();
  let sweeping = 0;
  const say = (text) => { try { bridge.postMessage(prefix + text); } catch (error) {} };
  const create = URL.createObjectURL;
  const revoke = URL.revokeObjectURL;
  const unkeep = (entry) => {
    const at = kept.indexOf(entry);
    if (at >= 0) { kept.splice(at, 1); keptBytes -= entry.size; }
    if (entry.timer) clearTimeout(entry.timer);
    entry.timer = 0;
  };
  const forget = (key, entry) => {
    unkeep(entry);
    entry.blob = null;
    if (made.get(key) === entry) made.delete(key);
  };
  const expire = (key) => { const entry = made.get(key); if (entry && entry.revoked && !entry.pins) forget(key, entry); };
  const retire = (entry) => {
    kept.push(entry);
    keptBytes += entry.size;
    while (kept.length > 1 && (keptBytes > keptBytesCap || kept.length > keptCountCap)) forget(kept[0].key, kept[0]);
    entry.timer = setTimeout(() => expire(entry.key), keepAfterRevoke);
  };
  const pin = (token, url) => {
    const entry = made.get(url);
    if (!token || !entry || !entry.blob || pins.has(token) || pins.size >= pinCap) return;
    pins.set(token, entry);
    entry.pins++;
    if (entry.revoked) unkeep(entry);
  };
  const unpin = (token) => {
    const entry = pins.get(token);
    if (!entry) return;
    pins.delete(token);
    if (--entry.pins === 0 && entry.revoked && made.get(entry.key) === entry) retire(entry);
  };
  const encodedLength = (text) => { try { return encodeURIComponent(text).length; } catch (error) { return -1; } };
  const fit = (raw) => {
    const whole = String(raw || "");
    if (whole.length <= nameChars && encodedLength(whole) >= 0 && encodedLength(whole) <= nameEncoded) return whole;
    const dot = whole.lastIndexOf(".");
    let extension = dot > 0 && whole.length - dot <= 11 ? whole.slice(dot) : "";
    if (encodedLength(extension) < 0) extension = "";
    let stem = "";
    let stemEncoded = 0;
    const room = nameEncoded - encodedLength(extension);
    for (const point of whole.slice(0, whole.length - extension.length)) {
      const size = encodedLength(point);
      if (size < 0) continue;
      if (stem.length + point.length + extension.length > nameChars || stemEncoded + size > room) break;
      stem += point;
      stemEncoded += size;
    }
    return stem + extension;
  };
  URL.createObjectURL = function createObjectURL(object) {
    const url = create.call(URL, object);
    try {
      if (object instanceof Blob) {
        made.set(url, { key: url, blob: object, size: object.size, revoked: false, pins: 0 });
        if (made.size > 256) for (const [key, entry] of made) { if (made.size <= 256) break; if (entry.revoked && !entry.pins) forget(key, entry); }
      }
    } catch (error) {}
    return url;
  };
  URL.revokeObjectURL = function revokeObjectURL(url) {
    try {
      const key = String(url);
      const entry = made.get(key);
      if (entry && !entry.revoked) {
        entry.revoked = true;
        if (!entry.pins) retire(entry);
      }
    } catch (error) {}
    return revoke.call(URL, url);
  };
  const note = (anchor) => {
    try {
      if (!(anchor instanceof HTMLAnchorElement)) return;
      const name = anchor.getAttribute("download");
      const href = anchor.href;
      if (!name || typeof href !== "string") return;
      let key = null;
      if (href.startsWith("blob:")) { key = href; named.set(href, name); if (named.size > 32) named.delete(named.keys().next().value); }
      else if (href.startsWith("data:")) key = href.length + ":" + href.slice(0, edge) + ":" + href.slice(-edge);
      if (key) say("name " + encodeURIComponent(key) + " " + encodeURIComponent(fit(name)));
    } catch (error) {}
  };
  const click = HTMLAnchorElement.prototype.click;
  HTMLAnchorElement.prototype.click = function () { note(this); return click.apply(this, arguments); };
  const dispatch = EventTarget.prototype.dispatchEvent;
  EventTarget.prototype.dispatchEvent = function (event) {
    try { if (this instanceof HTMLAnchorElement && event instanceof MouseEvent && event.type === "click") note(this); } catch (error) {}
    return dispatch.apply(this, arguments);
  };
  addEventListener("click", (event) => {
    try {
      const path = typeof event.composedPath === "function" ? event.composedPath() : [];
      for (const node of path) if (node instanceof HTMLAnchorElement) { note(node); break; }
    } catch (error) {}
  }, true);
  const sweep = () => {
    sweeping = 0;
    const now = Date.now();
    for (const [token, entry] of sending) if (now - entry.at > sendingIdle) sending.delete(token);
    if (sending.size) sweeping = setTimeout(sweep, sendingIdle);
  };
  const hold = (token, blob) => {
    sending.set(token, { blob, at: Date.now() });
    if (!sweeping) sweeping = setTimeout(sweep, sendingIdle);
  };
  const answer = async (token, url) => {
    let blob = null;
    const entry = made.get(url);
    if (entry && entry.blob) blob = entry.blob;
    else {
      try {
        const response = await fetch(url);
        if (response.ok) blob = await response.blob();
      } catch (error) {}
    }
    if (!blob) { say("missing " + token); return; }
    hold(token, blob);
    const name = fit((typeof File !== "undefined" && blob instanceof File && blob.name) || named.get(url) || "");
    const type = String(blob.type || "").split(";")[0].trim().slice(0, 255);
    say("start " + token + " " + blob.size + " " + encodeURIComponent(type) + " " + encodeURIComponent(name));
  };
  const send = (token, index) => {
    const entry = sending.get(token);
    if (!entry || !(index >= 0)) { say("fail " + token); return; }
    entry.at = Date.now();
    const reader = new FileReader();
    reader.onload = () => {
      const text = String(reader.result);
      say("chunk " + token + " " + index + " " + text.slice(text.indexOf(",") + 1));
    };
    reader.onerror = () => { sending.delete(token); say("fail " + token); };
    reader.readAsDataURL(entry.blob.slice(index * chunkBytes, (index + 1) * chunkBytes));
  };
  bridge.addEventListener("message", (event) => {
    const data = typeof event.data === "string" ? event.data : "";
    if (!data.startsWith(prefix)) return;
    const parts = data.slice(prefix.length).split(" ");
    const verb = parts[0];
    const token = parts[1];
    if (verb === "fetch") answer(token, parts.slice(2).join(" "));
    else if (verb === "keep") pin(token, parts.slice(2).join(" "));
    else if (verb === "let") unpin(token);
    else if (verb === "next") send(token, Number(parts[2]));
    else if (verb === "done" || verb === "cancel") sending.delete(token);
  });
  addEventListener("pagehide", () => {
    for (const token of sending.keys()) say("fail " + token);
    sending.clear();
    for (const entry of new Set(pins.values())) { entry.pins = 0; if (entry.revoked && made.get(entry.key) === entry) retire(entry); }
    pins.clear();
    say("bye");
  });
  addEventListener("pageshow", (event) => { if (event.persisted) say("hello"); });
  say("hello");
})();
""".trim()
    }
}
