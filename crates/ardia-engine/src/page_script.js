(function (post) {
  "use strict";
  const web = /^(https?|file):$/.test(location.protocol);
  const sameOriginChild = location.protocol === "about:" && window !== window.top && /^https?:\/\//.test(self.origin);
  if (!web && !sameOriginChild) return () => {};
  const isTop = window === window.top;
  const handlers = Object.create(null);
  const { stringify: toJSON, parse: fromJSON } = JSON;
  const apply = Reflect.apply;
  const regExpExec = RegExp.prototype.exec;
  const matchesPattern = function (text) {
    return apply(regExpExec, this, [text]) !== null;
  };
  const clock = window.performance;
  const eventTime = typeof Event === "function" &&
    Object.getOwnPropertyDescriptor(Event.prototype, "timeStamp")?.get;
  if (web && isTop && clock && eventTime) {
    const wallNow = Date.now;
    const clockNow = clock.now;
    Object.defineProperty(window, "__ardiaPickerInputTime", {
      value: (event) => wallNow() - (apply(clockNow, clock, []) - apply(eventTime, event, [])),
    });
  }
  const asNative = (native, call) => {
    const { getPrototypeOf: protoOf, setPrototypeOf: setProtoOf } = Reflect;
    const disguised = new Proxy(native, {
      apply: (target, self, args) => call(target, self, args),
      setPrototypeOf(target, next) {
        for (let link = next; link !== null; link = protoOf(link))
          if (link === disguised || link === target) throw new TypeError("Cyclic __proto__ value");
        return setProtoOf(target, next);
      },
    });
    return disguised;
  };
  const { keys, setPrototypeOf } = Object;
  const { isArray } = Array;
  const { isFinite } = Number;
  const plain = (value, depth) => {
    if (value === null || typeof value === "string" || typeof value === "boolean") return value;
    if (typeof value === "number") return isFinite(value) ? value : null;
    if (typeof value !== "object" || depth > 4) return null;
    const out = setPrototypeOf(isArray(value) ? [] : {}, null);
    const names = keys(value);
    for (let i = 0; i < names.length; i++) {
      const v = value[names[i]];
      if (v !== undefined && typeof v !== "function") out[names[i]] = plain(v, depth + 1);
    }
    return out;
  };
  const serialize = (data) => toJSON(plain(data, 0));
  const send = (kind, data) => post(kind, serialize(data));
  const onReady = (fn) =>
    document.readyState === "loading" ? document.addEventListener("DOMContentLoaded", fn, { once: true }) : fn();
  const guard = (fn) =>
    function () {
      try {
        return apply(fn, this, arguments);
      } catch (e) {}
    };
  const scheduleLater = setTimeout;
  const later = (fn, ms) => {
    let queued = false;
    return () => {
      if (queued) return;
      queued = true;
      scheduleLater(() => {
        queued = false;
        guard(fn)();
      }, ms);
    };
  };

  const displayRequests = new Map();
  let displaySeq = 0;
  let displayMediaShim = null;
  let nativeGetDisplayMedia = null;
  const controllerTracks = new WeakMap();
  const usedControllers = new WeakSet();
  let zoomLevelsShim = null;
  let nativeZoomLevels = null;
  const controllerProto = () => {
    const Controller = window.CaptureController;
    return typeof Controller === "function" ? Controller.prototype : null;
  };
  const installZoomLevels = () => {
    const proto = controllerProto();
    if (!proto || typeof proto.getSupportedZoomLevels !== "function" || zoomLevelsShim) return;
    const trackProto = window.MediaStreamTrack && window.MediaStreamTrack.prototype;
    const readyState = trackProto && Object.getOwnPropertyDescriptor(trackProto, "readyState");
    const readyStateOf = readyState && readyState.get;
    const settingsOf = trackProto && trackProto.getSettings;
    if (!readyStateOf || !settingsOf) return;
    if (!nativeZoomLevels) nativeZoomLevels = proto.getSupportedZoomLevels;
    zoomLevelsShim = asNative(nativeZoomLevels, (target, self, args) => {
      const track = controllerTracks.get(self);
      if (!track || apply(readyStateOf, track, []) !== "live") return apply(target, self, args);
      if (apply(settingsOf, track, []).displaySurface !== "browser") throw new DOMException("Not a supported surface type.", "NotSupportedError");
      return [];
    });
    proto.getSupportedZoomLevels = zoomLevelsShim;
  };
  const restoreZoomLevels = () => {
    const proto = controllerProto();
    if (!proto || !zoomLevelsShim || proto.getSupportedZoomLevels !== zoomLevelsShim) return;
    proto.getSupportedZoomLevels = nativeZoomLevels;
    zoomLevelsShim = null;
  };
  const restoreDisplayMedia = () => {
    restoreZoomLevels();
    const devices = navigator.mediaDevices;
    const proto = devices && Object.getPrototypeOf(devices);
    if (!proto || !displayMediaShim || proto.getDisplayMedia !== displayMediaShim) return;
    proto.getDisplayMedia = nativeGetDisplayMedia;
    displayMediaShim = null;
  };
  const installDisplayMedia = () => {
    const devices = navigator.mediaDevices;
    const proto = devices && Object.getPrototypeOf(devices);
    if (!proto || !proto.getDisplayMedia) return;
    if (displayMediaShim) {
      installZoomLevels();
      return;
    }
    nativeGetDisplayMedia = proto.getDisplayMedia;
    const getUserMedia = proto.getUserMedia;
    const streamProto = window.MediaStream && window.MediaStream.prototype;
    const videoTracksOf = streamProto && streamProto.getVideoTracks;
    const activation = navigator.userActivation;
    const activationProto = activation && Object.getPrototypeOf(activation);
    const activationState = activationProto && Object.getOwnPropertyDescriptor(activationProto, "isActive");
    const isActive = activationState && activationState.get;
    const stickyState = activationProto && Object.getOwnPropertyDescriptor(activationProto, "hasBeenActive");
    const hasBeenActive = stickyState && stickyState.get;
    const neverActivated = () =>
      !!activation && !!isActive && !apply(isActive, activation, []) && !(hasBeenActive && apply(hasBeenActive, activation, []));
    const policy = document.featurePolicy;
    const allowsFeature = policy && policy.allowsFeature;
    installZoomLevels();
    const isPrototypeOf = Object.prototype.isPrototypeOf;
    const NativeTypeError = TypeError;
    const isController = (value) => {
      if ((typeof value !== "object" && typeof value !== "function") || value === null) return false;
      if (!nativeZoomLevels) {
        const controllerPrototype = controllerProto();
        return !!controllerPrototype && apply(isPrototypeOf, controllerPrototype, [value]);
      }
      try {
        apply(nativeZoomLevels, value, []);
        return true;
      } catch (error) {
        return !(error instanceof NativeTypeError);
      }
    };
    const badController = () =>
      Promise.reject(new NativeTypeError("Failed to execute 'getDisplayMedia' on 'MediaDevices': Failed to read the 'controller' property from 'DisplayMediaStreamOptions': Failed to convert value to 'CaptureController'."));
    const nativeRejects = (self, options) =>
      self !== devices ||
      (options !== undefined && options !== null && typeof options !== "object" && typeof options !== "function") ||
      (policy && allowsFeature && !apply(allowsFeature, policy, ["display-capture"]));
    displayMediaShim = asNative(nativeGetDisplayMedia, (target, self, args) => {
      const constraints = args[0];
      if (nativeRejects(self, constraints)) return apply(target, self, args);
      let controller;
      try {
        controller = constraints !== undefined && constraints !== null ? constraints.controller : undefined;
      } catch (error) {
        return Promise.reject(error);
      }
      if (controller !== undefined) installZoomLevels();
      if (controller !== undefined && !isController(controller)) return badController();
      if (neverActivated())
        return Promise.reject(new DOMException("getDisplayMedia() requires a user gesture.", "InvalidStateError"));
      if (controller !== undefined && usedControllers.has(controller))
        return Promise.reject(new DOMException("A CaptureController object may only be used with a single getDisplayMedia() invocation.", "InvalidStateError"));
      if (controller !== undefined) usedControllers.add(controller);
      return new Promise((resolve, reject) => {
        const id = ++displaySeq;
        const options = constraints || {};
        displayRequests.set(id, { self, resolve, reject, constraints: options, controller });
        const windowAudio = options.windowAudio === "exclude" || options.windowAudio === "window" ? options.windowAudio : "system";
        send("displayMedia", { id, audio: !!options.audio, systemAudio: options.systemAudio !== "exclude", windowAudio, controller: controller !== undefined });
      });
    });
    proto.getDisplayMedia = displayMediaShim;
    const bindController = (controller, stream) => {
      if (controller === undefined || !videoTracksOf) return stream;
      const track = apply(videoTracksOf, stream, [])[0];
      if (track) controllerTracks.set(controller, track);
      return stream;
    };
    handlers.displayMedia = ({ id, sourceId, audio }) => {
      const request = displayRequests.get(id);
      if (!request) return;
      displayRequests.delete(id);
      if (!sourceId) {
        request.reject(new DOMException("Permission denied", "NotAllowedError"));
        return;
      }
      const video = request.constraints.video;
      const frameRate = (video && video.frameRate && (video.frameRate.max || video.frameRate.ideal || video.frameRate)) || 30;
      apply(getUserMedia, request.self, [
        {
          audio: audio === true ? { mandatory: { chromeMediaSource: "desktop" } } : false,
          video: { mandatory: { chromeMediaSource: "desktop", chromeMediaSourceId: sourceId, maxWidth: 3840, maxHeight: 2160, maxFrameRate: +frameRate || 30 } },
        },
      ]).then((stream) => request.resolve(bindController(request.controller, stream)), request.reject);
    };
  };
  installDisplayMedia();

  const receive = (kind, json) => {
    const handler = handlers[kind];
    if (handler) guard(handler)(fromJSON(json));
  };
  if (!web) {
    const configureDisplayMedia = (config) => (config.displayMediaPicker ? installDisplayMedia() : restoreDisplayMedia());
    handlers.config = configureDisplayMedia;
    send("displayMediaHello", {});
    return receive;
  }

  const frame = Math.random().toString(36).slice(2);
  const tracked = new WeakSet();
  let active = null;
  let lastHeard = null;
  const heard = new WeakSet();

  const session = navigator.mediaSession;
  const actions = new Map();
  let positionState = null;
  let timeline = null;
  const listening = new WeakSet();
  const LISTEN_TRIES = 20;
  const playingUnmuted = (m) => !m.paused && !m.ended && !m.muted && m.volume > 0;
  const decodedAudio = (m) =>
    m.srcObject instanceof MediaStream
      ? m.srcObject.getAudioTracks().length > 0
      : typeof m.webkitAudioDecodedByteCount !== "number" || m.webkitAudioDecodedByteCount > 0;
  const listenFor = (m, tries) => {
    if (heard.has(m) || !playingUnmuted(m)) return listening.delete(m);
    if (decodedAudio(m)) {
      heard.add(m);
      lastHeard = m;
      listening.delete(m);
      return reportNowPlaying();
    }
    if (tries >= LISTEN_TRIES) return listening.delete(m);
    setTimeout(guard(() => listenFor(m, tries + 1)), 500);
  };
  const noteHeard = (m) => {
    if (heard.has(m) || listening.has(m) || !playingUnmuted(m)) return;
    listening.add(m);
    listenFor(m, 0);
  };
  const isPlaying = (m) => !m.paused && !m.ended;
  const pickMedia = () => {
    const all = [...document.querySelectorAll("video,audio")];
    for (const m of [active, lastHeard]) if (m && !all.includes(m) && tracked.has(m)) all.push(m);
    const current = all.includes(active) ? active : null;
    const heardBefore = all.includes(lastHeard) ? lastHeard : null;
    return (
      all.find((m) => heard.has(m) && isPlaying(m)) ||
      (current && heard.has(current) ? current : null) ||
      all.find(isPlaying) ||
      heardBefore ||
      current
    );
  };
  const oneShot = (m) => m.duration > 0 && m.duration <= 5;
  const absolute = (src) => {
    try {
      return new URL(src, location.href).href;
    } catch {
      return null;
    }
  };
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
  const readAttribute = typeof Element === "function" ? Element.prototype.getAttribute : null;
  const posterAttribute = (m) => {
    try {
      return readAttribute ? apply(readAttribute, m, ["poster"]) : null;
    } catch {
      return null;
    }
  };
  const ARTWORK_URL_MAX_LENGTH = 2048;
  const isFetchable = (src) => typeof src === "string" && src.length <= ARTWORK_URL_MAX_LENGTH && apply(matchesPattern, /^https?:/i, [src]);
  const artworkOf = (metadata) => {
    const art = metadata && metadata.artwork;
    if (!art || !art.length) return null;
    const ranked = [...art].sort((a, b) => largestSide(b.sizes) - largestSide(a.sizes)).map((a) => absolute(a.src));
    return ranked.find(isFetchable) || ranked[0];
  };
  const posterOf = (m) => {
    if (!m || m.tagName !== "VIDEO" || typeof m.poster !== "string" || !m.poster) return null;
    const named = posterAttribute(m);
    if (typeof named === "string" && isBlank(named)) return null;
    const src = absolute(m.poster);
    return isFetchable(src) ? src : null;
  };
  const artworkFor = (metadata, m) => {
    const art = artworkOf(metadata);
    return isFetchable(art) ? art : posterOf(m) || art;
  };
  const volumeOf = (m) => {
    if (!m || m.muted) return m ? 0 : null;
    const level = m.volume;
    return typeof level === "number" && isFinite(level) && level >= 0 && level <= 1 ? ((level * 100 + 0.5) | 0) / 100 : null;
  };
  const NOW_PLAYING_DRIFT_S = 1;
  let lastNowPlaying = null;
  let reportedMedia = null;
  const projectedPosition = (last, now) => last.position + (last.playing ? ((now - last.at) / 1000) * last.rate : 0);
  const reportNowPlaying = later(() => {
    const el = pickMedia();
    reportedMedia = el;
    const md = session && session.metadata;
    let state = null;
    if (el || md) {
      const duration = positionState?.duration ?? el?.duration;
      const sessionState = session ? session.playbackState : "none";
      const onTimeline = timeline && timelineReport(timeline, el, performance.now());
      state = {
        frame,
        title: md?.title || document.title || "",
        artist: md?.artist || "",
        album: md?.album || "",
        artwork: artworkFor(md, el),
        playbackState: sessionState !== "none" ? sessionState : el ? (el.paused || el.ended ? "paused" : "playing") : "none",
        position: onTimeline ? onTimeline.position : (el?.currentTime ?? 0),
        duration: Number.isFinite(duration) ? duration : null,
        playbackRate: onTimeline ? onTimeline.playbackRate : (el?.playbackRate ?? 1),
        hasVideo: !!el && el.tagName === "VIDEO" && el.videoWidth > 0,
        actions: [...actions.keys()],
        controllable: !!el && heard.has(el) && (sessionState !== "none" || !oneShot(el)),
        loop: !positionState && !!el && el.loop,
        volume: volumeOf(el),
      };
      if (!state.title && !el) state = null;
    }
    const now = Date.now();
    const key = serialize(state && { ...state, position: 0 });
    const last = lastNowPlaying;
    if (last && key === last.key && (!state || Math.abs(state.position - projectedPosition(last, now)) < NOW_PLAYING_DRIFT_S)) return;
    lastNowPlaying = { key, position: state ? state.position : 0, at: now, playing: !!state && state.playbackState === "playing", rate: (state && state.playbackRate) || 1 };
    send("nowPlaying", state && { ...state, timestamp: now });
  }, 100);
  let blockAutoplay = false;
  let usedHere = false;
  const noteUse = (e) => {
    if (!e.isTrusted || (e.type === "keydown" && (e.key === "Escape" || e.metaKey))) return;
    usedHere = true;
    for (const type of ["pointerdown", "keydown"]) window.removeEventListener(type, noteUse, true);
  };
  for (const type of ["pointerdown", "keydown"]) window.addEventListener(type, noteUse, true);
  const INHERITED_ACTIVATION_WINDOW_MS = 1000;
  const INHERITED_ACTIVATION_SETTLED_MS = 7000;
  const INHERITED_ACTIVATION_POLL_MS = 100;
  const TRUSTED_INPUT_LIFESPAN_MS = 5000;
  const embedInputAge = (age) => (typeof age === "number" && isFinite(age) && age >= 0 && age < TRUSTED_INPUT_LIFESPAN_MS ? age : null);
  const judgeFrameActivation = (guarded, isActive, inputInEmbed, now, embedStartedAt, schedule) => {
    if (!guarded) return isActive;
    let cleared = false;
    const observe = () => {
      const active = isActive();
      const age = now() - embedStartedAt;
      if (age >= INHERITED_ACTIVATION_SETTLED_MS || (age >= INHERITED_ACTIVATION_WINDOW_MS && !active)) cleared = true;
      return active;
    };
    const poll = () => {
      observe();
      if (!cleared) {
        const age = now() - embedStartedAt;
        schedule(poll, Math.max(INHERITED_ACTIVATION_POLL_MS, Math.min(INHERITED_ACTIVATION_WINDOW_MS, INHERITED_ACTIVATION_WINDOW_MS - age)));
      }
    };
    poll();
    return () => observe() && (cleared || inputInEmbed());
  };
  let noteEmbedInputAge = () => {};
  const frameActivated = (() => {
    const nativeDateNow = Date.now;
    const nativeSetTimeout = window.setTimeout;
    const listenOn = EventTarget.prototype.addEventListener;
    const listenOff = EventTarget.prototype.removeEventListener;
    const userActivationGet = Object.getOwnPropertyDescriptor(Navigator.prototype, "userActivation")?.get;
    const isActiveGet = window.UserActivation && Object.getOwnPropertyDescriptor(UserActivation.prototype, "isActive")?.get;
    const now = () => apply(nativeDateNow, Date, []);
    const startedAt = now();
    const isActive = () => {
      if (!userActivationGet || !isActiveGet) return false;
      const activation = apply(userActivationGet, navigator, []);
      return !!activation && !!apply(isActiveGet, activation, []);
    };
    if (isTop) {
      const eventTargetGet = Object.getOwnPropertyDescriptor(Event.prototype, "target")?.get;
      const pressingDeviceGet = window.UIEvent && Object.getOwnPropertyDescriptor(UIEvent.prototype, "sourceCapabilities")?.get;
      const mediaPausedGet = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, "paused")?.get;
      const focusedElementGet = Object.getOwnPropertyDescriptor(Document.prototype, "activeElement")?.get;
      const mediaTarget = (e) => {
        const target = apply(eventTargetGet, e, []);
        apply(mediaPausedGet, target, []);
        return target;
      };
      let mediaPressedAt = -Infinity;
      let focusMoves = 0;
      const noteFocus = guard((e) => {
        focusMoves++;
        if (e.type !== "focusin" || !e.isTrusted || !pressingDeviceGet || !apply(pressingDeviceGet, e, [])) return;
        mediaTarget(e);
        mediaPressedAt = now();
      });
      apply(listenOn, window, ["focusin", noteFocus, true]);
      apply(listenOn, window, ["focusout", noteFocus, true]);
      let hoveredMedia = null;
      let probedTarget = null;
      let quietOverFocusMoves = -1;
      const notePointer = guard((e) => {
        if (!e.isTrusted) return;
        const target = apply(eventTargetGet, e, []);
        if (e.type === "pointerout") {
          if (target !== hoveredMedia) return;
          hoveredMedia = null;
          probedTarget = null;
          quietOverFocusMoves = -1;
          return;
        }
        if (e.type === "pointerover" || (!hoveredMedia && target !== probedTarget)) {
          hoveredMedia = null;
          probedTarget = target;
          quietOverFocusMoves = -1;
          hoveredMedia = mediaTarget(e);
        } else if (target !== hoveredMedia) return;
        if (hoveredMedia && !isActive() && now() - startedAt >= INHERITED_ACTIVATION_WINDOW_MS) quietOverFocusMoves = focusMoves;
      });
      let watchingPointer = false;
      const watchPointer = () => {
        if (watchingPointer) return;
        watchingPointer = true;
        for (const type of ["pointerover", "pointermove", "pointerout"]) apply(listenOn, window, [type, notePointer, true]);
      };
      const pressedFocusedMedia = () =>
        !!hoveredMedia && quietOverFocusMoves === focusMoves && !!focusedElementGet && apply(focusedElementGet, document, []) === hoveredMedia;
      return () => {
        watchPointer();
        if (!isActive() || (now() - mediaPressedAt >= TRUSTED_INPUT_LIFESPAN_MS && !pressedFocusedMedia())) return false;
        usedHere = true;
        return true;
      };
    }
    const chain = [window];
    try {
      while (chain[chain.length - 1] !== window.top && chain[chain.length - 1].parent.document) chain.push(chain[chain.length - 1].parent);
    } catch (e) {}
    const embed = chain[chain.length - 1];
    if (embed === window.top) return isActive;
    let embedStartedAt = startedAt;
    if (embed !== window) {
      try {
        const [entry] = embed.performance.getEntriesByType("navigation");
        const began = embed.performance.timeOrigin + (entry ? entry.responseStart : 0);
        if (isFinite(began) && began <= startedAt) embedStartedAt = began;
      } catch (e) {}
    }
    let inputAt = -Infinity;
    let reportedAt = -Infinity;
    const noteInput = guard((e) => {
      if (!e.isTrusted || (e.type === "keydown" && (e.key === "Escape" || e.metaKey))) return;
      inputAt = now();
      if (inputAt - reportedAt < 1000) return;
      reportedAt = inputAt;
      send("trustedInput", {});
    });
    const inputTypes = ["pointerdown", "mousedown", "touchstart", "keydown"];
    const listenChain = (method) => {
      for (const w of chain)
        for (const type of inputTypes)
          try {
            apply(method, w, [type, noteInput, true]);
          } catch (e) {}
    };
    listenChain(listenOn);
    if (chain.length > 1) {
      apply(listenOn, window, ["pagehide", guard(() => listenChain(listenOff)), true]);
      apply(listenOn, window, ["pageshow", guard((e) => e.persisted && listenChain(listenOn)), true]);
    }
    noteEmbedInputAge = (value) => {
      const age = embedInputAge(value);
      if (age !== null) inputAt = Math.max(inputAt, now() - age);
    };
    const inputInEmbed = () => now() - inputAt < TRUSTED_INPUT_LIFESPAN_MS;
    return judgeFrameActivation(true, isActive, inputInEmbed, now, embedStartedAt, (fn, ms) => apply(nativeSetTimeout, window, [guard(fn), ms]));
  })();
  const askedToPlay = () => usedHere || frameActivated();
  let autoplayBlocks = 0;
  const reportAutoplayBlocks = later(() => {
    const count = autoplayBlocks;
    autoplayBlocks = 0;
    if (count > 0) send("autoplayBlocked", { count });
  }, 1000);
  const noteAutoplayBlocked = (count) => {
    if (count <= 0) return;
    autoplayBlocks += count;
    reportAutoplayBlocks();
  };
  let pipTrace = false;
  let pipHandlerSet = null;
  const playingMedia = new Set();
  const onMediaEvent = (e) => {
    const m = e.target;
    if (!(m instanceof HTMLMediaElement)) return;
    if (e.type === "play" || e.type === "playing") playingMedia.add(m);
    else if (e.type === "pause" || e.type === "ended" || e.type === "emptied") playingMedia.delete(m);
    if (blockAutoplay && e.type === "play" && !askedToPlay()) {
      noteAutoplayBlocked(pauseUnasked([m], false));
      return;
    }
    if (e.type === "emptied") timeline?.mediaTimes.delete(m);
    if (e.type === "play" || e.type === "playing") {
      active = m;
      watchRemoval(m);
      const joinedAt = timeline && anchorStartedMedia(timeline, m, reportedMedia, performance.now());
      if (joinedAt != null) restartTimelineClock(joinedAt);
    }
    noteHeard(m);
    reportNowPlaying();
  };
  const watched = new WeakSet();
  const watchRemoval = (m) => {
    if (watched.has(m)) return;
    watched.add(m);
    const onRemoved = (e) => {
      if (m.isConnected || tracked.has(m)) return;
      onMediaEvent(e);
    };
    m.addEventListener("pause", onRemoved);
    m.addEventListener("emptied", onRemoved);
  };
  const mediaEvents = ["play", "playing", "pause", "ended", "volumechange", "emptied", "seeked", "ratechange", "loadedmetadata"];
  for (const e of mediaEvents) document.addEventListener(e, onMediaEvent, true);
  const detachedMediaWatchers = [];
  const play = HTMLMediaElement.prototype.play;
  const pausedState = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, "paused").get;
  const pauseMedia = HTMLMediaElement.prototype.pause;
  const connectedState = Object.getOwnPropertyDescriptor(Node.prototype, "isConnected").get;
  HTMLMediaElement.prototype.play = asNative(play, (target, self, args) => {
    let media = false;
    try {
      apply(pausedState, self, []);
      media = true;
    } catch (e) {}
    if (media && !tracked.has(self) && !apply(connectedState, self, [])) {
      tracked.add(self);
      for (const e of mediaEvents) self.addEventListener(e, onMediaEvent);
      for (const watch of detachedMediaWatchers) guard(watch)(self);
    }
    if (media && blockAutoplay && !askedToPlay()) {
      noteAutoplayBlocked(1);
      return Promise.reject(new DOMException("play() failed because the user didn't interact with the document first.", "NotAllowedError"));
    }
    return apply(target, self, args);
  });

  const proto = session && Object.getPrototypeOf(session);
  if (proto) {
    const wrapSetter = (name, changed) => {
      const d = Object.getOwnPropertyDescriptor(proto, name);
      if (!d || !d.set) return;
      Object.defineProperty(proto, name, {
        ...d,
        set(value) {
          d.set.call(this, value);
          changed?.();
          reportNowPlaying();
        },
      });
    };
    wrapSetter("metadata");
    wrapSetter("playbackState", () => timeline && restartTimelineClock(clockPosition(timeline.playbackRate, timeline.clock, performance.now())));
    const setActionHandler = proto.setActionHandler;
    proto.setActionHandler = function (action, handler) {
      if (action === "enterpictureinpicture") {
        pipHandlerSet = !!handler;
        if (pipTrace) send("pipTrace", { event: "setActionHandler", action, set: pipHandlerSet });
      }
      const result = setActionHandler.apply(this, arguments);
      if (handler) actions.set(action, handler);
      else actions.delete(action);
      reportNowPlaying();
      return result;
    };
    const setPositionState = proto.setPositionState;
    proto.setPositionState = function (state) {
      const result = setPositionState.apply(this, arguments);
      const media = reachableMedia();
      timeline = typeof state?.duration === "number" ? { position: state.position ?? 0, duration: state.duration, playbackRate: state.playbackRate ?? 1, mediaTimes: mediaTimesOf(media), started: [...media, ...playingMedia].some(isPlaying) } : null;
      positionState = timeline ? state : null;
      if (timeline) {
        restartTimelineClock(timeline.position);
        const reported = timeline;
        queueMicrotask(guard(() => timeline === reported && (reported.mediaTimes = mediaTimesOf(reachableMedia()))));
      }
      reportNowPlaying();
      return result;
    };
  }
  const playableMedia = (all) => all.find((m) => m.currentSrc || m.srcObject || m.src || m.querySelector("source[src]")) || null;
  const pictureInPictureMedia = (root) => {
    let el = root.pictureInPictureElement || null;
    while (el?.shadowRoot?.pictureInPictureElement) el = el.shadowRoot.pictureInPictureElement;
    return el;
  };
  const mediaCommandTarget = (action, inPictureInPicture, pick) => {
    if (action !== "seekPictureInPictureBy") return { action, el: pick() };
    if (!inPictureInPicture) return null;
    return { action: "seekBy", el: typeof inPictureInPicture.currentTime === "number" ? inPictureInPicture : null };
  };
  const reachableMedia = () => [...new Set([...document.querySelectorAll("video,audio"), active, pictureInPictureMedia(document)])].filter((m) => typeof m?.currentTime === "number");
  const clockPosition = (rate, clock, now) => {
    return clock.position + (clock.advancing ? ((now - clock.at) / 1000) * rate : 0);
  };
  const timelineNow = (reported, mediaAdvance, now) => {
    const position = mediaAdvance == null ? clockPosition(reported.playbackRate, reported.clock, now) : reported.position + mediaAdvance;
    return { position: Math.max(0, Math.min(reported.duration, position)), duration: reported.duration };
  };
  const mediaTimesOf = (media) => new WeakMap(media.map((m) => [m, m.currentTime]));
  const incidentalSound = (m, timeline) => oneShot(m) && m.duration * 2 < timeline.duration;
  const anchorStartedMedia = (timeline, m, followed, now) => {
    if (incidentalSound(m, timeline)) return null;
    const started = timeline.started;
    timeline.started = true;
    const followedAdvance = followed === m ? null : mediaAdvanceOf(followed, timeline);
    if (timeline.mediaTimes.has(m) && followedAdvance == null) return null;
    const position = started ? timelineNow(timeline, followedAdvance, now).position : timeline.position;
    timeline.mediaTimes.set(m, m.currentTime - (position - timeline.position));
    return position;
  };
  const mediaAdvanceOf = (el, timeline) => (el && !incidentalSound(el, timeline) && timeline.mediaTimes.has(el) ? el.currentTime - timeline.mediaTimes.get(el) : null);
  const timelineReport = (timeline, el, now) => {
    const mediaAdvance = mediaAdvanceOf(el, timeline);
    return { position: timelineNow(timeline, mediaAdvance, now).position, playbackRate: mediaAdvance == null ? timeline.playbackRate : el.playbackRate };
  };
  const restartTimelineClock = (position) => {
    timeline.clock = { position, at: performance.now(), advancing: session.playbackState !== "paused" };
  };
  const seekByCall = (seconds, el, registered, timeline) => {
    if (registered(seconds >= 0 ? "seekforward" : "seekbackward")) return seconds >= 0 ? ["seekforward", { seekOffset: seconds }] : ["seekbackward", { seekOffset: -seconds }];
    const within = (position, duration) => ({ seekTime: Math.max(0, Math.min(duration || Infinity, position + seconds)) });
    if (registered("seekto")) {
      const at = timeline || (el && { position: el.currentTime, duration: el.duration });
      return at ? ["seekto", within(at.position, at.duration)] : null;
    }
    return el ? ["currentTime", within(el.currentTime, el.duration)] : null;
  };
  const refreshNowPlaying = () => {
    lastNowPlaying = null;
    reportNowPlaying();
  };
  let captionWatch;
  const watchPictureInPictureCaptions = (session) => {
    if (typeof session !== "string" || !session) return;
    captionWatch?.stop();
    let video, observer, player, previous;
    const tracks = new Set();
    const events = ["addtrack", "removetrack", "change"];
    const detach = () => {
      if (!video) return;
      video.removeEventListener("leavepictureinpicture", detach);
      for (const event of events) video.textTracks.removeEventListener(event, sync);
      for (const track of tracks) track.removeEventListener("cuechange", update);
      tracks.clear();
      observer?.disconnect();
      video = observer = player = null;
      if (captionWatch === watch && previous) send("pipCaptions", { session, text: "" });
      previous = "";
    };
    const stop = () => {
      document.removeEventListener("enterpictureinpicture", attach, true);
      window.removeEventListener("pagehide", stop, true);
      captionWatch = null;
      detach();
    };
    const watch = { session, stop };
    const update = guard(() => {
      if (captionWatch !== watch || !video) return;
      if (pictureInPictureMedia(document) !== video) return attach();
      let text = "";
      const append = (line, separator = "\n") => {
        line = line?.trim();
        if (line) text = (text ? text + separator : "") + line.slice(0, 1024);
      };
      for (const track of tracks) {
        for (const cue of track.activeCues || []) {
          append(cue.getCueAsHTML?.().textContent ?? cue.text);
          if (text.length >= 1024) break;
        }
        if (text.length >= 1024) break;
      }
      if (!text && player && !player.querySelector('.ytp-subtitles-button[aria-pressed="false"]')) {
        for (const line of player.querySelectorAll("#ytp-caption-window-container .caption-visual-line")) {
          append(line.textContent, " ");
          if (text.length >= 1024) break;
        }
      }
      text = text.slice(0, 1024).replace(/[\uD800-\uDBFF]$/, "");
      if (text === previous) return;
      previous = text;
      send("pipCaptions", { session, text });
    });
    const sync = guard(() => {
      for (const track of tracks) track.removeEventListener("cuechange", update);
      tracks.clear();
      for (const track of video.textTracks) {
        if (track.mode !== "showing" || !["captions", "subtitles"].includes(track.kind)) continue;
        tracks.add(track);
        track.addEventListener("cuechange", update);
      }
      update();
    });
    const attach = guard(() => {
      const target = pictureInPictureMedia(document);
      if (target === video) return;
      detach();
      if (target?.tagName !== "VIDEO") return;
      video = target;
      video.addEventListener("leavepictureinpicture", detach);
      for (const event of events) video.textTracks.addEventListener(event, sync);
      if (/(^|\.)youtube(-nocookie)?\.com$/i.test(location.hostname)) {
        player = video.closest("#movie_player, #shorts-player, .html5-video-player");
        if (player) {
          observer = new nativeMutationObserver(update);
          observer.observe(player, { subtree: true, childList: true, characterData: true, attributeFilter: ["aria-pressed"] });
        }
      }
      sync();
    });
    captionWatch = watch;
    window.addEventListener("pagehide", stop, true);
    document.addEventListener("enterpictureinpicture", attach, true);
    attach();
  };
  handlers.media = ({ action: asked, seconds, session: captionSession }) => {
    if (asked === "watchPictureInPictureCaptions") return watchPictureInPictureCaptions(captionSession);
    if (asked === "stopPictureInPictureCaptions") {
      if (captionWatch?.session === captionSession) captionWatch?.stop();
      return;
    }
    if (asked === "report") return refreshNowPlaying();
    const target = mediaCommandTarget(asked, pictureInPictureMedia(document), () => pickMedia() || playableMedia([...document.querySelectorAll("video,audio")]));
    if (!target) return;
    const { action, el } = target;
    const call = (name, details) => {
      const h = actions.get(name);
      if (!h) return false;
      h({ action: name, ...details });
      return true;
    };
    const askToSeek = (name, details, landsAt) => {
      const reported = timeline;
      if (!call(name, details)) return false;
      if (timeline && timeline === reported) restartTimelineClock(landsAt(timeline));
      return true;
    };
    const playing = session?.playbackState === "playing" || (el && !el.paused);
    if (action === "play" || action === "toggle") usedHere = true;
    switch (action) {
      case "play":
        call("play") || el?.play();
        break;
      case "pause":
        call("pause") || el?.pause();
        break;
      case "toggle":
        if (playing) call("pause") || el?.pause();
        else call("play") || el?.play();
        break;
      case "next":
        call("nexttrack");
        break;
      case "previous":
        call("previoustrack");
        break;
      case "seekBy": {
        const mediaAdvance = timeline && mediaAdvanceOf(el, timeline);
        const [how, details] = seekByCall(seconds, el, (name) => actions.has(name), timeline && timelineNow(timeline, mediaAdvance, performance.now())) || [];
        if (how === "currentTime") el.currentTime = details.seekTime;
        else if (how === "seekto") askToSeek(how, details, () => details.seekTime);
        else if (how) askToSeek(how, details, (reported) => clockPosition(reported.playbackRate, reported.clock, performance.now()) + seconds);
        break;
      }
      case "seekTo":
        if (!askToSeek("seekto", { seekTime: seconds }, () => seconds) && el) el.currentTime = seconds;
        break;
      case "stop":
        call("stop") || el?.pause();
        break;
      case "enterpictureinpicture":
        call("enterpictureinpicture");
        break;
      case "volume":
        if (el && typeof seconds === "number" && isFinite(seconds) && seconds >= 0 && seconds <= 1) {
          el.volume = seconds;
          if (seconds > 0 && el.muted) el.muted = false;
        }
        break;
    }
    refreshNowPlaying();
  };

  const fieldProviderKit = (env) => {
    const { document, send, guard, later, onReady, revealed, addListener, apply, FrameMutationObserver, setTimeout, addEventListener, requestAnimationFrame, isTop } = env;
    const { charCodeAt, promiseThen, imul, Detector, detect, toRGBA, Set, WeakSet, WeakMap } = env.intrinsics;
    const USERNAME_TOKEN = /(^|\s)(username|email|webauthn)(\s|$)/i;
    const ONE_TIME_CODE = /(^|\s)one-time-code(\s|$)/i;
    const USERNAME_HINT = /user|e-?mail|login|account/i;
    const OTPAUTH_PREFIXES = ["otpauth://", "otpauth-migration://"];
    const hasOwnToggle = (el) => {
      for (let n = el.parentElement, depth = 0; n && depth < 3 && n.querySelectorAll("input").length === 1; n = n.parentElement, depth++)
        for (const c of n.querySelectorAll('button, [role="button"], [aria-label], [title], [class*="eye" i], [class*="toggle" i]'))
          if (c !== el && /show|hide|reveal|toggle|visib|eye|peek|afficher|mostrar|anzeigen/i.test((c.getAttribute("aria-label") || "") + " " + (c.getAttribute("title") || "") + " " + (c.getAttribute("class") || "")))
            return true;
      return false;
    };
    const nearPassword = (el, shown) => {
      let scope = el.form;
      for (let n = el.parentElement, depth = 0; !scope && n && depth < 6; n = n.parentElement, depth++)
        if (n.querySelectorAll("input").length > 1) scope = n;
      return !!scope && (!!scope.querySelector('input[type="password"]') || (!!shown && scope.contains(shown)));
    };
    const loginFieldKind = (el, shown) => {
      if (!el || el.localName !== "input" || el.disabled || el.readOnly || el.hidden || el.type === "hidden") return null;
      const auto = el.getAttribute("autocomplete") || "";
      let kind = null;
      if (el.type === "password" || el === shown) kind = "password";
      else if (ONE_TIME_CODE.test(auto)) kind = "code";
      else if (el.type === "email" || USERNAME_TOKEN.test(auto)) kind = "username";
      else if (el.type === "text" || el.type === "tel") {
        const hints = [el.name, el.id, auto, el.getAttribute("placeholder") || ""].join(" ");
        if (USERNAME_HINT.test(hints) && nearPassword(el, shown)) kind = "username";
      }
      if (!kind || el.getBoundingClientRect().width < 80) return null;
      return kind;
    };
    const startsWithFolded = (text, prefix) => {
      if (text.length < prefix.length) return false;
      for (let i = 0; i < prefix.length; i++) {
        const code = apply(charCodeAt, text, [i]);
        const folded = code >= 65 && code <= 90 ? code + 32 : code;
        if (folded !== apply(charCodeAt, prefix, [i])) return false;
      }
      return true;
    };
    const verificationSetupURL = (raw) =>
      typeof raw === "string" && raw.length <= 2048 && (startsWithFolded(raw, OTPAUTH_PREFIXES[0]) || startsWithFolded(raw, OTPAUTH_PREFIXES[1])) ? raw : null;

    const SVG_NS = "http://www.w3.org/2000/svg";
    const KEY = [
      ["path", { d: "M5 4.4a3.6 3.6 0 1 0 0 7.2a3.6 3.6 0 1 0 0-7.2ZM4.2 6.9a1.1 1.1 0 1 1 0 2.2a1.1 1.1 0 1 1 0-2.2Z", fill: "currentColor", stroke: "none", "fill-rule": "evenodd" }],
      ["path", { d: "M8 7.1h5.6v1.8H8ZM10.6 8.9h1.5v1.9h-1.5ZM12.4 8.9h1.2v1.4h-1.2Z", fill: "currentColor", stroke: "none" }],
      ["path", { d: "M16.6 7.1l1.9 1.9 1.9-1.9", "stroke-width": "1.4" }],
    ];
    const KEY_BOX = { viewBox: "0 0 22 16", width: "26", height: "19", fill: "none", stroke: "currentColor", "stroke-width": "1.35", "stroke-linecap": "round", "stroke-linejoin": "round" };
    const KEY_CSS =
      "button{all:initial;box-sizing:border-box;display:flex;align-items:center;justify-content:center;border-radius:6px;cursor:default;opacity:1;transition:background-color .12s;background:color-mix(in srgb,currentColor 14%,transparent)}" +
      "button:hover{background:color-mix(in srgb,currentColor 22%,transparent)}button:active{background:color-mix(in srgb,currentColor 30%,transparent)}";
    const ON_DARK = "#ffffff";
    const ON_LIGHT = "#1d1d1f";
    const DARK_LUMINANCE = 0.179;
    const parseColor = (text) => {
      const m = typeof text === "string" ? /^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:\s*[,/]\s*([\d.]+%?))?\s*\)$/.exec(text) : null;
      if (!m) return null;
      const alpha = m[4] === undefined ? 1 : m[4].endsWith("%") ? parseFloat(m[4]) / 100 : parseFloat(m[4]);
      return { r: +m[1], g: +m[2], b: +m[3], a: alpha };
    };
    const luminance = ({ r, g, b }) => {
      const linear = (c) => ((c /= 255) <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4));
      return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    };
    const readColor = (css) => parseColor(css) || (toRGBA ? toRGBA(css) : null);
    const badgeInk = (backgrounds, text, pageIsDark) => {
      for (const background of backgrounds) {
        const c = readColor(background);
        if (c && c.a >= 0.5) return luminance(c) < DARK_LUMINANCE ? ON_DARK : ON_LIGHT;
      }
      const ink = readColor(text);
      if (ink && ink.a >= 0.5) return luminance(ink) > 0.5 ? ON_DARK : ON_LIGHT;
      return (typeof pageIsDark === "function" ? pageIsDark() : pageIsDark) ? ON_DARK : ON_LIGHT;
    };
    const pageIsDark = () => {
      try {
        const scheme = getComputedStyle(document.documentElement).colorScheme || "";
        const dark = /\bdark\b/.test(scheme), light = /\blight\b/.test(scheme);
        if (dark !== light) return dark;
        const body = document.body ? readColor(getComputedStyle(document.body).color) : null;
        if (body && body.a >= 0.5) return luminance(body) > 0.5;
        return !!(typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches);
      } catch {
        return false;
      }
    };
    const fieldInk = (field, cs) => {
      const backgrounds = [cs.backgroundColor];
      for (let n = field.parentElement, depth = 0; n && depth < 12; n = n.parentElement, depth++) backgrounds.push(getComputedStyle(n).backgroundColor);
      return badgeInk(backgrounds, cs.color, pageIsDark);
    };
    const KEY_ASPECT = 1.4;
    const HINT_GAP = 8;
    const HINT_HEIGHT = 28;
    const HINT_LABEL = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/;
    const HINT_CSS =
      ".chip{all:initial;box-sizing:border-box;display:flex;align-items:center;gap:6px;padding:5px 5px 5px 10px;border-radius:8px;background:#1f2328;color:#f0f6fc;border:1px solid rgba(255,255,255,.14);font:500 12.5px/18px -apple-system,BlinkMacSystemFont,system-ui,sans-serif;white-space:nowrap;box-shadow:0 6px 18px rgba(0,0,0,.35);pointer-events:none}" +
      "b{font-weight:650;background:rgba(255,255,255,.14);padding:0 6px;border-radius:5px}" +
      "button{all:initial;pointer-events:auto;cursor:default;width:18px;height:18px;border-radius:5px;display:flex;align-items:center;justify-content:center;color:#9198a1;font:15px/1 -apple-system,system-ui,sans-serif}button:hover{background:rgba(255,255,255,.12);color:#f0f6fc}";
    const KEY_REPEAT_MS = 600;
    const QR_MIN = 64;
    const QR_MAX = 640;
    const QR_DETECTIONS = 12;
    const QR_CANVAS_SCANS = 3;
    const QR_CANVAS_RETRY_MS = 1500;
    const LINKS_PER_SCAN = 8;
    const FRAME_DEPTH = 4;

    let config = null;
    let listening = false;
    let keyField = null;
    let keyKind = null;
    let keyHost = null;
    let hintHost = null;
    let hintText = null;
    let hintClose = null;
    let hintField = null;
    let hintSide = "below";
    let hintLabel = "";
    let keyButton = null;
    let keyClickedAt = -Infinity;
    let reportedFocus;
    let focusSeq = 0;
    let observer = null;
    let qrDetector = null;
    let qrDetections = 0;
    let qrChecked = new WeakMap();
    let qrCanvasScans = new WeakMap();
    let found = new Set();
    const typed = new WeakSet();
    const watchedDocuments = new WeakSet();

    const findsCodes = () => !!config && config.codeSetup && isTop;
    const wants = (kind) => !!config && (kind === "code" ? config.oneTimeCode : kind ? config.login : false);
    const svgElement = (tag, attributes) => {
      const el = document.createElementNS(SVG_NS, tag);
      for (const name of Object.keys(attributes)) el.setAttribute(name, attributes[name]);
      return el;
    };
    const trailingRect = (field) => {
      const r = field.getBoundingClientRect();
      const cs = getComputedStyle(field);
      const size = Math.min(24, Math.max(18, r.height - 8));
      const width = Math.round(size * KEY_ASPECT);
      const rtl = cs.direction === "rtl";
      const inset = Math.max(4, Math.min(10, parseFloat(rtl ? cs.paddingLeft : cs.paddingRight) || 4));
      const border = parseFloat(rtl ? cs.borderLeftWidth : cs.borderRightWidth) || 0;
      return { left: rtl ? r.left + border + inset : r.right - border - inset - width, top: r.top + (r.height - size) / 2, size, width, color: fieldInk(field, cs) };
    };
    const hideHint = () => {
      if (hintHost) hintHost.style.display = "none";
      hintField = null;
    };
    const hideKey = () => {
      if (keyHost) keyHost.style.display = "none";
      keyField = keyKind = null;
      hideHint();
    };
    const placeHint = () => {
      if (!hintHost || !hintField || hintField !== keyField) return;
      const { left, top, size, width } = (env.keyRect || trailingRect)(keyField);
      const height = (hintHost.getBoundingClientRect && hintHost.getBoundingClientRect().height) || HINT_HEIGHT;
      const hintWidth = (hintHost.getBoundingClientRect && hintHost.getBoundingClientRect().width) || 0;
      hintHost.style.left = Math.max(4, left + width - hintWidth) + "px";
      hintHost.style.top = (hintSide === "above" ? Math.max(4, top - HINT_GAP - height) : top + size + HINT_GAP) + "px";
    };
    const makeHint = () => {
      if (env.makeHint) return env.makeHint();
      const host = document.createElement("ardia-field-provider-hint");
      host.style.cssText = "all:initial;position:fixed;z-index:2147483647;display:none;";
      const root = host.attachShadow({ mode: "closed" });
      const style = document.createElement("style");
      style.textContent = HINT_CSS;
      root.appendChild(style);
      const chip = document.createElement("div");
      chip.className = "chip";
      const text = document.createElement("span");
      const close = document.createElement("button");
      close.type = "button";
      close.tabIndex = -1;
      close.textContent = "\u00d7";
      chip.appendChild(text);
      chip.appendChild(close);
      root.appendChild(chip);
      return { host, text, close };
    };
    const showHint = (state) => {
      const label = state && typeof state.label === "string" ? state.label : "";
      if (!config || !keyField || !keyHost || keyHost.style.display !== "block" || !HINT_LABEL.test(label)) return hideHint();
      if (!hintHost || !hintHost.isConnected) {
        ({ host: hintHost, text: hintText, close: hintClose } = makeHint());
        hintClose.setAttribute("aria-label", "Close");
        apply(addListener, hintClose, ["mousedown", (e) => e.preventDefault()]);
        apply(addListener, hintClose, [
          "click",
          guard((e) => {
            e.preventDefault();
            e.stopPropagation();
            if (!e.isTrusted || !hintField) return;
            hideHint();
            send("fieldProviderHint", { state: "dismissed" });
          }),
        ]);
        document.documentElement.appendChild(hintHost);
      }
      const side = state.side === "above" ? "above" : "below";
      if (hintField === keyField && hintHost.style.display === "block" && hintLabel === label && hintSide === side) return placeHint();
      hintLabel = label;
      const bold = document.createElement("b");
      bold.textContent = label;
      hintText.replaceChildren("Type ", bold, " in Passwords to find this site");
      hintSide = side;
      hintField = keyField;
      hintHost.style.display = "block";
      placeHint();
      send("fieldProviderHint", { state: "shown" });
    };
    const placeKey = () => {
      if (!keyHost || !keyField) return;
      const { left, top, size, width, color } = (env.keyRect || trailingRect)(keyField);
      keyHost.style.left = left + "px";
      keyHost.style.top = top + "px";
      keyButton.style.width = width + "px";
      keyButton.style.height = size + "px";
      keyButton.style.color = color;
    };
    const makeKey = () => {
      if (env.makeKey) return env.makeKey();
      const host = document.createElement("ardia-field-provider");
      host.style.cssText = "all:initial;position:fixed;z-index:2147483647;display:none;";
      const root = host.attachShadow({ mode: "closed" });
      const style = document.createElement("style");
      style.textContent = KEY_CSS;
      root.appendChild(style);
      const button = document.createElement("button");
      button.type = "button";
      button.tabIndex = -1;
      const svg = svgElement("svg", KEY_BOX);
      for (const [tag, attributes] of KEY) svg.appendChild(svgElement(tag, attributes));
      button.appendChild(svg);
      root.appendChild(button);
      return { host, button };
    };
    const ensureKey = () => {
      if (keyHost && keyHost.isConnected) return;
      ({ host: keyHost, button: keyButton } = makeKey());
      keyButton.title = "Passwords";
      keyButton.setAttribute("aria-label", "Fill from Passwords");
      apply(addListener, keyButton, ["mousedown", (e) => e.preventDefault()]);
      apply(addListener, keyButton, [
        "click",
        guard((e) => {
          e.preventDefault();
          e.stopPropagation();
          if (!e.isTrusted || !config || !keyKind || !keyField || !wants(keyKind)) return;
          const box = (env.keyRect || trailingRect)(keyField);
          if (!(e.clientX >= box.left - 2 && e.clientX <= box.left + box.width + 2 && e.clientY >= box.top - 2 && e.clientY <= box.top + box.size + 2)) return;
          if (e.timeStamp - keyClickedAt < KEY_REPEAT_MS) return;
          keyClickedAt = e.timeStamp;
          send("fieldProvider", { field: keyKind, generation: config.generation });
        }),
      ]);
      document.documentElement.appendChild(keyHost);
    };
    const updateKey = guard(() => {
      if (!config) return hideKey();
      const el = document.activeElement;
      const kind = loginFieldKind(el, revealed());
      if (!kind || !wants(kind)) return hideKey();
      if (el.value && typed.has(el)) return hideKey();
      if (kind === "password" && keyField !== el && hasOwnToggle(el)) return hideKey();
      ensureKey();
      keyField = el;
      keyKind = kind;
      keyHost.style.display = "block";
      if (hintField && hintField !== el) hideHint();
      placeKey();
      placeHint();
    });

    const watchDocument = (doc) => {
      if (watchedDocuments.has(doc)) return;
      watchedDocuments.add(doc);
      apply(addListener, doc, ["focusin", focusGained, true]);
      apply(addListener, doc, ["focusout", focusLost, true]);
    };
    const deepActive = (doc, depth) => {
      const el = doc.activeElement;
      if (!el || (el.localName !== "iframe" && el.localName !== "frame") || depth >= FRAME_DEPTH) return el;
      let inner = null;
      try {
        inner = el.contentDocument;
      } catch {}
      if (!inner) return null;
      watchDocument(inner);
      return deepActive(inner, depth + 1);
    };
    const sendFocus = (field, query) => {
      reportedFocus = field;
      focusSeq++;
      send("fieldFocus", query ? { field, seq: focusSeq, generation: config.generation, query } : { field, seq: focusSeq, generation: config.generation });
    };
    const reportFocus = guard(() => {
      if (!isTop || !config) return;
      const kind = loginFieldKind(deepActive(document, 0), revealed());
      const field = wants(kind) ? kind : null;
      if (field !== reportedFocus) sendFocus(field);
    });
    const reportFocusSoon = later(reportFocus, 0);
    const focusQuery = guard((query) => {
      if (!isTop || !config || typeof query !== "string" || !query || query.length > 64) return;
      const kind = loginFieldKind(deepActive(document, 0), revealed());
      sendFocus(wants(kind) ? kind : null, query);
    });
    const focusGained = () => {
      if (!config) return;
      reportFocus();
      reportFocusSoon();
    };
    const focusLost = guard(() => {
      if (!config) return;
      if (reportedFocus !== null) sendFocus(null);
      reportFocusSoon();
    });
    const codeKey = (url) => {
      let hash = 0x811c9dc5;
      for (let i = 0; i < url.length; i++) hash = imul(hash ^ apply(charCodeAt, url, [i]), 0x01000193);
      return (hash >>> 0).toString(16) + ":" + url.length.toString(36);
    };

    const noteInput = guard((e) => {
      const el = e.target;
      if (!el || el.localName !== "input") return;
      if (!el.value) typed.delete(el);
      else if (e.isTrusted) typed.add(el);
      if (config) updateKey();
    });
    const qrCandidate = (el) => {
      if (el.localName === "img" && !el.complete) return "later";
      if (el.localName === "img" ? el.naturalWidth < QR_MIN : el.localName !== "canvas") return "never";
      const r = el.getBoundingClientRect();
      if (r.width < QR_MIN || r.height < QR_MIN || r.width > QR_MAX || r.height > QR_MAX) return "later";
      const ratio = r.width / r.height;
      if (ratio < 0.8 || ratio > 1.25) return "later";
      return !el.checkVisibility || el.checkVisibility({ opacityProperty: true, visibilityProperty: true }) ? "yes" : "later";
    };
    const forgetFound = () => {
      found = new Set();
      qrChecked = new WeakMap();
      qrCanvasScans = new WeakMap();
      qrDetections = 0;
    };
    const noteCode = (raw, generation) => {
      const url = verificationSetupURL(raw);
      if (!url || !findsCodes() || config.generation !== generation) return false;
      const key = codeKey(url);
      if (found.has(key)) return true;
      found.add(key);
      send("verificationCode", { url, generation });
      return true;
    };
    const scanLinks = guard(() => {
      if (!findsCodes()) return;
      let seen = 0;
      for (const link of document.querySelectorAll('a[href^="otpauth" i]')) {
        if (++seen > LINKS_PER_SCAN) return;
        noteCode(link.getAttribute("href"), config.generation);
      }
    });
    const scanQR = guard(() => {
      if (!findsCodes() || !Detector || document.visibilityState !== "visible" || !document.querySelector("input")) return;
      const generation = config.generation;
      for (const el of document.querySelectorAll("img, canvas")) {
        if (qrDetections >= QR_DETECTIONS) return;
        const canvas = el.localName === "canvas";
        const src = el.currentSrc || el.src || "";
        if (canvas ? (qrCanvasScans.get(el) ?? 0) >= QR_CANVAS_SCANS : qrChecked.get(el) === src) continue;
        const candidate = qrCandidate(el);
        if (!canvas && candidate !== "later") qrChecked.set(el, src);
        if (candidate !== "yes") continue;
        qrDetections++;
        if (canvas) qrCanvasScans.set(el, (qrCanvasScans.get(el) ?? 0) + 1);
        if (!qrDetector) qrDetector = new Detector({ formats: ["qr_code"] });
        const scans = qrCanvasScans;
        apply(promiseThen, apply(detect, qrDetector, [el]), [
          guard((codes) => {
            let accepted = false;
            for (let i = 0; i < codes.length; i++) if (noteCode(codes[i] && codes[i].rawValue, generation)) accepted = true;
            if (canvas && accepted) scans.set(el, QR_CANVAS_SCANS);
            else if (canvas && scans.get(el) < QR_CANVAS_SCANS) setTimeout(scanSoon, QR_CANVAS_RETRY_MS);
          }),
          () => {},
        ]);
      }
    });
    const scan = () => {
      scanLinks();
      scanQR();
    };
    const scanSoon = later(scan, 400);
    const listen = () => {
      if (listening) return;
      listening = true;
      if (isTop) {
        watchDocument(document);
        addEventListener("focus", focusGained, true);
        addEventListener("blur", focusLost, true);
        document.addEventListener("focusin", () => findsCodes() && scanSoon(), true);
        document.addEventListener("load", (e) => findsCodes() && e.target && e.target.localName === "img" && scanSoon(), true);
        document.addEventListener("visibilitychange", () => findsCodes() && scanSoon());
        addEventListener("pageshow", (e) => e.isTrusted && e.persisted && forgetFound());
      }
      document.addEventListener("focusin", updateKey, true);
      document.addEventListener(
        "focusout",
        guard((e) => {
          if (config) setTimeout(() => document.activeElement !== e.target && updateKey(), 0);
        }),
        true,
      );
      document.addEventListener("input", noteInput, true);
      addEventListener("scroll", () => keyField && requestAnimationFrame(() => (placeKey(), placeHint())), { passive: true, capture: true });
      addEventListener("resize", () => keyField && requestAnimationFrame(() => (placeKey(), placeHint())));
      addEventListener("pagehide", hideHint);
    };
    const stopScanning = () => {
      if (observer) observer.disconnect();
      observer = null;
    };
    const configure = (state) => {
      const next =
        state && typeof state === "object"
          ? { login: state.login === true, oneTimeCode: state.oneTimeCode === true, codeSetup: state.codeSetup === true, generation: typeof state.generation === "number" ? state.generation : 0 }
          : null;
      const previous = config;
      config = next && (next.login || next.oneTimeCode || next.codeSetup) ? next : null;
      if (!config) {
        hideKey();
        stopScanning();
        found = new Set();
        reportedFocus = undefined;
        return;
      }
      if (!previous || previous.generation !== config.generation) {
        found = new Set();
        qrChecked = new WeakMap();
        qrCanvasScans = new WeakMap();
        qrDetections = 0;
        reportedFocus = undefined;
      }
      listen();
      if (!findsCodes()) stopScanning();
      else {
        if (!observer && FrameMutationObserver) {
          observer = new FrameMutationObserver(scanSoon);
          observer.observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ["src", "href", "class", "style", "hidden"] });
        }
        onReady(scan);
      }
      updateKey();
      reportedFocus = undefined;
      reportFocus();
    };
    return { configure, focusQuery, hint: guard((state) => (state ? showHint(state) : hideHint())), badgeInk, hasOwnToggle, loginFieldKind, verificationSetupURL, codeKey, rememberedCodes: () => found.size };
  };
  const fieldProviderIntrinsics = (scope) => {
    const call = Reflect.apply;
    const describe = Object.getOwnPropertyDescriptor;
    const accessor = (proto, name, kind) => (proto && describe(proto, name) ? describe(proto, name)[kind] : undefined);
    const Offscreen = scope.OffscreenCanvas;
    const pen = scope.OffscreenCanvasRenderingContext2D && scope.OffscreenCanvasRenderingContext2D.prototype;
    const getContext = Offscreen && Offscreen.prototype.getContext;
    const setFill = accessor(pen, "fillStyle", "set");
    const clearRect = pen && pen.clearRect;
    const fillRect = pen && pen.fillRect;
    const getImageData = pen && pen.getImageData;
    const pixelBytes = accessor(scope.ImageData && scope.ImageData.prototype, "data", "get");
    const painted = !!(Offscreen && getContext && setFill && clearRect && fillRect && getImageData && pixelBytes);
    let context = null;
    const toRGBA = (css) => {
      if (!painted || typeof css !== "string" || !css || css.length > 200) return null;
      try {
        if (!context) context = call(getContext, new Offscreen(1, 1), ["2d", { willReadFrequently: true }]);
        call(clearRect, context, [0, 0, 1, 1]);
        call(setFill, context, ["rgba(0, 0, 0, 0)"]);
        call(setFill, context, [css]);
        call(fillRect, context, [0, 0, 1, 1]);
        const bytes = call(pixelBytes, call(getImageData, context, [0, 0, 1, 1]), []);
        return { r: bytes[0], g: bytes[1], b: bytes[2], a: bytes[3] / 255 };
      } catch {
        return null;
      }
    };
    const Detector = typeof scope.BarcodeDetector === "function" ? scope.BarcodeDetector : null;
    const detect = Detector && Detector.prototype ? Detector.prototype.detect : null;
    return {
      Set,
      WeakSet,
      WeakMap,
      charCodeAt: String.prototype.charCodeAt,
      promiseThen: Promise.prototype.then,
      imul: Math.imul,
      Detector: typeof detect === "function" ? Detector : null,
      detect,
      toRGBA,
    };
  };
  const nativeMutationObserver = window.MutationObserver;
  const nativeAddListener = EventTarget.prototype.addEventListener;
  const fieldIntrinsics = fieldProviderIntrinsics(window);
  const fieldEnvironment = {
    document,
    send,
    guard,
    later,
    onReady,
    revealed: () => revealedField,
    addListener: nativeAddListener,
    apply,
    FrameMutationObserver: nativeMutationObserver,
    setTimeout,
    addEventListener,
    requestAnimationFrame,
    isTop,
    intrinsics: fieldIntrinsics,
  };
  let fieldProviders;
  const getFieldProviders = () => (fieldProviders ??= fieldProviderKit(fieldEnvironment));
  handlers.fieldProvider = (state) => {
    if (state || fieldProviders) getFieldProviders().configure(state);
  };
  handlers.fieldFocusQuery = (message) => fieldProviders?.focusQuery(message && message.query);
  handlers.fieldProviderHint = (state) => fieldProviders?.hint(state);
  const { addEventListener: listen, removeEventListener: unlisten } = EventTarget.prototype;
  const typedByUser = new WeakSet();
  let revealedField = null;
  let eyeField = null;
  let eyeHost = null;
  let eyeButton = null;
  const isPassword = (el) => el.type === "password" || el === revealedField;
  const EYE =
    '<svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"><path d="M1.5 8s2.4-4.5 6.5-4.5S14.5 8 14.5 8s-2.4 4.5-6.5 4.5S1.5 8 1.5 8Z"/><circle cx="8" cy="8" r="2.1"/></svg>';
  const EYE_SLASH =
    '<svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"><path d="M6.2 3.8A6.6 6.6 0 0 1 8 3.5c4.1 0 6.5 4.5 6.5 4.5a11 11 0 0 1-1.7 2.2M4.3 4.9C2.5 6.1 1.5 8 1.5 8s2.4 4.5 6.5 4.5c1.2 0 2.3-.4 3.2-.9"/><path d="M6.6 6.6a2.1 2.1 0 0 0 2.8 2.8"/><path d="M2 2l12 12"/></svg>';
  const placeEye = () => {
    if (!eyeHost || !eyeField) return;
    const r = eyeField.getBoundingClientRect();
    const cs = getComputedStyle(eyeField);
    const size = Math.min(24, Math.max(18, r.height - 8));
    const rtl = cs.direction === "rtl";
    const inset = Math.max(4, Math.min(10, parseFloat(rtl ? cs.paddingLeft : cs.paddingRight) || 4));
    const border = parseFloat(rtl ? cs.borderLeftWidth : cs.borderRightWidth) || 0;
    eyeHost.style.left = (rtl ? r.left + border + inset : r.right - border - inset - size) + "px";
    eyeHost.style.top = r.top + (r.height - size) / 2 + "px";
    eyeButton.style.width = eyeButton.style.height = size + "px";
    eyeButton.style.color = cs.color;
  };
  const hideEye = () => {
    if (eyeHost) eyeHost.style.display = "none";
    eyeField = null;
  };
  const conceal = () => {
    const el = revealedField;
    if (!el) return;
    revealedField = null;
    if (el.type === "text") el.type = "password";
    if (eyeButton) eyeButton.innerHTML = EYE;
    syncEyeInput();
  };
  const ensureEye = () => {
    if (eyeHost && eyeHost.isConnected) return;
    eyeHost = document.createElement("ardia-reveal");
    eyeHost.style.cssText = "all:initial;position:fixed;z-index:2147483647;display:none;";
    const root = eyeHost.attachShadow({ mode: "closed" });
    root.innerHTML =
      "<style>button{all:initial;box-sizing:border-box;display:flex;align-items:center;justify-content:center;border-radius:5px;cursor:default;opacity:.55;transition:opacity .12s,background-color .12s}" +
      "button:hover{opacity:.85;background:color-mix(in srgb,currentColor 9%,transparent)}button:active{background:color-mix(in srgb,currentColor 16%,transparent)}</style>" +
      '<button type="button" tabindex="-1"></button>';
    eyeButton = root.querySelector("button");
    eyeButton.innerHTML = EYE;
    eyeButton.addEventListener("mousedown", (e) => e.preventDefault());
    eyeButton.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      const el = eyeField;
      if (!el) return;
      const [start, end] = [el.selectionStart, el.selectionEnd];
      if (revealedField === el) conceal();
      else {
        revealedField = el;
        el.type = "text";
        eyeButton.innerHTML = EYE_SLASH;
      }
      eyeButton.title = revealedField ? "Hide password" : "Show password";
      el.focus();
      try {
        el.setSelectionRange(start, end);
      } catch {}
    });
    eyeButton.title = "Show password";
    document.documentElement.appendChild(eyeHost);
  };
  const updateEye = guard(() => {
    const el = document.activeElement;
    const show = el instanceof HTMLInputElement && isPassword(el) && el.value && typedByUser.has(el) && el.getBoundingClientRect().width >= 80;
    if (!show) {
      hideEye();
      if (!(el instanceof HTMLInputElement && isPassword(el)) && !revealedField) setEyeListeners(false);
      return;
    }
    if (eyeField !== el && getFieldProviders().hasOwnToggle(el)) return hideEye();
    setEyeListeners(true);
    ensureEye();
    eyeField = el;
    eyeHost.style.display = "block";
    placeEye();
  });
  let eyeListening = false;
  let eyeInputListening = false;
  const setEyeInputListener = (on) => {
    if (on === eyeInputListening) return;
    eyeInputListening = on;
    apply(on ? listen : unlisten, window, ["input", onEyeInput, true]);
  };
  const syncEyeInput = () => {
    if (revealedField && revealedField.isConnected === false) conceal();
    if (eyeField && eyeField.isConnected === false) hideEye();
    const active = document.activeElement;
    const focused = active instanceof HTMLInputElement;
    if (!eyeField && !revealedField && !(focused && isPassword(active))) setEyeListeners(false);
    setEyeInputListener(focused || !!eyeField || !!revealedField);
  };
  const onEyeInput = guard((e) => {
    const el = e.target;
    if (!(el instanceof HTMLInputElement) || !isPassword(el)) {
      if (!(el instanceof HTMLInputElement) || el !== document.activeElement) syncEyeInput();
      return;
    }
    setEyeListeners(true);
    if (!el.value) typedByUser.delete(el);
    else if (e.isTrusted) typedByUser.add(el);
    updateEye();
  });
  const onEyeFocusOut = guard((e) => {
    if (!eyeField && !revealedField && !(e.target instanceof HTMLInputElement && isPassword(e.target))) {
      setEyeListeners(false);
      return;
    }
    setTimeout(() => {
      if (document.activeElement === e.target) return;
      if (revealedField === e.target) conceal();
      updateEye();
      syncEyeInput();
    }, 0);
  });
  const onEyeKeyDown = (e) => revealedField && e.key === "Enter" && conceal();
  const onEyeClick = (e) => {
    if (!revealedField || !eyeHost) return;
    const b = e.target.closest && e.target.closest('button, input[type="submit"], [role="button"]');
    if (b && !eyeHost.contains(b)) conceal();
  };
  const onEyeScroll = () => eyeField && requestAnimationFrame(placeEye);
  const onEyeResize = () => eyeField && requestAnimationFrame(placeEye);
  const setEyeListeners = (on) => {
    if (on === eyeListening) return;
    eyeListening = on;
    const method = on ? listen : unlisten;
    apply(method, document, ["keydown", onEyeKeyDown, true]);
    apply(method, document, ["click", onEyeClick, true]);
    apply(method, window, ["scroll", onEyeScroll, { passive: true, capture: true }]);
    apply(method, window, ["resize", onEyeResize]);
  };
  if (typeof HTMLInputElement === "function") syncEyeInput();
  addEventListener("submit", conceal, true);
  addEventListener("pagehide", conceal, true);
  addEventListener(
    "focusin",
    guard(() => {
      syncEyeInput();
      if (eyeListening || (eyeInputListening && isPassword(document.activeElement))) updateEye();
    }),
    true,
  );
  addEventListener(
    "focusout",
    guard((e) => {
      if (eyeListening) onEyeFocusOut(e);
      if (eyeInputListening) syncEyeInput();
    }),
    true,
  );

  let pageNotification = null;
  const installNotifications = () => {
    const NativeNotification = window.Notification;
    if (!NativeNotification || NativeNotification === pageNotification) return !!NativeNotification;
    const pageNotifications = new WeakSet();
    const live = new Map();
    let seq = 0;
    const show = (title, options, fire) => {
      options = options || {};
      const id = frame + ":" + ++seq;
      const icon = options.icon ? absolute(String(options.icon)) : null;
      if (options.tag)
        for (const [otherId, n] of live)
          if (n.tag === String(options.tag)) {
            live.delete(otherId);
            n._fire("close");
          }
      send("notification", {
        id,
        title: String(title),
        body: options.body == null ? "" : String(options.body),
        icon,
        tag: options.tag == null ? "" : String(options.tag),
        silent: !!options.silent,
        requireInteraction: !!options.requireInteraction,
      });
      return id;
    };
    class PageNotification extends EventTarget {
      constructor(title, options) {
        if (arguments.length < 1) throw new TypeError("Failed to construct 'Notification': 1 argument required, but only 0 present.");
        super();
        pageNotifications.add(this);
        options = options || {};
        const fields = { title: String(title), body: String(options.body ?? ""), tag: String(options.tag ?? ""),
          icon: String(options.icon ?? ""), data: options.data ?? null, silent: !!options.silent,
          requireInteraction: !!options.requireInteraction, dir: options.dir || "auto", lang: options.lang || "" };
        for (const [k, v] of Object.entries(fields)) Object.defineProperty(this, k, { value: v, enumerable: true });
        this.onclick = this.onshow = this.onclose = this.onerror = null;
        Object.defineProperty(this, "_fire", {
          value: (type) => {
            const event = new Event(type, { cancelable: type === "click" });
            const handler = this["on" + type];
            if (typeof handler === "function") guard(handler).call(this, event);
            this.dispatchEvent(event);
            return event;
          },
        });
        if (NativeNotification.permission !== "granted") {
          setTimeout(() => this._fire("error"), 0);
          return;
        }
        const id = show(title, options);
        live.set(id, this);
        Object.defineProperty(this, "_id", { value: id });
        setTimeout(() => this._fire("show"), 0);
      }
    }
    const closeNotification = (n) => {
      if (!n._id || !live.has(n._id)) return;
      live.delete(n._id);
      send("notificationClose", { id: n._id });
      setTimeout(() => n._fire("close"), 0);
    };
    const nativeClose = NativeNotification.prototype.close;
    Object.defineProperty(PageNotification.prototype, "close", {
      value: asNative(nativeClose, (target, self, args) => (pageNotifications.has(self) ? closeNotification(self) : apply(target, self, args))),
      writable: true,
      enumerable: true,
      configurable: true,
    });
    for (const key of ["permission", "maxActions", "requestPermission"]) {
      const native = Object.getOwnPropertyDescriptor(NativeNotification, key);
      if (native) Object.defineProperty(PageNotification, key, native);
    }
    Object.defineProperty(PageNotification, "name", { value: "Notification" });
    Object.defineProperty(PageNotification, "length", { value: 1 });
    pageNotification = asNative(PageNotification, () => {
      throw new TypeError("Failed to construct 'Notification': Please use the 'new' operator, this DOM object constructor cannot be called as a function.");
    });
    Object.defineProperty(PageNotification.prototype, "constructor", { value: pageNotification, writable: true, configurable: true });
    window.Notification = pageNotification;
    const Registration = window.ServiceWorkerRegistration;
    const nativeShow = Registration && Registration.prototype.showNotification;
    const activeWorker = nativeShow && Object.getOwnPropertyDescriptor(Registration.prototype, "active");
    if (nativeShow && activeWorker && activeWorker.get) {
      Registration.prototype.showNotification = asNative(nativeShow, (target, self, args) => {
        let worker = null;
        try {
          worker = apply(activeWorker.get, self, []);
        } catch (e) {
          return apply(target, self, args);
        }
        if (!worker || args.length < 1 || NativeNotification.permission !== "granted") return apply(target, self, args);
        show(args[0], args[1]);
        return Promise.resolve();
      });
    }
    handlers.notification = ({ id, action }) => {
      const n = live.get(id);
      if (!n) return;
      if (action === "click") {
        const event = n._fire("click");
        if (!event.defaultPrevented) window.focus();
      } else {
        live.delete(id);
        n._fire("close");
      }
    };
    return true;
  };
  if (!installNotifications()) queueMicrotask(() => installNotifications() || setTimeout(installNotifications, 0));

  if (isTop && window.isSecureContext && window.Navigator) {
    const navigatorProto = window.Navigator.prototype;
    const PromiseType = Promise;
    const { reject: promiseReject, resolve: promiseResolve } = Promise;
    const promiseThen = Promise.prototype.then;
    const { trunc } = Math;
    const MAX_BADGE = 9007199254740991;
    const badgeCount = (contents) => {
      if (contents === undefined) return null;
      const n = trunc(+contents);
      if (!isFinite(n)) throw new TypeError("Failed to execute 'setAppBadge' on 'Navigator': Value is not of type 'unsigned long long'.");
      if (n < 0 || n > MAX_BADGE) throw new TypeError("Failed to execute 'setAppBadge' on 'Navigator': Value is outside the 'unsigned long long' value range.");
      return n === 0 ? 0 : n;
    };
    const ignore = () => {};
    const BADGE_GAP_MS = 250;
    const clock = Date.now;
    let shownBadge;
    let nextBadge;
    let sentAt = -Infinity;
    let queued = false;
    const sendBadge = () => {
      queued = false;
      if (nextBadge === shownBadge) return;
      shownBadge = nextBadge;
      sentAt = clock();
      send("appBadge", nextBadge === null ? { flag: true } : { count: nextBadge });
    };
    const noteBadge = (count) => {
      nextBadge = count;
      if (queued) return;
      const wait = sentAt + BADGE_GAP_MS - clock();
      if (wait <= 0) return sendBadge();
      queued = true;
      setTimeout(guard(sendBadge), wait);
    };
    const afterChrome = (result, count) => {
      if (result && typeof result === "object") guard(() => apply(promiseThen, result, [() => noteBadge(count), ignore]))();
      return result;
    };
    const install = (name, native, run) =>
      typeof native === "function"
        ? (navigatorProto[name] = asNative(native, (target, self, args) => (self === navigator ? run(target, self, args) : apply(target, self, args))))
        : Object.defineProperty(navigatorProto, name, {
            value: {
              [name]() {
                if (this !== navigator) return apply(promiseReject, PromiseType, [new TypeError("Illegal invocation")]);
                return run(null, this, arguments);
              },
            }[name],
            writable: true,
            enumerable: true,
            configurable: true,
          });
    install("setAppBadge", navigatorProto.setAppBadge, (target, self, args) => {
      let count;
      try {
        count = badgeCount(args[0]);
      } catch (e) {
        return apply(promiseReject, PromiseType, [e]);
      }
      if (!target) return afterChrome(apply(promiseResolve, PromiseType, []), count);
      return afterChrome(apply(target, self, count === null ? [] : [count]), count);
    });
    install("clearAppBadge", navigatorProto.clearAppBadge, (target, self) =>
      afterChrome(target ? apply(target, self, []) : apply(promiseResolve, PromiseType, []), 0),
    );
  }
  const PO = window.PerformanceObserver;
  const disconnect = PO && PO.prototype.disconnect;
  const raf = window.requestAnimationFrame;
  const dateNow = Date.now;
  const timeOrigin = performance.timeOrigin;
  let fieldTiming = null;
  const setFieldTiming = (on) => {
    if (!isTop || !on === !fieldTiming) return;
    if (!on) {
      fieldTiming.live = false;
      try {
        if (fieldTiming.observer) apply(disconnect, fieldTiming.observer, []);
      } catch (e) {}
      apply(unlisten, document, ["visibilitychange", fieldTiming.onVisibility]);
      fieldTiming = null;
      return;
    }
    const state = (fieldTiming = { live: true, observer: null, onVisibility: null });
    const report = (data) => state.live && send("perf", data);
    try {
      state.observer = new PO((list) => {
        for (const e of list.getEntries()) if (e.name === "first-contentful-paint") report({ fcp: timeOrigin + e.startTime });
      });
      state.observer.observe({ type: "paint", buffered: true });
    } catch (e) {}
    state.onVisibility = () => {
      if (!state.live || document.visibilityState !== "visible") return;
      apply(raf, window, [() => apply(raf, window, [() => report({ shown: apply(dateNow, Date, []) })])]);
    };
    apply(listen, document, ["visibilitychange", state.onVisibility]);
  };
  handlers.fieldTiming = (message) => setFieldTiming(!!(message && message.on));
  let firstPaintObserver = null;
  handlers.firstPaint = () => {
    if (!isTop || firstPaintObserver) return;
    let sent = false;
    const painted = (loaded) => {
      if (sent) return;
      sent = true;
      send("firstPaint", { url: location.href, loaded: !!loaded });
    };
    const afterFrames = () => apply(raf, window, [() => apply(raf, window, [() => painted(true)])]);
    if (document.readyState === "complete") afterFrames();
    else apply(listen, window, ["load", afterFrames, { once: true }]);
    try {
      firstPaintObserver = new PO((list) => {
        for (const e of list.getEntries())
          if (e.name === "first-contentful-paint") {
            apply(disconnect, firstPaintObserver, []);
            return painted();
          }
      });
      firstPaintObserver.observe({ type: "paint", buffered: true });
    } catch (e) {
      firstPaintObserver = true;
      onReady(() => apply(raf, window, [() => painted(true)]));
    }
  };
  handlers.wakeFrames = () => apply(raf, window, [() => {}]);

  const pauseUnasked = (media, activated) => {
    if (activated) return 0;
    let paused = 0;
    for (const m of media) {
      let playing = false;
      try {
        playing = !!m && !apply(pausedState, m, []);
      } catch (e) {}
      if (!playing) continue;
      apply(pauseMedia, m, []);
      paused++;
    }
    return paused;
  };

  let peekKey = null;
  let splitKey = null;
  let peekTrace = false;
  let peekOtherSites = false;
  handlers.peekConfig = (config) => {
    peekKey = config && (config.modifier === "alt" || config.modifier === "shift") ? config.modifier : null;
    splitKey = config && (config.split === "alt" || config.split === "altShift") ? config.split : null;
    peekTrace = !!(config && config.trace);
    peekOtherSites = !!(config && config.otherSites === true);
  };
  try {
    const getter = (proto, name) => {
      const get = Object.getOwnPropertyDescriptor(proto, name).get;
      return (o) => apply(get, o, []);
    };
    const [clientX, clientY, button, altKey, shiftKey, metaKey, ctrlKey] = ["clientX", "clientY", "button", "altKey", "shiftKey", "metaKey", "ctrlKey"].map((n) =>
      getter(MouseEvent.prototype, n),
    );
    const nodeType = getter(Node.prototype, "nodeType");
    const localName = getter(Element.prototype, "localName");
    const anchorHref = getter(HTMLAnchorElement.prototype, "href");
    const areaHref = getter(HTMLAreaElement.prototype, "href");
    const baseURI = getter(Node.prototype, "baseURI");
    const ratio = getter(window, "devicePixelRatio");
    const composedPath = Event.prototype.composedPath;
    const preventDefault = Event.prototype.preventDefault;
    const stopImmediatePropagation = Event.prototype.stopImmediatePropagation;
    const hasAttribute = Element.prototype.hasAttribute;
    const getAttribute = Element.prototype.getAttribute;
    const getAttributeNS = Element.prototype.getAttributeNS;
    const test = matchesPattern;
    const includes = Array.prototype.includes;
    const sliceText = String.prototype.slice;
    const { hypot } = Math;
    const URLCtor = URL;
    const SVG = "http://www.w3.org/2000/svg";
    const PRESS_SLOP = 5;
    const MAX_SITE_PEEK_URL = 8192;
    const namespace = getter(Element.prototype, "namespaceURI");
    const timeStamp = getter(Event.prototype, "timeStamp");
    const clickCountGet = window.UIEvent && Object.getOwnPropertyDescriptor(UIEvent.prototype, "detail")?.get;
    const clickCount = (e) => (clickCountGet ? apply(clickCountGet, e, []) : 0);
    const persisted = getter(PageTransitionEvent.prototype, "persisted");
    const pageOrigin = location.origin;
    const pageHost = location.hostname;
    const pageIsWeb = apply(test, /^https?:$/, [location.protocol]);
    const hostnameOf = getter(URL.prototype, "hostname");
    const urlHref = getter(URL.prototype, "href");
    const querySelectorAll = Document.prototype.querySelectorAll;
    const nodeListLength = typeof NodeList === "function" ? getter(NodeList.prototype, "length") : (list) => list.length;
    const nodeListItem = typeof NodeList === "function" ? NodeList.prototype.item : function (i) { return this[i] ?? null; };
    const selectionOf = Document.prototype.getSelection;
    const collapsed = getter(Selection.prototype, "isCollapsed");
    const now = () => apply(dateNow, Date, []);
    const svgHref = (el) => apply(getAttribute, el, ["href"]) ?? apply(getAttributeNS, el, ["http://www.w3.org/1999/xlink", "href"]);
    const linkUrl = (el) => {
      const name = localName(el);
      if (name !== "a" && name !== "area") return null;
      if (namespace(el) === SVG) {
        const raw = svgHref(el);
        return raw === null ? "" : urlHref(new URLCtor(raw, baseURI(el)));
      }
      if (!apply(hasAttribute, el, ["href"])) return "";
      return name === "a" ? anchorHref(el) : areaHref(el);
    };
    const linkAt = (e) => {
      const path = apply(composedPath, e, []);
      for (let i = 0; i < path.length; i++) {
        const node = path[i];
        if (node === window || node === document || nodeType(node) !== 1) continue;
        const url = linkUrl(node);
        if (url !== null) return { link: node, url, path };
      }
      return null;
    };
    const XHTML = "http://www.w3.org/1999/xhtml";
    const isContentEditable = getter(HTMLElement.prototype, "isContentEditable");
    const createElement = Document.prototype.createElement;
    const setAttribute = Element.prototype.setAttribute;
    const clickElement = HTMLElement.prototype.click;
    const inEditable = (path) => {
      for (let i = 0; i < path.length; i++) {
        const node = path[i];
        if (node === window || node === document || nodeType(node) !== 1) continue;
        if (namespace(node) === XHTML) return isContentEditable(node);
      }
      return false;
    };
    let linkFocused = false;
    const reportLinkFocus = guard((event) => {
      if (!event.isTrusted) return;
      let focused = false;
      if (event.type === "focusin") {
        const target = apply(composedPath, event, [])[0];
        if (target && nodeType(target) === 1 && (localName(target) === "a" || localName(target) === "area")) {
          const hasHref = namespace(target) === SVG ? svgHref(target) !== null : apply(hasAttribute, target, ["href"]);
          focused = hasHref && !(namespace(target) === XHTML && isContentEditable(target))
            && !apply(test, /^(textbox|searchbox)$/i, [apply(getAttribute, target, ["role"])]);
        }
      }
      if (linkFocused === focused) return;
      linkFocused = focused;
      send("linkFocus", focused);
    });
    addEventListener("focusin", reportLinkFocus, true);
    addEventListener("focusout", reportLinkFocus, true);
    addEventListener("pagehide", reportLinkFocus, true);
    const peekable = (hit) =>
      !!hit && !!hit.url && !apply(hasAttribute, hit.link, ["download"]) && apply(test, /^https?:/i, [hit.url]) && !inEditable(hit.path);
    const keys = (e) => ({ alt: altKey(e), shift: shiftKey(e), meta: metaKey(e), ctrl: ctrlKey(e) });
    const keyOf = (e) => {
      if (ctrlKey(e)) return null;
      if (metaKey(e)) return altKey(e) && !shiftKey(e) ? "altMeta" : null;
      if (altKey(e)) return shiftKey(e) ? "altShift" : "alt";
      return shiftKey(e) ? "shift" : null;
    };
    const chosen = (e) => {
      const key = keyOf(e);
      if (!key) return null;
      if (key === peekKey) return key;
      if (!splitKey) return null;
      if (key === "altShift" || key === "altMeta") return key;
      return key === "alt" && splitKey === "alt" ? key : null;
    };
    const anyKey = () => !!(peekKey || splitKey || peekOtherSites);
    const trace = (what, data) => peekTrace && send("peekTrace", { what, key: peekKey, split: splitKey, otherSites: peekOtherSites, ...data });
    const plainPress = (e) => !altKey(e) && !shiftKey(e) && !metaKey(e) && !ctrlKey(e);
    const siteKey = (e) => (peekOtherSites && isTop && pageIsWeb && plainPress(e) ? "site" : null);
    const withoutWww = (host) => (apply(test, /^www\./i, [host]) ? apply(sliceText, host, [4]) : host);
    const plainAttribute = (el, name) => apply(getAttributeNS, el, [null, name]);
    const baseTarget = () => {
      const bases = apply(querySelectorAll, document, ["base"]);
      const count = nodeListLength(bases);
      for (let i = 0; i < count; i++) {
        const base = apply(nodeListItem, bases, [i]);
        const target = namespace(base) === XHTML ? plainAttribute(base, "target") : null;
        if (target !== null) return target;
      }
      return "";
    };
    const targetOf = (link) => {
      const own = plainAttribute(link, "target");
      return own !== null ? own : baseTarget();
    };
    const replacesPage = (link) => apply(test, /^(_self|_top|_parent)?$/i, [targetOf(link)]);
    const otherSite = (url) => withoutWww(hostnameOf(new URLCtor(url))) !== withoutWww(pageHost);
    const selecting = () => {
      const selection = apply(selectionOf, document, []);
      return !!selection && !collapsed(selection);
    };
    let press = null;
    let peeked = null;
    let siteClick = null;
    let sent = null;
    handlers.peekRefused = (refusal) => {
      const gesture = sent;
      if (!gesture || !refusal || !(refusal.download || refusal.follow) || refusal.url !== gesture.url || now() - gesture.at > 60000) return;
      sent = null;
      if (refusal.follow) {
        trace("native refused, following the link as the click would have", { url: gesture.url, reason: refusal.reason });
        if (namespace(gesture.link) === XHTML) return apply(clickElement, gesture.link, []);
        const follow = apply(createElement, document, ["a"]);
        apply(setAttribute, follow, ["href", gesture.url]);
        apply(setAttribute, follow, ["target", "_self"]);
        return apply(clickElement, follow, []);
      }
      trace("native refused, downloading as the click would have", { url: gesture.url, reason: refusal.reason });
      const a = apply(createElement, document, ["a"]);
      apply(setAttribute, a, ["href", gesture.url]);
      apply(setAttribute, a, ["download", ""]);
      apply(clickElement, a, []);
    };
    addEventListener(
      "mousedown",
      guard((e) => {
        press = null;
        peeked = null;
        siteClick = null;
        if (!e.isTrusted || button(e) !== 0) return;
        const hit = linkAt(e);
        if (!peekable(hit)) return;
        press = { link: hit.link, url: hit.url, x: clientX(e), y: clientY(e) };
        if (!anyKey()) trace("no key chosen yet", { url: hit.url, ...keys(e) });
      }),
      true,
    );
    addEventListener(
      "mouseup",
      guard((e) => {
        const pressed = press;
        press = null;
        if (!pressed || !anyKey() || !e.isTrusted || button(e) !== 0) return;
        const key = chosen(e) || siteKey(e);
        if (!key) return trace("other keys", { url: pressed.url, ...keys(e) });
        const hit = linkAt(e);
        const moved = hypot(clientX(e) - pressed.x, clientY(e) - pressed.y);
        if (!hit || hit.link !== pressed.link) return trace("released off the link", { url: pressed.url, moved });
        if (!peekable(hit)) return trace("the link changed during the press", { url: hit.url, moved });
        if (moved > PRESS_SLOP) return trace("moved too far", { url: hit.url, moved });
        if (key === "site") {
          if (selecting()) return trace("the click belongs to a selection", { url: hit.url });
          siteClick = { link: hit.link, stamp: timeStamp(e) };
          return;
        }
        peeked = { link: hit.link, stamp: timeStamp(e) };
        sent = { url: hit.url, at: now(), link: hit.link };
        const scale = ratio(window);
        send("peek", { url: hit.url, key, origin: pageOrigin, x: clientX(e) * scale, y: clientY(e) * scale, moved });
      }),
      true,
    );
    const consumePeekClick = guard((e) => {
      const shown = peeked;
      if (!shown || timeStamp(e) !== shown.stamp || !apply(includes, apply(composedPath, e, []), [shown.link])) return false;
      peeked = null;
      apply(preventDefault, e, []);
      apply(stopImmediatePropagation, e, []);
      return true;
    });
    const defaultPrevented = getter(Event.prototype, "defaultPrevented");
    const scheduleTimeout = window.setTimeout;
    const carriesUrl = (url) => apply(test, /[?&][^=&#]*=(https?(:|%3A)(\/\/|%2F%2F))/i, [url]);
    const peekSiteLink = (e, link) => {
      if (defaultPrevented(e)) return trace("the page handled the click", {});
      const url = linkUrl(link);
      if (!peekable({ link, url, path: [] })) return trace("the link changed during the click", { url });
      if (url.length > MAX_SITE_PEEK_URL) return trace("the link is too long to hand over", { length: url.length });
      if (!otherSite(url) && !carriesUrl(url)) return trace("the link stays on this site", { url });
      apply(preventDefault, e, []);
      sent = { url, at: now(), link };
      const scale = ratio(window);
      send("peek", { url, key: "site", origin: pageOrigin, x: clientX(e) * scale, y: clientY(e) * scale, moved: 0 });
    };
    let openingsNoted = 0;
    let clickInFlight = null;
    const eventPhaseOf = getter(Event.prototype, "eventPhase");
    const weakHas = WeakSet.prototype.has;
    const weakAdd = WeakSet.prototype.add;
    const noteOpening = (url, blankWindow, mouse) => {
      openingsNoted++;
      send("newTabLink", blankWindow ? { url, blankWindow: true } : mouse ? { url, mouse: true } : { url });
    };
    const leftEmpty = (opened) => {
      if (!opened) return false;
      try {
        const body = opened.document.body;
        return !body || (body.childElementCount === 0 && !apply(test, /\S/, [body.textContent || ""]));
      } catch (e) {
        return false;
      }
    };
    const matches = (pattern, text) => apply(regExpExec, pattern, [text]) !== null;
    const appLink = (url) => !!url && matches(/^[a-z][a-z0-9+.-]*:/i, url) && !matches(/^(https?|javascript|about|data|blob|file|filesystem):/i, url);
    const effectiveTarget = (link) => plainAttribute(link, "target") || baseTarget();
    const keepsOpener = (link) => matches(/(^|[\t\n\f\r ])opener([\t\n\f\r ]|$)/i, plainAttribute(link, "rel") || "");
    const opensBlankWithoutOpener = (link) => namespace(link) === XHTML && matches(/^_blank$/i, effectiveTarget(link)) && !keepsOpener(link);
    const noteAppLinkTab = (e, hit) => {
      if (!hit || inEditable(hit.path)) return;
      const link = hit.link;
      apply(scheduleTimeout, window, [
        guard(() => {
          const url = linkUrl(link);
          if (defaultPrevented(e) || !appLink(url) || plainAttribute(link, "download") !== null || !opensBlankWithoutOpener(link)) return;
          send("appLinkTab", { url });
        }),
        0,
      ]);
    };
    const noteNewTabLink = (e, link, click) => {
      if (replacesPage(link)) return;
      const cancelled = defaultPrevented(e);
      if (cancelled && !(leftEmpty(click.openedWindow) && openingsNoted === click.notedBefore)) return;
      const url = linkUrl(link);
      if (url && apply(test, /^https?:/i, [url])) {
        const mouse = !cancelled && clickCount(e) > 0 && matches(/^_blank$/i, targetOf(link));
        noteOpening(url, cancelled, mouse);
      }
    };
    const noteLinkClick = guard((e) => {
      const site = siteClick;
      siteClick = null;
      if (button(e) !== 0 || altKey(e) || shiftKey(e) || metaKey(e) || ctrlKey(e)) return;
      const hit = linkAt(e);
      noteAppLinkTab(e, hit);
      if (!peekable(hit)) return;
      const path = hit.path;
      const forSite = !!site && timeStamp(e) === site.stamp && apply(includes, path, [site.link]);
      const link = forSite ? site.link : hit.link;
      const click = { event: e, notedBefore: openingsNoted, openedWindow: null };
      clickInFlight = click;
      let decided = false;
      const decide = guard((ev) => {
        if (ev !== e || decided) return;
        decided = true;
        if (clickInFlight === click) clickInFlight = null;
        if (forSite && replacesPage(link)) return peekSiteLink(e, link);
        noteNewTabLink(e, link, click);
      });
      apply(listen, window, ["click", decide]);
      apply(scheduleTimeout, window, [
        guard(() => {
          apply(unlisten, window, ["click", decide]);
          if (decided) return;
          decided = true;
          if (clickInFlight === click) clickInFlight = null;
          if (forSite && replacesPage(link)) return trace("the click never reached the window", {});
          noteNewTabLink(e, link, click);
        }),
        0,
      ]);
    });
    addEventListener(
      "click",
      (e) => {
        if (!e.isTrusted) {
          siteClick = null;
          return;
        }
        if (!consumePeekClick(e)) noteLinkClick(e);
      },
      true,
    );
    const userActivationOf = window.Navigator && Object.getOwnPropertyDescriptor(Navigator.prototype, "userActivation");
    const activeOf = window.UserActivation && Object.getOwnPropertyDescriptor(UserActivation.prototype, "isActive");
    const activated = () => {
      const activation = apply(userActivationOf.get, navigator, []);
      return !!activation && !!apply(activeOf.get, activation, []);
    };
    const tracksActivation = !!(userActivationOf && activeOf);
    const clickDescriptor = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "click");
    if (tracksActivation && clickDescriptor && typeof clickDescriptor.value === "function") {
      const watchScriptedLinkClick = guard((link) => {
        if (linkUrl(link) === null || !activated()) return null;
        let dispatched = null;
        const seen = (e) => {
          if (!dispatched) dispatched = e;
        };
        apply(listen, link, ["click", seen, true]);
        return guard(() => {
          apply(unlisten, link, ["click", seen, true]);
          if (!dispatched || defaultPrevented(dispatched) || replacesPage(link)) return;
          const url = linkUrl(link);
          if (peekable({ link, url, path: [link] })) noteOpening(url);
        });
      });
      const isLink = (el) => {
        try {
          const name = localName(el);
          return name === "a" || name === "area";
        } catch {
          return false;
        }
      };
      const click = asNative(clickDescriptor.value, (target, self, args) => {
        if (!isLink(self)) return apply(target, self, args);
        const settle = watchScriptedLinkClick(self);
        try {
          return apply(target, self, args);
        } finally {
          if (settle) settle();
        }
      });
      Object.defineProperty(HTMLElement.prototype, "click", { ...clickDescriptor, value: click });
    }
    const openDescriptor = Object.getOwnPropertyDescriptor(window, "open");
    if (tracksActivation && openDescriptor && typeof openDescriptor.value === "function") {
      const addressOf = (args) => (!args.length || args[0] === undefined || args[0] === null ? "" : `${args[0]}`);
      const openedByUser = (args) => {
        const raw = addressOf(args);
        if (!raw || !activated()) return;
        const url = urlHref(new URLCtor(raw, baseURI(document)));
        if (apply(test, /^https?:/i, [url])) noteOpening(url);
      };
      const windowsSeen = new WeakSet();
      const seenBefore = (opened) => {
        if (!opened || typeof opened !== "object") return true;
        try {
          if (apply(weakHas, windowsSeen, [opened])) return true;
          apply(weakAdd, windowsSeen, [opened]);
        } catch (e) {
          return true;
        }
        return false;
      };
      const freshBlankWindow = (opened) => {
        if (opened === window || opened === window.top || opened === window.parent) return false;
        try {
          return opened.opener === window && opened.location.href === "about:blank" && opened.history.length <= 1;
        } catch (e) {
          return false;
        }
      };
      const openedBlankDuringClick = (args, opened, reused) => {
        const click = clickInFlight;
        if (!click || reused || eventPhaseOf(click.event) === 0) return;
        if (!apply(test, /^(about:blank)?$/i, [addressOf(args)]) || !apply(test, /^(_blank)?$/i, [args.length > 1 && args[1] != null ? `${args[1]}` : ""])) return;
        if (freshBlankWindow(opened)) click.openedWindow = opened;
      };
      const open = asNative(openDescriptor.value, (target, self, args) => {
        guard(openedByUser)(args);
        const opened = apply(target, self, args);
        guard(openedBlankDuringClick)(args, opened, guard(seenBefore)(opened) !== false);
        return opened;
      });
      Object.defineProperty(window, "open", { ...openDescriptor, value: open });
    }
    addEventListener("pageshow", guard((e) => e.isTrusted && persisted(e) && send("peekHello", {})));
  } catch (e) {}

  try {
    const NavigatorType = window.Navigator;
    const requestAccess = NavigatorType && NavigatorType.prototype.requestMediaKeySystemAccess;
    if (typeof requestAccess === "function") {
      const protectedSystem = /^com\.(widevine\.alpha|microsoft\.playready|apple\.fps)/;
      const test = matchesPattern;
      const then = Promise.prototype.then;
      const GRACE_MS = 5000;
      const KEYS_GRACE_MS = 2000;
      const MEDIA_ERR_DECODE = 3;
      const MEDIA_ERR_ENCRYPTED = 5;
      const decryptFailure = /decrypt|cdm|licen[cs]e|\bkeys?\b/i;
      const failedKeyStatus = /^(output-restricted|internal-error)$/;
      let drmSent = false;
      let refused = "";
      let refusedStage = "";
      let refusedAddress = "";
      const attempted = new Set();
      const grantedOnActivation = new WeakSet();
      const protectedKeys = new WeakMap();
      const protectedSessions = new WeakMap();
      const needsProtectedPlayback = (keySystem, stage) => {
        if (drmSent) return;
        drmSent = true;
        send("drm", { keySystem, stage });
      };
      const progressed = (m) => m.readyState >= 2 && m.currentTime > 0;
      const SHADOW_DEPTH = 8;
      const shadowMediaIn = (root, depth, found) => {
        if (depth > SHADOW_DEPTH) return found;
        for (const el of root.querySelectorAll("*")) {
          const inner = el.shadowRoot;
          if (!inner) continue;
          for (const m of inner.querySelectorAll("video, audio")) found.push(m);
          shadowMediaIn(inner, depth + 1, found);
        }
        return found;
      };
      const shadowMedia = () => shadowMediaIn(document, 0, []);
      const anyProgressed = () => [...attempted, ...document.querySelectorAll("video, audio"), ...shadowMedia()].some(progressed);
      const after = (ms, fn) => setTimeout(guard(fn), ms);
      let pendingOffer = 0;
      let pendingOfferAddress = "";
      const cancelOffer = () => {
        if (pendingOffer) clearTimeout(pendingOffer);
        pendingOffer = 0;
      };
      const forgetRefusalElsewhere = () => {
        if (refused && refusedAddress !== location.href) {
          refused = "";
          refusedStage = "";
        }
      };
      const onAddressChange = () => {
        forgetRefusalElsewhere();
        if (pendingOffer && location.href !== pendingOfferAddress) cancelOffer();
      };
      const armOffer = (keySystem, stage) => {
        onAddressChange();
        if (pendingOffer) return;
        watchShadowMediaPlaying();
        pendingOfferAddress = location.href;
        pendingOffer = after(GRACE_MS, () => {
          pendingOffer = 0;
          if (location.href === pendingOfferAddress && !anyProgressed()) needsProtectedPlayback(refused || keySystem, refusedStage || stage);
        });
      };
      const watchedShadowMedia = new WeakSet();
      const watchShadowPlaying = (m) => {
        if (watchedShadowMedia.has(m)) return;
        watchedShadowMedia.add(m);
        m.addEventListener("playing", guard(cancelOffer));
      };
      const watchShadowMediaPlaying = guard(() => {
        for (const m of shadowMedia()) watchShadowPlaying(m);
      });
      const shownVideo = (el) => {
        const r = el.getBoundingClientRect();
        if (!(r.width > 1 && r.height > 1)) return false;
        const style = getComputedStyle(el);
        return style.display !== "none" && style.visibility !== "hidden" && style.visibility !== "collapse" && !(parseFloat(style.opacity) <= 0);
      };
      const isVideo = (m) => m.localName === "video";
      const showsPlayer = guard(() => {
        if (!(innerWidth > 1 && innerHeight > 1)) return false;
        return [...document.querySelectorAll("video"), ...shadowMedia().filter(isVideo)].some(shownVideo);
      });
      const stalled = (m) => !m.paused && !m.ended && !progressed(m);
      const judgeAttempt = (m) =>
        after(GRACE_MS, () => {
          if (refused && stalled(m)) needsProtectedPlayback(refused, refusedStage);
        });
      const onAttempt = (m) => {
        if (attempted.size >= 16) attempted.delete(attempted.values().next().value);
        attempted.add(m);
        judgeAttempt(m);
      };
      const onNeedsKey = (m) =>
        after(KEYS_GRACE_MS, () => {
          if (!m.mediaKeys && !progressed(m)) needsProtectedPlayback(refused, refusedStage || "access");
        });
      const keysOf = (m) => (m.mediaKeys ? protectedKeys.get(m.mediaKeys) : undefined);
      const failedDecrypt = (error) =>
        error.code === MEDIA_ERR_ENCRYPTED || (error.code === MEDIA_ERR_DECODE && typeof error.message === "string" && apply(test, decryptFailure, [error.message]));
      const onMediaError = (m) => {
        if (!m.error) return;
        if (refused && m.error.code === MEDIA_ERR_DECODE) return needsProtectedPlayback(refused, refusedStage);
        const keys = keysOf(m);
        if (keys && failedDecrypt(m.error)) needsProtectedPlayback(keys.keySystem, "licence");
      };
      const onDrmMediaEvent = (e) => {
        const m = e.target;
        if (drmSent || !(m instanceof HTMLMediaElement)) return;
        if (e.type === "play") onAttempt(m);
        else if (e.type === "playing") cancelOffer();
        else if (e.type === "encrypted" || e.type === "waitingforkey") onNeedsKey(m);
        else if (e.type === "error") onMediaError(m);
      };
      const drmMediaEvents = ["play", "playing", "encrypted", "waitingforkey", "error"];
      for (const type of drmMediaEvents) document.addEventListener(type, guard(onDrmMediaEvent), true);
      detachedMediaWatchers.push((m) => {
        for (const type of drmMediaEvents) m.addEventListener(type, guard(onDrmMediaEvent));
      });
      addEventListener("pagehide", guard(cancelOffer));
      addEventListener("popstate", guard(onAddressChange));
      addEventListener("hashchange", guard(onAddressChange));
      if (window.navigation && typeof window.navigation.addEventListener === "function") window.navigation.addEventListener("currententrychange", guard(onAddressChange));
      const onRefused = (keySystem, activated, stage) => {
        if (drmSent) return;
        forgetRefusalElsewhere();
        if (!refused || (refusedStage === "access" && stage !== "access")) {
          refused = keySystem;
          refusedStage = stage;
          refusedAddress = location.href;
        }
        for (const m of attempted) if (stalled(m)) judgeAttempt(m);
        if (activated || (stage === "createMediaKeys" && isTop && showsPlayer())) armOffer(keySystem, stage);
      };
      const wrapped = asNative(requestAccess, (target, self, args) => {
        const result = apply(target, self, args);
        const keySystem = args[0];
        if (!drmSent && typeof keySystem === "string" && apply(test, protectedSystem, [keySystem])) {
          const activated = !!(navigator.userActivation && navigator.userActivation.isActive);
          const remember = guard((access) => activated && access && typeof access === "object" && grantedOnActivation.add(access));
          apply(then, result, [remember, () => onRefused(keySystem, activated, "access")]);
        }
        return result;
      });
      Object.defineProperty(NavigatorType.prototype, "requestMediaKeySystemAccess", {
        ...Object.getOwnPropertyDescriptor(NavigatorType.prototype, "requestMediaKeySystemAccess"),
        value: wrapped,
      });
      const AccessType = window.MediaKeySystemAccess;
      const createKeys = AccessType && AccessType.prototype.createMediaKeys;
      const keySystemOf = AccessType && Object.getOwnPropertyDescriptor(AccessType.prototype, "keySystem");
      if (typeof createKeys === "function" && keySystemOf && typeof keySystemOf.get === "function") {
        const keySystemFrom = guard((access) => apply(keySystemOf.get, access, []));
        const wrappedCreate = asNative(createKeys, (target, self, args) => {
          const result = apply(target, self, args);
          if (!drmSent) {
            const keySystem = keySystemFrom(self);
            if (typeof keySystem === "string" && apply(test, protectedSystem, [keySystem])) {
              const activated = !!(navigator.userActivation && navigator.userActivation.isActive) || grantedOnActivation.has(self);
              const rememberKeys = guard((keys) => keys && typeof keys === "object" && protectedKeys.set(keys, { keySystem, activated }));
              apply(then, result, [rememberKeys, () => onRefused(keySystem, activated, "createMediaKeys")]);
            }
          }
          return result;
        });
        Object.defineProperty(AccessType.prototype, "createMediaKeys", {
          ...Object.getOwnPropertyDescriptor(AccessType.prototype, "createMediaKeys"),
          value: wrappedCreate,
        });
        const KeysType = window.MediaKeys;
        const SessionType = window.MediaKeySession;
        const createSession = KeysType && KeysType.prototype.createSession;
        const updateSession = SessionType && SessionType.prototype.update;
        const keyStatusesOf = SessionType && Object.getOwnPropertyDescriptor(SessionType.prototype, "keyStatuses");
        const StatusMap = window.MediaKeyStatusMap;
        const eachStatus = StatusMap && StatusMap.prototype.forEach;
        const listenOn = window.EventTarget && window.EventTarget.prototype.addEventListener;
        if (typeof createSession === "function" && typeof updateSession === "function") {
          const onSessionFailed = (session, stage) => {
            const keys = protectedSessions.get(session);
            if (keys) onRefused(keys.keySystem, keys.activated, stage);
          };
          const onKeyStatuses = guard((e) => {
            const session = e.target;
            if (drmSent || !protectedSessions.has(session)) return;
            const statuses = apply(keyStatusesOf.get, session, []);
            let failed = false;
            apply(eachStatus, statuses, [(status) => (failed = failed || (typeof status === "string" && apply(test, failedKeyStatus, [status])))]);
            if (failed) onSessionFailed(session, "keystatus");
          });
          const watchesStatuses = keyStatusesOf && typeof keyStatusesOf.get === "function" && typeof eachStatus === "function" && typeof listenOn === "function";
          const wrappedSession = asNative(createSession, (target, self, args) => {
            const session = apply(target, self, args);
            const keys = protectedKeys.get(self);
            if (keys && session && typeof session === "object") {
              protectedSessions.set(session, keys);
              if (watchesStatuses) apply(listenOn, session, ["keystatuseschange", onKeyStatuses]);
            }
            return session;
          });
          const wrappedUpdate = asNative(updateSession, (target, self, args) => {
            const result = apply(target, self, args);
            if (!drmSent && protectedSessions.has(self)) apply(then, result, [null, guard(() => onSessionFailed(self, "licence"))]);
            return result;
          });
          Object.defineProperty(KeysType.prototype, "createSession", {
            ...Object.getOwnPropertyDescriptor(KeysType.prototype, "createSession"),
            value: wrappedSession,
          });
          Object.defineProperty(SessionType.prototype, "update", {
            ...Object.getOwnPropertyDescriptor(SessionType.prototype, "update"),
            value: wrappedUpdate,
          });
        }
      }
    }
  } catch (e) {}

  try {
    const getterOf = (proto, name) => {
      const get = Object.getOwnPropertyDescriptor(proto, name).get;
      return (o) => apply(get, o, []);
    };
    const withCommand = getterOf(MouseEvent.prototype, "metaKey");
    const cancelable = getterOf(Event.prototype, "cancelable");
    const prevented = getterOf(Event.prototype, "defaultPrevented");
    const deltaY = getterOf(WheelEvent.prototype, "deltaY");
    const cancel = Event.prototype.preventDefault;
    const listen = EventTarget.prototype.addEventListener;
    const unlisten = EventTarget.prototype.removeEventListener;
    const blocking = { passive: false };
    let armed = false;
    const disarm = () => {
      if (!armed) return;
      armed = false;
      apply(unlisten, window, ["wheel", onCommandWheel, blocking]);
    };
    const onCommandWheel = guard((e) => {
      if (!withCommand(e)) return disarm();
      const dy = deltaY(e);
      if (!dy) return;
      const handled = prevented(e) || !cancelable(e);
      if (!handled) apply(cancel, e, []);
      send("commandWheel", { handled, dy });
    });
    handlers.commandWheel = (message) => {
      if (!(message && message.armed)) return disarm();
      if (armed) return;
      armed = true;
      apply(listen, window, ["wheel", onCommandWheel, blocking]);
    };
  } catch (e) {}

  handlers.config = (config) => {
    handlers.peekConfig({ modifier: config.peek, split: config.split, trace: config.peekTrace, otherSites: config.peekOtherSites });
    blockAutoplay = !!config.blockAutoplay;
    noteEmbedInputAge(config.embedInputAgeMs);
    pipTrace = !!config.pipTrace;
    if (pipTrace && pipHandlerSet !== null)
      send("pipTrace", { event: "setActionHandler", action: "enterpictureinpicture", set: pipHandlerSet });
    if (blockAutoplay)
      noteAutoplayBlocked(pauseUnasked([...playingMedia, ...document.querySelectorAll("video, audio")], askedToPlay()));
    if (config.displayMediaPicker) installDisplayMedia();
    else restoreDisplayMedia();
    if (config.fieldTiming) setFieldTiming(true);
    if (typeof config.selectionPopover === "boolean" && handlers.selectionPopover) handlers.selectionPopover(config.selectionPopover);
    if (config.fieldProvider !== undefined) handlers.fieldProvider(config.fieldProvider);
  };
  send("hello", { top: isTop, url: location.href });
  const documentGetter = (name) => {
    const descriptor = Object.getOwnPropertyDescriptor(Document.prototype, name);
    return descriptor && descriptor.get;
  };
  const pointerLockGetter = documentGetter("pointerLockElement");
  const fullscreenGetter = documentGetter("fullscreenElement");
  const holds = (get) => !!(get && apply(get, document, []));
  let hadExclusive = false;
  const tellExclusive = guard((e) => {
    if (!e.isTrusted) return;
    const pointerLock = holds(pointerLockGetter);
    const held = pointerLock || holds(fullscreenGetter);
    hadExclusive ||= held;
    send("exclusive", { held, pointerLock });
  });
  addEventListener("pagehide", guard((e) => e.isTrusted && hadExclusive && send("peekGone", {})));
  document.addEventListener("pointerlockchange", tellExclusive);
  document.addEventListener("fullscreenchange", tellExclusive);
  const documentHasFocus = Document.prototype.hasFocus;
  document.addEventListener(
    "fullscreenerror",
    guard((e) => {
      if (!e.isTrusted) return;
      send("fullscreenRefused", { focused: apply(documentHasFocus, document, []) === true });
    })
  );

  if (!isTop) return receive;

  const parse = (css) => {
    if (!css) return null;
    if (/^rgba?\(/.test(css)) {
      const m = css.match(/[\d.]+/g);
      if (!m || m.length < 3) return null;
      return { r: +m[0], g: +m[1], b: +m[2], a: m[3] === undefined ? 1 : +m[3] };
    }
    const m = css.match(/^(?:color\(([\w-]+)|(lab|lch|oklab|oklch)\()\s*([^/)]*?)\s*(?:\/\s*([\d.]+%?)\s*)?\)$/);
    const toLinearSrgb = m && LINEAR_SRGB_FROM[m[1] ?? m[2]];
    if (!toLinearSrgb) return null;
    const channels = m[3].split(/\s+/).map((token) => (token === "none" ? 0 : parseFloat(token)));
    if (channels.length < 3 || channels.some((n) => !Number.isFinite(n))) return null;
    const [r, g, b] = toLinearSrgb(channels).map((v) => Math.min(255, Math.max(0, srgbFromLinear(v) * 255)));
    const alpha = m[4] === undefined ? 1 : parseFloat(m[4]) / (m[4].endsWith("%") ? 100 : 1);
    return { r, g, b, a: Math.min(1, Math.max(0, alpha)) };
  };
  const srgbFromLinear = (v) => (v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055);
  const linearFromSrgb = (v) => {
    const magnitude = Math.abs(v);
    return Math.sign(v) * (magnitude <= 0.04045 ? magnitude / 12.92 : ((magnitude + 0.055) / 1.055) ** 2.4);
  };
  const multiply = (matrix, [x, y, z]) => matrix.map(([a, b, c]) => a * x + b * y + c * z);
  const XYZ_D65_TO_LINEAR_SRGB = [
    [3.2409699419045226, -1.537383177570094, -0.4986107602930034],
    [-0.9692436362808796, 1.8759675015077202, 0.04155505740717559],
    [0.05563007969699366, -0.20397695888897652, 1.0569715142428786],
  ];
  const XYZ_D50_TO_D65 = [
    [0.955473421488075, -0.02309845494876471, 0.06325924320057072],
    [-0.0283697093338637, 1.0099953980813041, 0.021041441191917323],
    [0.012314014864481998, -0.020507649298898964, 1.330365926242124],
  ];
  const LINEAR_P3_TO_XYZ_D65 = [
    [0.4865709486482162, 0.26566769316909306, 0.1982172852343625],
    [0.2289745640697488, 0.6917385218365064, 0.079286914093745],
    [0, 0.04511338185890264, 1.043944368900976],
  ];
  const D50_WHITE = [0.3457 / 0.3585, 1, (1 - 0.3457 - 0.3585) / 0.3585];
  const LAB_EPSILON = 216 / 24389;
  const LAB_KAPPA = 24389 / 27;
  const labToLinearSrgb = ([l, a, b]) => {
    const fy = (l + 16) / 116;
    const fx = fy + a / 500;
    const fz = fy - b / 200;
    const xyzD50 = [
      fx ** 3 > LAB_EPSILON ? fx ** 3 : (116 * fx - 16) / LAB_KAPPA,
      l > LAB_KAPPA * LAB_EPSILON ? fy ** 3 : l / LAB_KAPPA,
      fz ** 3 > LAB_EPSILON ? fz ** 3 : (116 * fz - 16) / LAB_KAPPA,
    ].map((v, i) => v * D50_WHITE[i]);
    return multiply(XYZ_D65_TO_LINEAR_SRGB, multiply(XYZ_D50_TO_D65, xyzD50));
  };
  const oklabToLinearSrgb = ([l, a, b]) => {
    const lms = [
      l + 0.3963377774 * a + 0.2158037573 * b,
      l - 0.1055613458 * a - 0.0638541728 * b,
      l - 0.0894841775 * a - 1.291485548 * b,
    ].map((v) => v ** 3);
    return multiply(
      [
        [4.0767416621, -3.3077115913, 0.2309699292],
        [-1.2684380046, 2.6097574011, -0.3413193965],
        [-0.0041960863, -0.7034186147, 1.707614701],
      ],
      lms,
    );
  };
  const fromPolar = ([l, chroma, hue]) => [l, chroma * Math.cos((hue * Math.PI) / 180), chroma * Math.sin((hue * Math.PI) / 180)];
  const LINEAR_SRGB_FROM = {
    srgb: (channels) => channels.slice(0, 3).map(linearFromSrgb),
    "srgb-linear": (channels) => channels.slice(0, 3),
    "display-p3": (channels) => multiply(XYZ_D65_TO_LINEAR_SRGB, multiply(LINEAR_P3_TO_XYZ_D65, channels.slice(0, 3).map(linearFromSrgb))),
    lab: labToLinearSrgb,
    lch: (channels) => labToLinearSrgb(fromPolar(channels)),
    oklab: oklabToLinearSrgb,
    oklch: (channels) => oklabToLinearSrgb(fromPolar(channels)),
  };
  const hex = (c) => "#" + [c.r, c.g, c.b].map((n) => Math.round(n).toString(16).padStart(2, "0")).join("").toUpperCase();
  const setTimer = window.setTimeout;
  const clearTimer = window.clearTimeout;
  const NativeMutationObserver = window.MutationObserver;
  const after = (fn, ms) => apply(setTimer, window, [fn, ms]);
  const nextFrame = (fn) => apply(raf, window, [fn]);
  const idleCallback = window.requestIdleCallback;
  const THEME_IDLE_WAIT_MS = 1000;
  const whenIdle = (fn) =>
    typeof idleCallback === "function" ? apply(idleCallback, window, [fn, { timeout: THEME_IDLE_WAIT_MS }]) : fn();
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
  const BAND_PROBE_Y = 1;
  const BAND_MIN_DEVICE_HEIGHT = 11;
  const BAND_EDGE_SLOP = 1;
  const BAND_SAMPLE_GAP_MS = 100;
  const BAND_TRANSITION_MISS_GAP_MS = 250;
  const NON_BAND_SCROLLER_TTL_MS = 5000;
  const OFF_BAND_RESAMPLE_GAP_MS = 1000;
  const PICTURE_ELEMENTS = new Set(["img", "video", "picture"]);
  const BAND_TRANSITION_PROPERTIES = new Set([
    "background-color",
    "opacity",
    "visibility",
    "transform",
    "translate",
    "top",
    "height",
  ]);
  const bandWidth = () => (document.documentElement && document.documentElement.clientWidth) || innerWidth;
  const isBand = (el, width) => {
    const box = el.getBoundingClientRect();
    return (
      box.height * (window.devicePixelRatio || 1) >= BAND_MIN_DEVICE_HEIGHT &&
      box.width >= width / 3 &&
      (box.left <= BAND_EDGE_SLOP || box.right >= width - BAND_EDGE_SLOP)
    );
  };
  const isPinned = (el) => {
    for (let node = el; node && node !== document.body && node !== document.documentElement; node = node.parentElement) {
      const position = getComputedStyle(node).position;
      if (position === "fixed" || position === "sticky") return true;
    }
    return false;
  };
  const hasZeroOpacityAncestor = (el) => {
    for (let node = el.parentElement; node; node = node.parentElement) {
      if (+getComputedStyle(node).opacity === 0) return true;
    }
    return false;
  };
  let nonBandScrollers = new WeakMap();
  let bandScrollers = new WeakSet();
  let sampledBandElements = new Set();
  const bandAt = (x, width, page, pinnedOnly, sampled) => {
    const layers = [];
    let translucentPinned = false;
    for (const el of document.elementsFromPoint(x, BAND_PROBE_Y)) {
      if (el === document.body || el === document.documentElement) break;
      if (!isBand(el, width)) continue;
      const cs = getComputedStyle(el);
      const opacity = +cs.opacity;
      if (cs.visibility === "hidden" || cs.visibility === "collapse" || opacity === 0 || hasZeroOpacityAncestor(el)) continue;
      const replaced = PICTURE_ELEMENTS.has(el.localName);
      const c = replaced ? null : parse(cs.backgroundColor);
      const painted = !!c && c.a > 0;
      const picture = !painted && (replaced || (!!cs.backgroundImage && cs.backgroundImage !== "none"));
      if (!painted && !picture) continue;
      if (picture) break;
      const a = c.a * (opacity >= 0 && opacity < 1 ? opacity : 1);
      const pinned = !layers.length && (pinnedOnly || a < 1) && isPinned(el);
      if (pinnedOnly && !layers.length && !pinned) break;
      if (pinned && a < 1) translucentPinned = true;
      sampled.add(el);
      layers.push({ r: c.r, g: c.g, b: c.b, a });
      if (a >= 1) break;
    }
    let color = page;
    for (let i = layers.length - 1; i >= 0; i--) color = blend(layers[i], color);
    return { color, translucentPinned };
  };
  const bandColor = () => {
    const width = bandWidth();
    const page = pageBackground();
    const scrolled = window.scrollY > 0;
    const xs = [0, width / 4, width / 2, (3 * width) / 4];
    const votes = new Map();
    const sampled = new Set();
    let winner = null;
    let most = 0;
    let translucentPinned = false;
    for (const x of xs) {
      const sample = bandAt(x, width, page, scrolled, sampled);
      if (sample.translucentPinned) translucentPinned = true;
      const key = hex(sample.color);
      const count = (votes.get(key) || 0) + 1;
      votes.set(key, count);
      if (count > most) {
        winner = key;
        most = count;
      }
    }
    sampledBandElements = sampled;
    for (const el of sampled) {
      for (let p = el; p && p !== document.body && p !== document.documentElement; p = p.parentElement) {
        nonBandScrollers.delete(p);
      }
    }
    const root = hex(page);
    return { color: (votes.get(root) || 0) >= most ? root : winner, root, translucentPinned };
  };
  let lastTheme;
  let hasTranslucentPinned = false;
  let scrolledPastTop = false;
  const reportTheme = guard(() => {
    if (!document.documentElement || !document.body) return;
    scrolledPastTop = window.scrollY > 0;
    const { color, root, translucentPinned } = bandColor();
    hasTranslucentPinned = translucentPinned;
    const source = color === root ? "background" : "header";
    const key = color + source;
    if (key === lastTheme) return;
    lastTheme = key;
    send("theme", { color, source });
  });
  let themeQueued = false;
  let pageThemeQueued = false;
  const PAGE_THEME_GAP_MS = 100;
  const themeTouched = (records) => {
    for (const r of records) {
      if ((r.target === document.documentElement || r.target === document.body) && r.oldValue !== r.target.getAttribute(r.attributeName)) return true;
    }
    return false;
  };
  const queueTheme = () => {
    if (themeQueued) return;
    themeQueued = true;
    nextFrame(() => {
      themeQueued = false;
      reportTheme();
    });
  };
  const scheduleTheme = () => queueTheme();
  const queuePageTheme = () => {
    if (pageThemeQueued) return;
    pageThemeQueued = true;
    after(() => {
      pageThemeQueued = false;
      queueTheme();
    }, PAGE_THEME_GAP_MS);
  };
  const themeChanged = (records) => {
    if (themeTouched(records)) queuePageTheme();
  };
  const startTheme = () => {
    reportTheme();
    const observer = new NativeMutationObserver(themeChanged);
    for (const el of [document.documentElement, document.body])
      if (el) observer.observe(el, { attributes: true, attributeOldValue: true, attributeFilter: ["class", "style", "data-theme"] });
    for (const ms of [300, 1000, 3000]) after(() => whenIdle(scheduleTheme), ms);
  };
  const THEME_FIRST_PAINT_WAIT_MS = 100;
  const startThemeAfterFirstPaint = () => {
    if (document.hidden) return startTheme();
    let started = false;
    const startOnce = () => {
      if (started) return;
      started = true;
      startTheme();
    };
    nextFrame(() => after(startOnce, 0));
    after(startOnce, THEME_FIRST_PAINT_WAIT_MS);
  };
  onReady(startThemeAfterFirstPaint);
  const resetScrollBandCaches = () => {
    nonBandScrollers = new WeakMap();
    bandScrollers = new WeakSet();
  };
  const resendTheme = () => {
    resetScrollBandCaches();
    lastTheme = undefined;
    reportTheme();
  };
  addEventListener("pageshow", (e) => e.persisted && resendTheme());
  document.addEventListener("prerenderingchange", resendTheme);
  addEventListener("load", scheduleTheme);
  const bandClockNow = clock && clock.now;
  const bandNow = () => (bandClockNow ? apply(bandClockNow, clock, []) : 0);
  let bandSampleQueued = false;
  let bandSampleDelay = 0;
  let lastBandSample = -Infinity;
  let scrollSettle = 0;
  let bandScrollPending = false;
  let pageScrollPending = false;
  let pendingUnclassifiedScrollers = new Map();
  let offBandSampleDelay = 0;
  const isPriorityTransitionTarget = (el) => {
    if (!el || el === document.documentElement || el === document.body) return true;
    for (const sampled of sampledBandElements) {
      if (sampled === el || (typeof el.contains === "function" && el.contains(sampled))) return true;
    }
    return false;
  };
  const elementTouchesBand = (el, width) => {
    const box = el.getBoundingClientRect();
    if (box.width === 0 && box.height === 0) return null;
    if (box.top > BAND_PROBE_Y || box.bottom < 0) return false;
    const xs = [0, width / 4, width / 2, (3 * width) / 4];
    for (const x of xs) {
      if (box.left <= x + BAND_EDGE_SLOP && box.right >= x - BAND_EDGE_SLOP) return true;
    }
    return false;
  };
  const sampleBand = () => {
    bandSampleQueued = false;
    bandSampleDelay = 0;
    bandScrollPending = false;
    pageScrollPending = false;
    pendingUnclassifiedScrollers = new Map();
    apply(clearTimer, window, [scrollSettle]);
    scrollSettle = 0;
    apply(clearTimer, window, [offBandSampleDelay]);
    offBandSampleDelay = 0;
    lastBandSample = bandNow();
    reportTheme();
  };
  const queueBandSample = (throttled) => {
    const run = () => {
      bandSampleDelay = 0;
      nextFrame(() => after(sampleBand, 0));
    };
    if (bandSampleQueued) {
      if (throttled || !bandSampleDelay) return;
      apply(clearTimer, window, [bandSampleDelay]);
      run();
      return;
    }
    bandSampleQueued = true;
    const wait = throttled ? Math.max(0, lastBandSample + BAND_SAMPLE_GAP_MS - bandNow()) : 0;
    if (wait > 0) bandSampleDelay = after(run, wait);
    else run();
  };
  const queueOffBandSample = () => {
    if (offBandSampleDelay || bandSampleQueued) return;
    const wait = Math.max(150, lastBandSample + OFF_BAND_RESAMPLE_GAP_MS - bandNow());
    offBandSampleDelay = after(() => {
      offBandSampleDelay = 0;
      queueBandSample(false);
    }, wait);
  };
  const settleScrollBand = guard(() => {
    scrollSettle = 0;
    const hadPageScroll = pageScrollPending;
    const hadKnownBandScroll = bandScrollPending;
    let needsSample = hadKnownBandScroll || hadPageScroll;
    bandScrollPending = false;
    pageScrollPending = false;
    const unclassified = pendingUnclassifiedScrollers;
    pendingUnclassifiedScrollers = new Map();
    let newestClassifiedBandAt = -Infinity;
    if (unclassified.size > 0) {
      const width = document.documentElement ? bandWidth() : 0;
      const now = bandNow();
      for (const [target, scrolledAt] of unclassified) {
        if (!target || typeof target !== "object") {
          needsSample = true;
          continue;
        }
        if (target === document.body || bandScrollers.has(target) || isPriorityTransitionTarget(target)) {
          if (scrolledAt > newestClassifiedBandAt) newestClassifiedBandAt = scrolledAt;
          needsSample = true;
          continue;
        }
        if (typeof target.getBoundingClientRect === "function" && document.documentElement) {
          const touches = elementTouchesBand(target, width);
          if (touches === true) {
            bandScrollers.add(target);
            if (scrolledAt > newestClassifiedBandAt) newestClassifiedBandAt = scrolledAt;
            needsSample = true;
          } else {
            if (touches === false) nonBandScrollers.set(target, now);
            queueOffBandSample();
          }
        } else {
          bandScrollers.add(target);
          if (scrolledAt > newestClassifiedBandAt) newestClassifiedBandAt = scrolledAt;
          needsSample = true;
        }
      }
    }
    if (!needsSample) return;
    if (!hadPageScroll && !hadKnownBandScroll && newestClassifiedBandAt > -Infinity) {
      const since = bandNow() - newestClassifiedBandAt;
      if (since >= 0 && since < 150) {
        bandScrollPending = true;
        scrollSettle = after(settleScrollBand, Math.max(1, 150 - since));
        return;
      }
    }
    queueBandSample(false);
  });
  const scrollTheme = (e) => {
    const target = e && e.target;
    const pageScrolled = target === document || target === document.documentElement || target === document.scrollingElement;
    if (!pageScrolled) {
      const now = bandNow();
      const isObj = typeof target === "object" && target !== null;
      if (isObj && now - nonBandScrollers.get(target) < NON_BAND_SCROLLER_TTL_MS) {
        queueOffBandSample();
        return;
      }
      if (isObj && (target === document.body || bandScrollers.has(target))) {
        bandScrollPending = true;
        apply(clearTimer, window, [scrollSettle]);
        scrollSettle = after(settleScrollBand, 150);
        return;
      }
      if (isObj) {
        pendingUnclassifiedScrollers.set(target, now);
      } else {
        bandScrollPending = true;
      }
      if (!scrollSettle) scrollSettle = after(settleScrollBand, 150);
      return;
    }
    pageScrollPending = true;
    apply(clearTimer, window, [scrollSettle]);
    scrollSettle = after(settleScrollBand, 150);
    const past = window.scrollY > 0;
    if (past !== scrolledPastTop) queueBandSample(false);
    else if (hasTranslucentPinned) queueBandSample(true);
  };
  let transitionTargets = new Set();
  let transitionSampleQueued = false;
  let transitionSampleDelay = 0;
  let transitionPriority = false;
  let lastTransitionCheck = -Infinity;
  let lastTransitionHit = true;
  const transitionTouchesBand = (el, width) => {
    if (!el) return false;
    if (isPriorityTransitionTarget(el)) return true;
    if (el.isConnected === false) return false;
    if (typeof el.getBoundingClientRect !== "function") return false;
    const box = el.getBoundingClientRect();
    const wideEnough = box.width >= width / 3 && (box.left <= BAND_EDGE_SLOP || box.right >= width - BAND_EDGE_SLOP);
    return wideEnough && box.top <= BAND_PROBE_Y && box.bottom >= 0;
  };
  const flushTransitionSample = guard(() => {
    transitionSampleQueued = false;
    transitionSampleDelay = 0;
    transitionPriority = false;
    const now = bandNow();
    lastTransitionCheck = now;
    const targets = transitionTargets;
    transitionTargets = new Set();
    if (!document.documentElement || !document.body) return;
    const width = bandWidth();
    for (const target of targets) {
      if (transitionTouchesBand(target, width)) {
        lastTransitionHit = true;
        lastBandSample = now;
        reportTheme();
        return;
      }
    }
    lastTransitionHit = false;
  });
  const scheduleTransitionCheck = (priority) => {
    const gap = priority || lastTransitionHit ? BAND_SAMPLE_GAP_MS : BAND_TRANSITION_MISS_GAP_MS;
    const anchor = Math.max(lastBandSample, lastTransitionCheck);
    const wait = Math.max(0, anchor + gap - bandNow());
    const run = () => {
      transitionSampleDelay = 0;
      nextFrame(() => after(flushTransitionSample, 0));
    };
    if (wait > 0) transitionSampleDelay = after(run, wait);
    else run();
  };
  const transitionTheme = (e) => {
    if (!e || !BAND_TRANSITION_PROPERTIES.has(e.propertyName)) return;
    const target = e.target;
    if (!target || target === window) return;
    const priority = isPriorityTransitionTarget(target);
    if (!priority && target.isConnected === false) return;
    transitionTargets.add(target);
    if (transitionSampleQueued) {
      if (priority && !transitionPriority && transitionSampleDelay) {
        transitionPriority = true;
        apply(clearTimer, window, [transitionSampleDelay]);
        transitionSampleDelay = 0;
        scheduleTransitionCheck(true);
      }
      return;
    }
    transitionSampleQueued = true;
    transitionPriority = priority;
    scheduleTransitionCheck(priority);
  };
  addEventListener("scroll", scrollTheme, { passive: true, capture: true });
  addEventListener("transitionend", transitionTheme, { passive: true, capture: true });
  addEventListener("resize", () => {
    resetScrollBandCaches();
    scheduleTheme();
  });
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", scheduleTheme);

  if (window.visualViewport) {
    let lastScale = 1;
    visualViewport.addEventListener("resize", () => {
      const scale = Math.round(visualViewport.scale * 100) / 100;
      if (scale === lastScale) return;
      lastScale = scale;
      send("pinch", { scale });
    });
  }

  let selectionShown = false;
  let selecting = false;
  const hideSelection = () => {
    if (!selectionShown) return;
    selectionShown = false;
    send("selection", null);
  };
  const editableSelection = (sel) => {
    const active = document.activeElement;
    if (active && (active.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(active.tagName))) return true;
    const node = sel.anchorNode;
    const el = node && (node.nodeType === 1 ? node : node.parentElement);
    return !!el && el.isContentEditable;
  };
  const reportSelection = guard(() => {
    const sel = getSelection();
    const text = sel && !sel.isCollapsed && sel.rangeCount ? sel.toString().trim() : "";
    const pinched = window.visualViewport && visualViewport.scale !== 1;
    if (!text || pinched || editableSelection(sel)) return hideSelection();
    const r = sel.getRangeAt(0).getBoundingClientRect();
    if (!r.width && !r.height) return hideSelection();
    selectionShown = true;
    send("selection", { text: text.slice(0, 2000), rect: { x: r.left, y: r.top, width: r.width, height: r.height } });
  });
  const selectionListeners = [
    [
      document,
      "mousedown",
      (e) => {
        selecting = e.button === 0;
        hideSelection();
      },
      true,
    ],
    [
      document,
      "mouseup",
      (e) => {
        if (e.button !== 0 || !selecting) return;
        selecting = false;
        setTimeout(reportSelection, 0);
      },
      true,
    ],
    [document, "selectionchange", () => selectionShown && !selecting && getSelection().isCollapsed && hideSelection(), false],
    [document, "keydown", (e) => e.metaKey || /^(Shift|Meta|Alt|Control)$/.test(e.key) || hideSelection(), true],
    [window, "scroll", hideSelection, { passive: true, capture: true }],
    [window, "resize", hideSelection, false],
    [window, "pagehide", hideSelection, false],
  ];
  let selectionListening = false;
  handlers.selectionPopover = (on) => {
    if (!on === !selectionListening) return;
    selectionListening = !!on;
    if (!on) {
      selecting = false;
      hideSelection();
    }
    for (const [target, type, listener, options] of selectionListeners)
      on ? target.addEventListener(type, listener, options) : target.removeEventListener(type, listener, options);
  };
  handlers.selectionPopover(true);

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
    const test = matchesPattern;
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

  const scrollDirection = () => {
    const DOWN = 24, UP = 12, MIN_RANGE = 120, SETTLE = 300, GESTURE = 300;
    const paged = (snap, vertical) => {
      const [axis, strictness] = snap.split(" ");
      return strictness === "mandatory" && (axis === "y" || axis === "both" || axis === (vertical ? "inline" : "block"));
    };
    let anchor = 0, last = 0, lastAt = -1e9, settleUntil = -1e9, budget = 0, height = 0, sent = null, gestureSent = false, heading = 0;
    const resized = (viewport, now) => {
      if (now >= settleUntil) budget = 0;
      if (height && viewport !== height) {
        settleUntil = now + SETTLE;
        budget += Math.abs(viewport - height) + 2;
      }
      height = viewport;
    };
    return {
      resized,
      rebase(y) {
        anchor = last = y;
      },
      wheeled(deltaX, deltaY, pinch) {
        if (pinch || !deltaY) {
          if (pinch || deltaX) heading = 0;
          return;
        }
        heading = deltaY > 0 ? 1 : -1;
      },
      undirected() {
        heading = 0;
      },
      scrolled(y, range, viewport, now, user, snap = "", vertical = false) {
        resized(viewport, now);
        if (now - lastAt > GESTURE) {
          gestureSent = false;
          anchor = last;
        }
        lastAt = now;
        const moved = y - last;
        last = y;
        if (budget > 0 && moved) {
          const absorbed = Math.min(budget, Math.abs(moved));
          budget -= absorbed;
          anchor += moved > 0 ? absorbed : -absorbed;
        }
        let state = null;
        if (y <= 2) state = "top";
        else if (!user || moved * heading < 0) anchor = y;
        else if (y - anchor >= DOWN) {
          if (range >= MIN_RANGE && !paged(snap, vertical)) state = "down";
          else anchor = y;
        } else if (anchor - y >= UP) state = "up";
        else if (sent === "down" ? gestureSent && y > anchor : y < anchor) anchor = y;
        if (state) anchor = y;
        if (!state || (state === sent && (state !== "down" || gestureSent))) return null;
        sent = state;
        if (state === "down") gestureSent = true;
        return state;
      },
    };
  };
  let direction = scrollDirection();
  let scroller = null;
  let scrollTarget = null;
  let inputAt = -1e9;
  const SMALL_SCROLLER_TTL_MS = 5000;
  const WHEEL_GESTURE_GAP_MS = 300;
  let smallScrollers = new WeakMap();
  let lastWheelAt = -1e9;
  const noteWheel = (e) => {
    const now = performance.now();
    if (now - lastWheelAt > WHEEL_GESTURE_GAP_MS) smallScrollers = new WeakMap();
    lastWheelAt = now;
    direction.wheeled(e.deltaX, e.deltaY, e.ctrlKey);
    noteInput();
  };
  const noteInput = () => {
    inputAt = performance.now();
    if (!scroller && document.scrollingElement) direction.rebase((scroller = document.scrollingElement).scrollTop);
  };
  const noteUndirectedInput = () => {
    smallScrollers = new WeakMap();
    direction.undirected();
    noteInput();
  };
  const noteTrustedUndirectedInput = (e) => e.isTrusted && noteUndirectedInput();
  const measureScroll = guard(() => {
    const target = scrollTarget;
    scrollTarget = null;
    const doc = document.scrollingElement || document.documentElement;
    const el = target === document || target === doc ? doc : target;
    if (!el || !doc) return;
    if (el !== doc && (el.clientHeight < innerHeight * 0.5 || el.clientWidth < innerWidth * 0.5)) {
      if (el.clientHeight > 0 && el.clientWidth > 0) smallScrollers.set(el, performance.now());
      return;
    }
    if (el !== scroller) direction.rebase((scroller = el).scrollTop);
    const now = performance.now();
    const style = getComputedStyle(el === doc ? document.documentElement : el);
    const state = direction.scrolled(el.scrollTop, el.scrollHeight - el.clientHeight, innerHeight, now, now - inputAt < 1000, style.scrollSnapType, /^(vertical|sideways)/.test(style.writingMode));
    if (state) send("scroll", { state });
  });
  const quiet = { passive: true, capture: true };
  const directionListeners = [
    ["wheel", noteWheel, quiet],
    ["keydown", noteTrustedUndirectedInput, quiet],
    ["mousedown", noteTrustedUndirectedInput, quiet],
    ["touchstart", noteTrustedUndirectedInput, quiet],
    ["mousemove", (e) => e.isTrusted && e.buttons && noteUndirectedInput(), quiet],
    [
      "scroll",
      (e) => {
        const target = e.target;
        const isObj = typeof target === "object" && target !== null;
        if (isObj && performance.now() - smallScrollers.get(target) < SMALL_SCROLLER_TTL_MS) return;
        const doc = document.scrollingElement || document.documentElement;
        if (scrollTarget === document || scrollTarget === doc) {
          if (target !== document && target !== doc) return;
        }
        if (!scrollTarget) requestAnimationFrame(measureScroll);
        scrollTarget = target;
      },
      quiet,
    ],
    [
      "resize",
      () => {
        smallScrollers = new WeakMap();
        direction.resized(innerHeight, performance.now());
      },
      false,
    ],
  ];
  let directionListening = false;
  let startTold = false;
  let backFromCache = false;
  const scrolledDown = () => {
    const down = (el) => el.scrollTop > 2 && el.clientHeight >= innerHeight * 0.5 && el.clientWidth >= innerWidth * 0.5;
    const doc = document.scrollingElement || document.documentElement;
    if (doc?.scrollTop > 2 || (scroller && down(scroller))) return true;
    let el = document.elementFromPoint?.(innerWidth / 2, innerHeight / 2);
    while (el && !down(el)) el = el.parentElement;
    return !!el;
  };
  const tellTop = (onlyAtTop) => {
    if (directionListening && !(onlyAtTop && scrolledDown())) send("scroll", { state: "top" });
  };
  const tellStart = () => {
    if (startTold || !directionListening) return;
    const opened = performance.getEntriesByType?.("navigation")[0]?.type;
    if (!opened) return;
    startTold = true;
    const keepsPlace = backFromCache || opened === "reload" || opened === "back_forward";
    if (!keepsPlace || document.readyState === "complete") tellTop(keepsPlace);
    else addEventListener("load", (e) => e.isTrusted && requestAnimationFrame(() => tellTop(true)));
  };
  handlers.scrollDirection = (on) => {
    if (!on === !directionListening) return;
    directionListening = !!on;
    direction = scrollDirection();
    scroller = null;
    scrollTarget = null;
    smallScrollers = new WeakMap();
    for (const [type, listener, options] of directionListeners)
      on ? addEventListener(type, listener, options) : removeEventListener(type, listener, options);
    tellStart();
  };
  const askScrollDirection = () => send("scrollDirectionAsk", {});
  addEventListener("pageshow", (e) => {
    if (!e.isTrusted || !e.persisted) return;
    askScrollDirection();
    startTold = false;
    backFromCache = true;
    tellStart();
  });
  document.addEventListener("prerenderingchange", (e) => e.isTrusted && askScrollDirection());

  if (web && isTop && typeof ToggleEvent === "function" && typeof CSSStyleDeclaration === "function") {
    const toggleNewState = Object.getOwnPropertyDescriptor(ToggleEvent.prototype, "newState")?.get;
    const toggleTarget = Object.getOwnPropertyDescriptor(Event.prototype, "target")?.get;
    const popoverNodeType = Object.getOwnPropertyDescriptor(Node.prototype, "nodeType")?.get;
    const popoverLocalName = Object.getOwnPropertyDescriptor(Element.prototype, "localName")?.get;
    const popoverNamespace = Object.getOwnPropertyDescriptor(Element.prototype, "namespaceURI")?.get;
    const popoverAttr = Element.prototype.getAttribute;
    const popoverShadowRoot = Object.getOwnPropertyDescriptor(Element.prototype, "shadowRoot")?.get;
    const popoverFirstChild = Object.getOwnPropertyDescriptor(Node.prototype, "firstChild")?.get;
    const popoverNextSibling = Object.getOwnPropertyDescriptor(Node.prototype, "nextSibling")?.get;
    const popoverStyle = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "style")?.get;
    const setPopoverStyle = CSSStyleDeclaration.prototype.setProperty;
    const icloudCompletionFrame =
      /^chrome-extension:\/\/(?:pejdijmoenmkgeppbflobdenhhabjlaj|mfbcdcnpokpoajjciilocoachedjkima)\/completion_list\.html(?:[?#]|$)/;
    const manualPopover = /^manual$/i;
    const xhtmlNamespace = "http://www.w3.org/1999/xhtml";
    if (
      toggleNewState &&
      toggleTarget &&
      popoverNodeType &&
      popoverLocalName &&
      popoverNamespace &&
      popoverAttr &&
      popoverShadowRoot &&
      popoverFirstChild &&
      popoverNextSibling &&
      popoverStyle &&
      setPopoverStyle
    ) {
      addEventListener(
        "beforetoggle",
        guard((e) => {
          if (e.isTrusted !== true || apply(toggleNewState, e, []) !== "open") return;
          const target = apply(toggleTarget, e, []);
          if (!target || apply(popoverNodeType, target, []) !== 1) return;
          if (apply(popoverLocalName, target, []) !== "div" || apply(popoverNamespace, target, []) !== xhtmlNamespace) return;
          const popover = apply(popoverAttr, target, ["popover"]);
          if (typeof popover !== "string" || !apply(matchesPattern, manualPopover, [popover])) return;
          const shadow = apply(popoverShadowRoot, target, []);
          if (!shadow) return;
          let isICloudList = false;
          for (
            let child = apply(popoverFirstChild, shadow, []), seen = 0;
            child && seen < 8;
            child = apply(popoverNextSibling, child, []), seen++
          ) {
            if (apply(popoverNodeType, child, []) !== 1) continue;
            if (apply(popoverLocalName, child, []) !== "iframe" || apply(popoverNamespace, child, []) !== xhtmlNamespace) continue;
            const src = apply(popoverAttr, child, ["src"]);
            if (typeof src === "string" && apply(matchesPattern, icloudCompletionFrame, [src])) {
              isICloudList = true;
              break;
            }
          }
          if (!isICloudList) return;
          const style = apply(popoverStyle, target, []);
          if (!style) return;
          apply(setPopoverStyle, style, ["transition", "none", "important"]);
          apply(setPopoverStyle, style, ["animation", "none", "important"]);
        }),
        { capture: true, passive: true },
      );
    }
  }

  return receive;
})
