(() => {
  if (window.__ardia) return;
  const isTop = window === window.top;
  const frame = Math.random().toString(36).slice(2);
  const post = (kind, data) => {
    try {
      window.webkit.messageHandlers.ardia.postMessage({ kind, data: data === undefined ? null : data, frame });
    } catch (e) {}
  };
  let muted = false;
  const mutedByUs = new WeakSet();
  const mediaEvents = ["play", "playing", "pause", "ended", "volumechange", "emptied", "loadedmetadata", "loadeddata", "seeked", "ratechange"];
  const detached = new Set();
  const listened = new WeakSet();
  const heard = new WeakSet();
  let lastMedia = null;
  let lastHeard = null;
  let lastPipVideo = null;
  let pageActions = [];
  let pagePosition = null;
  const handlers = Object.create(null);
  const allMedia = () => {
    const list = Array.from(document.querySelectorAll("video, audio"));
    for (const m of detached) if (!list.includes(m)) list.push(m);
    return list;
  };
  const playing = (m) => !m.paused && !m.ended;
  const audible = (m) => playing(m) && !m.muted && m.volume > 0;
  const hasAudibleAudio = (list) => list.some((el) => el.tagName === "AUDIO" && audible(el));
  const autoPipVideo = (videos, list) => {
    const known = lastPipVideo && videos.includes(lastPipVideo) ? lastPipVideo : null;
    if (known && audible(known)) return known;
    const direct = videos.find(audible);
    if (direct) return direct;
    if (!hasAudibleAudio(list)) return null;
    if (known && !known.ended) return playing(known) ? known : null;
    const activeVideos = videos.filter(playing);
    return activeVideos.length === 1 ? activeVideos[0] : null;
  };
  const applyMute = (m) => {
    if (muted && !m.muted) {
      m.muted = true;
      mutedByUs.add(m);
    }
  };
  const active = (list) => {
    const present = (m) => (m && list.includes(m) ? m : null);
    return list.find((m) => heard.has(m) && playing(m)) || present(lastHeard) || list.find(playing) || present(lastMedia);
  };
  const sessionState = () => (navigator.mediaSession ? navigator.mediaSession.playbackState : "none");
  const advancePosition = (state) => {
    const playingNow = state === "playing";
    if (playingNow === pagePosition.playing) return;
    const now = Date.now();
    if (pagePosition.playing) pagePosition.position += ((now - pagePosition.at) / 1000) * pagePosition.playbackRate;
    pagePosition.at = now;
    pagePosition.playing = playingNow;
  };
  const positionOf = (m, state) => {
    if (!pagePosition) return isFinite(m.currentTime) ? m.currentTime : 0;
    advancePosition(state);
    const { position, duration, playbackRate, at, playing } = pagePosition;
    const now = position + (playing ? ((Date.now() - at) / 1000) * playbackRate : 0);
    return Math.max(0, duration > 0 ? Math.min(now, duration) : now);
  };
  const movePagePosition = (m, state, to) => {
    if (!pagePosition) return;
    positionOf(m, state);
    pagePosition.position = Math.max(0, pagePosition.duration > 0 ? Math.min(to, pagePosition.duration) : to);
    pagePosition.at = Date.now();
  };
  const ARTWORK_URL_MAX_LENGTH = 2048;
  const isFetchableArt = (src) => typeof src === "string" && src.length <= ARTWORK_URL_MAX_LENGTH && /^https?:/i.test(src);
  const isSizeGap = (c) => c === " " || c === "\t" || c === "\n" || c === "\r" || c === "\f";
  const largestSide = (sizes) => {
    const text = typeof sizes === "string" ? sizes : "";
    let best = 0;
    let side = 0;
    let leading = true;
    for (let i = 0; i < text.length; i++) {
      const c = text[i];
      if (isSizeGap(c)) {
        side = 0;
        leading = true;
      } else if (leading && c >= "0" && c <= "9") {
        side = side > 100000 ? side : side * 10 + +c;
        if (side > best) best = side;
      } else {
        leading = false;
      }
    }
    return best;
  };
  const isBlank = (text) => {
    for (let i = 0; i < text.length; i++) if (text[i] > " ") return false;
    return true;
  };
  const posterOf = (m) => {
    if (m.tagName !== "VIDEO" || !isFetchableArt(m.poster)) return null;
    const named = typeof m.getAttribute === "function" ? m.getAttribute("poster") : null;
    return typeof named === "string" && isBlank(named) ? null : m.poster;
  };
  const rankedArt = (artwork) => Array.from(artwork).filter(Boolean).sort((a, b) => largestSide(b.sizes) - largestSide(a.sizes)).map((a) => a.src);
  const volumeOf = (m) => {
    if (m.muted && !mutedByUs.has(m)) return 0;
    const level = m.volume;
    return typeof level === "number" && isFinite(level) && level >= 0 && level <= 1 ? ((level * 100 + 0.5) | 0) / 100 : null;
  };
  const setVolume = (m, level) => {
    if (!m || typeof level !== "number" || !isFinite(level) || level < 0 || level > 1) return;
    m.volume = level;
    if (level > 0 && m.muted && !mutedByUs.has(m)) m.muted = false;
  };
  let queued = false;
  const report = () => {
    queued = false;
    const list = allMedia();
    const m = active(list);
    const session = navigator.mediaSession;
    const fromSession = sessionState();
    if (!m || (m.paused && !m.currentTime && fromSession === "none")) {
      post("nowPlaying", null);
    } else {
      const meta = session && session.metadata;
      const poster = posterOf(m);
      const named = meta && meta.artwork && meta.artwork.length ? rankedArt(meta.artwork) : [];
      const art = named.find(isFetchableArt) || poster || (named.length ? named[0] : null);
      const state = fromSession !== "none" ? fromSession : playing(m) ? "playing" : "paused";
      const duration = pagePosition && pagePosition.duration > 0 ? pagePosition.duration : m.duration;
      post("nowPlaying", {
        title: (meta && meta.title) || document.title || "",
        artist: (meta && meta.artist) || "",
        album: (meta && meta.album) || "",
        artwork: art,
        playbackState: state,
        position: positionOf(m, state),
        duration: isFinite(duration) ? duration : null,
        playbackRate: pagePosition ? pagePosition.playbackRate : m.playbackRate || 1,
        timestamp: Date.now(),
        hasVideo: m.tagName === "VIDEO" && m.videoWidth > 0,
        actions: pageActions,
        controllable: fromSession !== "none" || !(m.duration > 0 && m.duration <= 5),
        loop: !pagePosition && m.loop,
        volume: volumeOf(m),
      });
    }
    const videos = list.filter((el) => el.tagName === "VIDEO");
    post("media", {
      playing: list.some(audible),
      hasVideo: Boolean(autoPipVideo(videos, list)),
      muted,
    });
  };
  const schedule = () => {
    if (queued) return;
    queued = true;
    setTimeout(report, 100);
  };
  const listen = (m) => {
    if (listened.has(m)) return;
    listened.add(m);
    for (const type of mediaEvents) m.addEventListener(type, onMedia);
  };
  const track = (m) => {
    listen(m);
    if (detached.has(m)) return;
    if (detached.size >= 8) for (const old of detached) if (!playing(old)) {
      detached.delete(old);
      break;
    }
    detached.add(m);
  };
  const onMedia = (e) => {
    const m = e.target;
    if (!(m instanceof HTMLMediaElement)) return;
    if (!m.isConnected) track(m);
    lastMedia = m;
    if (e.type === "play" || e.type === "playing") {
      applyMute(m);
      listen(m);
    }
    if (e.type === "volumechange") applyMute(m);
    if (audible(m)) {
      heard.add(m);
      lastHeard = m;
    }
    schedule();
  };
  for (const type of mediaEvents) document.addEventListener(type, onMedia, true);
  document.addEventListener(
    "ardia:media-element",
    (e) => {
      const m = e.relatedTarget;
      if (!(m instanceof HTMLMediaElement)) return;
      track(m);
      schedule();
    },
    true,
  );
  const mediaFaultSites = ["netflix.com","disneyplus.com","max.com","hbomax.com","primevideo.com","hulu.com","hulu.jp","tv.apple.com","music.apple.com","open.spotify.com","peacocktv.com","paramountplus.com","crunchyroll.com","hotstar.com","jiohotstar.com","v.qq.com","audible.com","audible.co.uk","audible.ca","audible.com.au","audible.de","audible.fr","audible.it","audible.es","audible.co.jp","audible.in","audible.com.br","canalplus.com","mycanal.fr","tv.youtube.com","osnplus.com","anghami.com","unext.jp"];
  if (location.protocol === "https:" && mediaFaultSites.some((site) => location.hostname === site || location.hostname.endsWith("." + site))) {
    let faultsRelayed = 0;
    document.addEventListener(
      "ardia:media-fault",
      (e) => {
        if (typeof e.detail !== "string" || e.detail.length > 64 || ++faultsRelayed > 200) return;
        post("mediaFault", { reason: e.detail });
      },
      true,
    );
  }
  const knownActions = ["play", "pause", "stop", "seekbackward", "seekforward", "seekto", "previoustrack", "nexttrack", "skipad", "enterpictureinpicture", "togglemicrophone", "togglecamera", "hangup"];
  document.addEventListener(
    "ardia:media-session",
    (e) => {
      let data = null;
      try {
        data = typeof e.detail === "string" ? JSON.parse(e.detail) : null;
      } catch (error) {}
      if (!data || typeof data !== "object") return;
      pageActions = Array.isArray(data.actions) ? knownActions.filter((a) => data.actions.includes(a)) : [];
      const p = data.position;
      const finite = (n) => typeof n === "number" && isFinite(n);
      if (!p || !finite(p.position) || !finite(p.duration)) pagePosition = null;
      else {
        const sample = finite(p.id) ? p.id : null;
        if (!pagePosition || sample === null || pagePosition.sample !== sample)
          pagePosition = {
            position: Math.max(0, p.position),
            duration: p.duration,
            playbackRate: finite(p.playbackRate) && p.playbackRate ? p.playbackRate : 1,
            at: finite(p.at) ? p.at : Date.now(),
            sample,
            playing: p.playing === true,
          };
      }
      schedule();
    },
    true,
  );
  if (isTop)
    document.addEventListener(
      "ardia:app-badge",
      (e) => {
        let data = null;
        try {
          data = typeof e.detail === "string" ? JSON.parse(e.detail) : null;
        } catch (error) {}
        if (data && typeof data === "object") post("appBadge", data);
      },
      true,
    );
  let pipVideo = null;
  let pipEnded = false;
  let pipEndedPending = false;
  let pipSrc = "";
  const srcOf = (v) => (v && (v.currentSrc || v.src)) || "";
  const inPip = (v) =>
    !!v &&
    (document.pictureInPictureElement === v ||
      (typeof v.webkitPresentationMode === "string" && v.webkitPresentationMode === "picture-in-picture"));
  const pip = (video, on) => {
    if (on ? pipVideo === video : pipVideo !== video) return;
    pipVideo = on ? video : null;
    if (on) {
      lastPipVideo = video;
      pipEnded = false;
      pipEndedPending = false;
      pipSrc = srcOf(video);
      post("pip", { active: true });
      return;
    }
    const nextSrc = srcOf(video);
    const srcChanged = !!(pipSrc && nextSrc && nextSrc !== pipSrc);
    const ended = pipEnded || srcChanged || !!(video && (video.ended || !video.isConnected || video.readyState === 0));
    pipEnded = false;
    pipEndedPending = ended;
    pipSrc = "";
    post("pip", { active: false, ended });
    if (ended) schedule();
  };
  document.addEventListener("enterpictureinpicture", (e) => e.isTrusted && pip(e.target, true), true);
  document.addEventListener("leavepictureinpicture", (e) => e.isTrusted && pip(e.target, false), true);
  document.addEventListener("ended", (e) => e.isTrusted && e.target === pipVideo && (pipEnded = true), true);
  document.addEventListener("emptied", (e) => e.isTrusted && e.target === pipVideo && (pipEnded = true), true);
  document.addEventListener(
    "playing",
    (e) => {
      if (!e.isTrusted || e.target !== pipVideo) return;
      if (!inPip(e.target)) return;
      pipEnded = false;
      pipSrc = srcOf(e.target);
    },
    true,
  );
  document.addEventListener(
    "webkitpresentationmodechanged",
    (e) => e.isTrusted && e.target instanceof HTMLVideoElement && pip(e.target, e.target.webkitPresentationMode === "picture-in-picture"),
    true,
  );
  addEventListener("pagehide", (e) => {
    if (!e.isTrusted) return;
    lastPipVideo = null;
    if (pipVideo || pipEndedPending) {
      pipVideo = null;
      pipEnded = false;
      pipEndedPending = false;
      pipSrc = "";
      post("pip", { active: false, unloaded: true });
    }
    if (isTop) return;
    post("media", { playing: false, muted });
    post("nowPlaying", null);
  });
  addEventListener("pageshow", (e) => e.isTrusted && e.persisted && schedule());

  let hovered = "";
  document.addEventListener(
    "mouseover",
    (e) => {
      const link = e.target && e.target.closest ? e.target.closest("a[href]") : null;
      const href = link ? link.href : "";
      if (href === hovered) return;
      hovered = href;
      post("status", { text: href.slice(0, 8192), y: e.clientY, height: innerHeight });
    },
    true,
  );
  document.addEventListener("mouseleave", () => hovered && post("status", { text: (hovered = "") }), true);

  let sentIcons = "";
  const sendIcons = () => {
    if (!isTop) return;
    const links = Array.from(document.querySelectorAll('link[rel~="icon"], link[rel="shortcut icon"], link[rel~="apple-touch-icon"]'));
    const urls = links.map((l) => l.href).filter((h) => /^(https?|data):/.test(h)).slice(0, 32);
    if (!urls.length && /^https?:$/.test(location.protocol)) urls.push(location.origin + "/favicon.ico");
    const key = urls.join("\n");
    if (!urls.length || key === sentIcons) return;
    const changed = !!sentIcons;
    sentIcons = key;
    post("icons", { urls, changed });
  };
  let iconsQueued = false;
  const queueIcons = () => {
    if (iconsQueued) return;
    iconsQueued = true;
    setTimeout(() => {
      iconsQueued = false;
      sendIcons();
    }, 0);
  };
  const touchesIcon = (records) => {
    for (const r of records) {
      if (r.type === "attributes") {
        if (r.target.nodeName === "LINK") return true;
        continue;
      }
      for (const n of r.addedNodes) if (n.nodeName === "LINK") return true;
      for (const n of r.removedNodes) if (n.nodeName === "LINK") return true;
    }
    return false;
  };
  const watchIcons = () => {
    sendIcons();
    if (!isTop || !document.head) return;
    new MutationObserver((records) => touchesIcon(records) && queueIcons()).observe(document.head, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["href", "rel"],
    });
  };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", watchIcons, { once: true });
  else watchIcons();
  addEventListener("load", sendIcons, { once: true });
  addEventListener("pageshow", (e) => {
    if (!e.persisted) return;
    sentIcons = "";
    sendIcons();
  });

  if (isTop) try {
    const apply = Reflect.apply;
    const { addEventListener: listen, removeEventListener: unlisten } = EventTarget.prototype;
    const raf = window.requestAnimationFrame;
    const send = post;
    const guard = (fn) =>
      function () {
        try {
          return apply(fn, this, arguments);
        } catch (e) {}
      };
    const onReady = (fn) =>
      document.readyState === "loading" ? document.addEventListener("DOMContentLoaded", fn, { once: true }) : fn();
    ARDIA_CSS_COLOR_PARSE
    const hex = (c) => "#" + [c.r, c.g, c.b].map((n) => Math.round(n).toString(16).padStart(2, "0")).join("").toUpperCase();
    const normalize = (value) => {
      const probe = document.createElement("span");
      probe.style.color = value;
      if (!probe.style.color) return null;
      document.documentElement.appendChild(probe);
      const c = parse(getComputedStyle(probe).color);
      probe.remove();
      return c && c.a > 0 ? hex(c) : null;
    };
    const setTimer = window.setTimeout;
    const clearTimer = window.clearTimeout;
    const NativeMutationObserver = window.MutationObserver;
    const after = (fn, ms) => apply(setTimer, window, [fn, ms]);
    const nextFrame = (fn) => apply(raf, window, [fn]);
    let metaMedia = [];
    let metaMediaKey = "";
    const watchMetaMedia = (queries, onChange) => {
      const key = queries.join("\n");
      if (key === metaMediaKey) return;
      metaMediaKey = key;
      for (const q of metaMedia) apply(unlisten, q, ["change", onChange]);
      metaMedia = queries.map((media) => matchMedia(media));
      for (const q of metaMedia) apply(listen, q, ["change", onChange]);
    };
    const metaColor = (onMediaChange) => {
      const queries = [];
      let color = null;
      for (const m of document.querySelectorAll('meta[name="theme-color"]')) {
        const media = m.getAttribute("media");
        if (media && !queries.includes(media)) queries.push(media);
        if (!color && (!media || matchMedia(media).matches)) color = normalize(m.getAttribute("content") || "");
      }
      watchMetaMedia(queries, onMediaChange);
      return color;
    };
    const backgroundOf = (el) => el && parse(getComputedStyle(el).backgroundColor);
    const pageBackground = () => {
      for (const el of [document.body, document.documentElement]) {
        const c = backgroundOf(el);
        if (c && c.a > 0) return c;
      }
      const dark = /dark/.test(getComputedStyle(document.documentElement).colorScheme) && matchMedia("(prefers-color-scheme: dark)").matches;
      return dark ? { r: 18, g: 18, b: 18, a: 1 } : { r: 255, g: 255, b: 255, a: 1 };
    };
    const blend = (c, under) =>
      c.a >= 1 ? c : { r: c.r * c.a + under.r * (1 - c.a), g: c.g * c.a + under.g * (1 - c.a), b: c.b * c.a + under.b * (1 - c.a), a: 1 };
    const headerColor = (page) => {
      const scrolled = window.scrollY > 4;
      for (const x of [innerWidth / 2, innerWidth * 0.2, innerWidth * 0.8]) {
        let pinned = false;
        let color = null;
        for (let el = document.elementFromPoint(x, 1); el && el !== document.body && el !== document.documentElement; el = el.parentElement) {
          const cs = getComputedStyle(el);
          if (cs.position === "fixed" || cs.position === "sticky") pinned = true;
          if (!color) {
            const c = parse(cs.backgroundColor);
            if (c && c.a >= 0.5) color = c;
          }
          if (color && pinned) break;
        }
        if (color && (pinned || !scrolled)) return blend(color, page);
      }
      return null;
    };
    const fromHex = (value) => {
      const n = parseInt(value.slice(1, 7), 16);
      return { r: (n >> 16) & 255, g: (n >> 8) & 255, b: n & 255, a: 1 };
    };
    const relativeLuminance = (c) => {
      const linear = (v) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
      return 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b);
    };
    const clearlyLight = (c) => relativeLuminance(c) >= 0.5;
    const takesLightInk = (c) => {
      const l = relativeLuminance(c) + 0.05;
      return 1.05 / l >= l / 0.05;
    };
    let lastTheme;
    let metaCache;
    let lightMetaOnDarkPage = false;
    const cachedMetaColor = () => (metaCache === undefined ? (metaCache = metaColor(scheduleTheme)) : metaCache);
    const reportTheme = guard(() => {
      if (!document.documentElement) return;
      const meta = cachedMetaColor();
      let color = meta;
      let source = meta ? "meta" : null;
      lightMetaOnDarkPage = false;
      if (document.body && (!meta || clearlyLight(fromHex(meta)))) {
        const page = pageBackground();
        const header = headerColor(page);
        lightMetaOnDarkPage = !!meta && takesLightInk(page);
        if (!meta || (lightMetaOnDarkPage && (!header || takesLightInk(header)))) {
          color = hex(header || page);
          source = header ? "header" : "background";
        }
      }
      const key = color + source;
      if (key === lastTheme) return;
      lastTheme = key;
      send("theme", { color, source });
    });
    let themeQueued = false;
    let pageThemeQueued = false;
    const PAGE_THEME_GAP_MS = 100;
    const themeTouched = (records) => {
      let touched = null;
      for (const r of records) {
        if (r.type === "childList") {
          if (r.target === document.documentElement) {
            for (const nodes of [r.addedNodes, r.removedNodes])
              for (const n of nodes) if (n.nodeName === "HEAD" || n.nodeName === "BODY") return "roots";
          }
          for (const n of r.addedNodes) if (n.nodeName === "META") touched = "meta";
          for (const n of r.removedNodes) if (n.nodeName === "META") touched = "meta";
        } else if (r.target.nodeName === "META") touched = "meta";
        else if (!touched && (r.target === document.documentElement || r.target === document.body) && r.oldValue !== r.target.getAttribute(r.attributeName)) touched = "page";
      }
      return touched;
    };
    const queueTheme = () => {
      if (themeQueued) return;
      themeQueued = true;
      nextFrame(() => {
        themeQueued = false;
        reportTheme();
      });
    };
    const scheduleTheme = () => {
      metaCache = undefined;
      queueTheme();
    };
    const queuePageTheme = () => {
      if (pageThemeQueued) return;
      pageThemeQueued = true;
      after(() => {
        pageThemeQueued = false;
        scheduleTheme();
      }, PAGE_THEME_GAP_MS);
    };
    let themeObserver;
    const watchThemeRoots = () => {
      themeObserver.disconnect();
      if (document.head) themeObserver.observe(document.head, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ["content", "media", "name"],
      });
      for (const el of [document.documentElement, document.body])
        if (el) themeObserver.observe(el, { childList: el === document.documentElement, attributes: true, attributeOldValue: true, attributeFilter: ["class", "style", "data-theme"] });
    };
    const themeChanged = (records) => {
      const touched = themeTouched(records);
      if (touched === "roots") {
        watchThemeRoots();
        scheduleTheme();
      } else if (touched === "meta") scheduleTheme();
      else if (touched === "page") queuePageTheme();
    };
    const startTheme = () => {
      reportTheme();
      themeObserver = new NativeMutationObserver(themeChanged);
      watchThemeRoots();
      for (const ms of [300, 1000, 3000]) after(scheduleTheme, ms);
    };
    onReady(startTheme);
    const resendTheme = () => {
      lastTheme = undefined;
      metaCache = undefined;
      reportTheme();
    };
    addEventListener("pageshow", (e) => e.persisted && resendTheme());
    document.addEventListener("prerenderingchange", resendTheme);
    addEventListener("load", scheduleTheme);
    let scrollSampleQueued = false;
    let scrollSampledAt = -Infinity;
    let scrolledPastTop = false;
    let scrollSettle = 0;
    let scrollSettled = false;
    const sampleScroll = guard((settled) => {
      if (!document.documentElement || (cachedMetaColor() && !lightMetaOnDarkPage)) return;
      const past = window.scrollY > 4;
      const now = performance.now();
      if (!settled && past === scrolledPastTop && now - scrollSampledAt < 150) return;
      scrolledPastTop = past;
      scrollSampledAt = now;
      reportTheme();
    });
    const queueScrollSample = () => {
      if (scrollSampleQueued) return;
      scrollSampleQueued = true;
      nextFrame(() =>
        after(() => {
          scrollSampleQueued = false;
          const settled = scrollSettled;
          scrollSettled = false;
          sampleScroll(settled);
        }, 0),
      );
    };
    const scrollTheme = () => {
      if (metaCache && !lightMetaOnDarkPage) return;
      apply(clearTimer, window, [scrollSettle]);
      scrollSettle = after(() => {
        scrollSettled = true;
        queueScrollSample();
      }, 150);
      queueScrollSample();
    };
    addEventListener("scroll", scrollTheme, { passive: true, capture: true });
    addEventListener("resize", scheduleTheme);
    matchMedia("(prefers-color-scheme: dark)").addEventListener("change", scheduleTheme);
  } catch (e) {}

  if (isTop) {
    ARDIA_SCROLL_DIRECTION
    const direction = scrollDirection();
    let scroller = null;
    let scrollTarget = null;
    let inputAt = -1e9;
    const noteInput = () => {
      inputAt = performance.now();
      if (!scroller && document.scrollingElement) direction.rebase((scroller = document.scrollingElement).scrollTop);
    };
    const noteUndirectedInput = () => {
      direction.undirected();
      noteInput();
    };
    addEventListener(
      "wheel",
      (e) => {
        direction.wheeled(e.deltaX, e.deltaY, e.ctrlKey);
        noteInput();
      },
      { passive: true, capture: true },
    );
    for (const type of ["keydown", "mousedown", "touchstart"]) addEventListener(type, noteUndirectedInput, { passive: true, capture: true });
    addEventListener("mousemove", (e) => e.buttons && noteUndirectedInput(), { passive: true, capture: true });
    const measureScroll = () => {
      try {
        const target = scrollTarget;
        scrollTarget = null;
        const doc = document.scrollingElement || document.documentElement;
        const el = target === document || target === doc ? doc : target;
        if (!el || !doc || (el !== doc && (el.clientHeight < innerHeight * 0.5 || el.clientWidth < innerWidth * 0.5))) return;
        if (el !== scroller) direction.rebase((scroller = el).scrollTop);
        const now = performance.now();
        const style = getComputedStyle(el === doc ? document.documentElement : el);
        const state = direction.scrolled(el.scrollTop, el.scrollHeight - el.clientHeight, innerHeight, now, now - inputAt < 1000, style.scrollSnapType, /^(vertical|sideways)/.test(style.writingMode));
        if (state) post("scroll", { state });
      } catch (e) {}
    };
    addEventListener(
      "scroll",
      (e) => {
        if (!scrollTarget) requestAnimationFrame(measureScroll);
        scrollTarget = e.target;
      },
      { passive: true, capture: true },
    );
    addEventListener("resize", () => direction.resized(innerHeight, performance.now()));
  }

  {
    const send = post;
    const apply = Reflect.apply;
    const guard = (fn) =>
      function () {
        try {
          return apply(fn, this, arguments);
        } catch (e) {}
      };
    ARDIA_SELECTION_POPOVER
    if (isTop) try {
      const DRAG_MIN = 40;
      const getter = (proto, name) => {
        const get = Object.getOwnPropertyDescriptor(proto, name).get;
        return (o) => apply(get, o, []);
      };
      const target = getter(Event.prototype, "target");
      const nodeType = getter(Node.prototype, "nodeType");
      const parent = getter(Node.prototype, "parentElement");
      const closest = Element.prototype.closest;
      const href = getter(HTMLAnchorElement.prototype, "href");
      const transfer = getter(DragEvent.prototype, "dataTransfer");
      const dropEffect = getter(DataTransfer.prototype, "dropEffect");
      const [clientX, clientY, screenX, screenY] = ["clientX", "clientY", "screenX", "screenY"].map((n) => getter(MouseEvent.prototype, n));
      const width = getter(window, "innerWidth");
      const height = getter(window, "innerHeight");
      const test = RegExp.prototype.test;
      const { hypot } = Math;
      let linkDrag = null;
      document.addEventListener(
        "dragstart",
        guard((e) => {
          linkDrag = null;
          let el = target(e);
          if (!e.isTrusted || !el) return;
          if (nodeType(el) !== 1) el = parent(el);
          const a = el && apply(closest, el, ["a[href]"]);
          const url = a && href(a);
          if (url && apply(test, /^https?:/, [url])) linkDrag = { url, x: screenX(e), y: screenY(e) };
        }),
        true,
      );
      document.addEventListener(
        "dragend",
        guard((e) => {
          const drag = linkDrag;
          linkDrag = null;
          const data = drag && e.isTrusted && transfer(e);
          if (!data || dropEffect(data) !== "none") return;
          const x = clientX(e), y = clientY(e);
          const over = x > 0 && y > 0 && x < width(window) && y < height(window);
          if (over && hypot(screenX(e) - drag.x, screenY(e) - drag.y) >= DRAG_MIN) send("linkDrop", { url: drag.url });
        }),
        true,
      );
    } catch (e) {}
  }

  const guard = (fn) =>
    function () {
      try {
        return Reflect.apply(fn, this, arguments);
      } catch (e) {}
    };
  const later = (fn, ms) => {
    let queued = false;
    return () => {
      if (queued) return;
      queued = true;
      setTimeout(() => {
        queued = false;
        guard(fn)();
      }, ms);
    };
  };
  const onReady = (fn) => (document.readyState === "loading" ? document.addEventListener("DOMContentLoaded", fn, { once: true }) : fn());
  ARDIA_FIELD_PROVIDER_KIT
  const fieldProviders = fieldProviderKit({
    document,
    send: post,
    guard,
    later,
    onReady,
    revealed: () => null,
    addListener: EventTarget.prototype.addEventListener,
    apply: Reflect.apply,
    FrameMutationObserver: window.MutationObserver,
    setTimeout,
    addEventListener,
    requestAnimationFrame,
    isTop,
    intrinsics: fieldProviderIntrinsics(window),
  });
  post("fieldProviderHello", null);
  addEventListener("pageshow", (e) => e.isTrusted && e.persisted && post("fieldProviderHello", null));

  window.__ardia = {
    fieldProvider(state) {
      fieldProviders.configure(state);
    },
    fieldFocusQuery(query) {
      fieldProviders.focusQuery(query);
    },
    fieldProviderHint(state) {
      fieldProviders.hint(state);
    },
    mute(on) {
      muted = !!on;
      for (const m of allMedia()) {
        if (muted) applyMute(m);
        else if (mutedByUs.has(m)) {
          m.muted = false;
          mutedByUs.delete(m);
        }
      }
      report();
    },
    media(action, seconds) {
      const m = active(allMedia());
      const call = (name, details) =>
        pageActions.includes(name) &&
        !document.dispatchEvent(new CustomEvent("ardia:media-action", { cancelable: true, detail: JSON.stringify({ action: name, ...details }) }));
      const isPlaying = sessionState() === "playing" || (!!m && playing(m));
      if (action === "play") call("play") || (m && m.play());
      else if (action === "pause") call("pause") || (m && m.pause());
      else if (action === "stop") call("stop") || (m && m.pause());
      else if (action === "toggle") isPlaying ? call("pause") || (m && m.pause()) : call("play") || (m && m.play());
      else if (action === "next") call("nexttrack");
      else if (action === "previous") call("previoustrack");
      else if (action === "seekBy") {
        const handled = seconds >= 0 ? call("seekforward", { seekOffset: seconds }) : call("seekbackward", { seekOffset: -seconds });
        if (!handled && m) {
          const state = isPlaying ? "playing" : "paused";
          const from = pagePosition ? positionOf(m, state) : m.currentTime;
          m.currentTime = Math.max(0, Math.min(m.duration || Infinity, m.currentTime + seconds));
          movePagePosition(m, state, from + seconds);
        }
      } else if (action === "seekTo" && !call("seekto", { seekTime: seconds }) && m) {
        m.currentTime = Math.max(0, seconds);
        movePagePosition(m, isPlaying ? "playing" : "paused", seconds);
      } else if (action === "volume") setVolume(m, seconds);
      schedule();
      return !!m || pageActions.length > 0;
    },
    pictureInPicture(on, automatic, overFullScreen) {
      const shownFullScreen = () => {
        for (let w = window; ; w = w.parent) {
          let d;
          try {
            d = w.document;
          } catch (e) {
            return false;
          }
          if (d.fullscreenElement || d.webkitFullscreenElement) return true;
          for (const v of d.querySelectorAll?.("video") ?? []) if (v.webkitDisplayingFullscreen || v.webkitPresentationMode === "fullscreen") return true;
          if (w === w.parent || w === w.top) return false;
        }
      };
      if (!on) {
        let exited = false;
        for (const v of document.querySelectorAll("video")) {
          if (v.webkitPresentationMode === "picture-in-picture") {
            v.webkitSetPresentationMode("inline");
            exited = true;
          }
        }
        if (!exited && document.pictureInPictureElement) {
          document.exitPictureInPicture();
          exited = true;
        }
        return exited;
      }
      const videos = Array.from(document.querySelectorAll("video"));
      const largest = () => videos.sort((a, b) => b.clientWidth * b.clientHeight - a.clientWidth * a.clientHeight)[0];
      const v = automatic ? autoPipVideo(videos, allMedia()) : videos.find(playing) || largest();
      if (!v) return automatic ? "nothingPlaying" : false;
      if (automatic && !overFullScreen && shownFullScreen()) return false;
      if (v.webkitSupportsPresentationMode) {
        if (v.webkitSupportsPresentationMode("picture-in-picture")) {
          v.webkitSetPresentationMode("picture-in-picture");
          return true;
        }
        return automatic && v.readyState < 2 ? "notReady" : false;
      }
      if (v.requestPictureInPicture) v.requestPictureInPicture();
      else return false;
      return true;
    },
    selectionPopover(on) {
      if (handlers.selectionPopover) handlers.selectionPopover(on);
    },
    count(text) {
      if (!text || !document.body) return 0;
      const haystack = document.body.innerText.toLowerCase();
      const needle = text.toLowerCase();
      let n = 0;
      for (let at = haystack.indexOf(needle); at >= 0 && n < 1000; at = haystack.indexOf(needle, at + needle.length)) n++;
      return n;
    },
  };
})();
