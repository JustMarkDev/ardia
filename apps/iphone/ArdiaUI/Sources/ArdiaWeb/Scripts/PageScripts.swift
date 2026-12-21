import Foundation

nonisolated public enum PageScripts {
  static let nextFrames = "await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))"

  static let paintedFrames = """
    if (document.readyState === "loading") { await new Promise(r => document.addEventListener("DOMContentLoaded", r, { once: true })) }
    \(nextFrames)
    """

  static let previewIdle = """
  \(nextFrames)
  if (typeof requestIdleCallback === "function") {
    await new Promise(resolve => requestIdleCallback(() => resolve()));
  }
  """

  public static let mediaWorldName = "ArdiaMedia"
  public static let mediaHandler = "ardiaMedia"

  public static let mediaReporter = #"""
  (() => {
    if (window.__ardiaMediaReporter) { return; }
    let reported;
    window.__ardiaMediaReporter = () => reported;
    const post = (body) => {
      try { window.webkit.messageHandlers.ardiaMedia.postMessage(body); } catch (error) {}
    };
    let last = 0;
    const heard = new WeakSet();
    let heardVideo = false;
    const floating = (element) => {
      try { return element.webkitPresentationMode === 'picture-in-picture' || document.pictureInPictureElement === element; } catch (error) { return false; }
    };
    const supportsPiP = (element) => element instanceof HTMLVideoElement && !element.disablePictureInPicture &&
      (element.webkitSupportsPresentationMode?.('picture-in-picture') ||
       (document.pictureInPictureEnabled && typeof element.requestPictureInPicture === 'function'));
    const report = (target, given, force) => {
      if (!target.muted && target.volume > 0) {
        heard.add(target);
        if (target instanceof HTMLVideoElement) heardVideo = true;
      }
      if (!heardVideo && !heard.has(target)) return;
      const now = Date.now();
      if (!force && now - last < 1000) return;
      const floater = !heardVideo || floating(target) ? null :
        Array.prototype.find.call(document.getElementsByTagName('video'), (one) => heard.has(one) && floating(one));
      const element = floater || target;
      const state = floater ? (floater.paused ? 'paused' : 'playing') : given;
      if (!heard.has(element)) { return; }
      last = now;
      reported = state === 'ended' ? null : element;
      const pip = floating(element);
      const request = window.__ardiaAutoPiP;
      if (request?.video === element) {
        if (pip) { request.entered = true; }
        else if (request.entered || state === 'ended') { delete window.__ardiaAutoPiP; }
      }
      const session = navigator.mediaSession && navigator.mediaSession.metadata;
      post({
        state,
        title: String((session && session.title) || document.title || '').slice(0, 300),
        artist: String((session && session.artist) || '').slice(0, 300),
        duration: Number.isFinite(element.duration) ? element.duration : 0,
        position: Number.isFinite(element.currentTime) ? element.currentTime : 0,
        rate: Number.isFinite(element.playbackRate) ? element.playbackRate : 1,
        video: element instanceof HTMLVideoElement,
        pip,
        canPip: !!supportsPiP(element),
        autoPip: pip && request?.video === element ? request.id : null
      });
    };
    const listen = (type, state, force) => document.addEventListener(type, (event) => {
      const element = event.target;
      if (element instanceof HTMLMediaElement) { report(element, state || (element.paused ? 'paused' : 'playing'), force); }
    }, true);
    listen('play', 'playing', true);
    listen('playing', 'playing', true);
    listen('pause', 'paused', true);
    listen('ended', 'ended', true);
    listen('volumechange', null, true);
    listen('webkitpresentationmodechanged', null, true);
    listen('enterpictureinpicture', null, true);
    listen('leavepictureinpicture', null, true);
    listen('timeupdate', null, false);
    document.addEventListener('webkitendfullscreen', (event) => {
      if (event.isTrusted && event.target instanceof HTMLVideoElement) post('videoFullscreenEnded');
    }, true);
  })();
  """#

  static let requestAutomaticPiP = #"""
  const video = window.__ardiaMediaReporter?.();
  if (!(video instanceof HTMLVideoElement) || !video.isConnected || video.paused || video.ended || video.disablePictureInPicture ||
      document.pictureInPictureElement || video.webkitPresentationMode === 'picture-in-picture') { return; }
  if (!document.pictureInPictureEnabled || typeof video.requestPictureInPicture !== 'function') { return; }
  const request = { id, video, pending: true, entered: false, cancelled: false };
  window.__ardiaAutoPiP = request;
  try {
    await video.requestPictureInPicture();
    if (window.__ardiaAutoPiP !== request) { return; }
    request.pending = false;
    if (document.pictureInPictureElement !== video) { delete window.__ardiaAutoPiP; return; }
    request.entered = true;
    if (request.cancelled) { await document.exitPictureInPicture(); }
  } catch (error) {
    if (window.__ardiaAutoPiP === request) { delete window.__ardiaAutoPiP; }
  }
  """#

  static let cancelAutomaticPiP = #"""
  const request = window.__ardiaAutoPiP;
  if (!request || request.id !== id || request.cancelled) { return; }
  request.cancelled = true;
  if (request.pending) { return; }
  if (document.pictureInPictureElement === request.video) {
    await document.exitPictureInPicture();
  } else {
    delete window.__ardiaAutoPiP;
  }
  """#

  static let prepareVideoDeparture = #"""
  window.__ardiaCancelDeparture?.();
  const video = window.__ardiaMediaReporter?.();
  const eligible = () => video instanceof HTMLVideoElement && video.isConnected && !video.ended &&
    !video.muted && video.volume > 0 && !video.webkitDisplayingFullscreen &&
    video.webkitPresentationMode !== 'fullscreen' && video.webkitPresentationMode !== 'picture-in-picture' &&
    !document.pictureInPictureElement && !document.fullscreenElement && !document.webkitFullscreenElement;
  if (Date.now() >= deadline || document.visibilityState !== 'visible' || !eligible() || video.paused) { return; }
  const source = video.currentSrc;
  let pausedAt;
  const controller = new AbortController();
  const options = { signal: controller.signal, capture: true };
  const cancel = () => {
    controller.abort();
    delete window.__ardiaCancelDeparture;
  };
  window.__ardiaCancelDeparture = cancel;
  for (const type of ['pointerdown', 'keydown', 'click', 'play', 'emptied', 'ended', 'enterpictureinpicture', 'webkitpresentationmodechanged']) {
    document.addEventListener(type, cancel, options);
  }
  video.addEventListener('pause', (event) => {
    if (!event.isTrusted || !video.paused || document.visibilityState !== 'visible' || pausedAt !== undefined) { return cancel(); }
    pausedAt = Date.now();
  }, options);
  document.addEventListener('visibilitychange', (event) => {
    cancel();
    if (!event.isTrusted || document.visibilityState !== 'hidden' || pausedAt === undefined) { return; }
    const now = Date.now();
    if (now > deadline || now < pausedAt || now - pausedAt > 250) { return; }
    if (video !== window.__ardiaMediaReporter?.() || !eligible() || video.currentSrc !== source || !video.paused ||
        navigator.mediaSession?.playbackState === 'paused' || navigator.audioSession?.state === 'interrupted') { return; }
    try { video.play().catch(() => {}); } catch (error) {}
  }, options);
  """#

  static let videoViewport = #"""
  const video = window.__ardiaMediaReporter?.();
  if (!(video instanceof HTMLVideoElement) || !video.isConnected) { return null; }
  const rect = video.getBoundingClientRect();
  let x = rect.left, y = rect.top;
  let current = window;
  while (current !== current.top) {
    const frame = current.frameElement;
    if (!frame) { return null; }
    const box = frame.getBoundingClientRect();
    x += box.left + frame.clientLeft;
    y += box.top + frame.clientTop;
    current = current.parent;
  }
  const viewport = current.visualViewport;
  return [x - viewport.offsetLeft, y - viewport.offsetTop, rect.width, rect.height, viewport.width];
  """#

  public static func mediaCommand(_ command: MediaCommand, skipSeconds: Double) -> String {
    let skip = skipSeconds.isFinite ? min(max(skipSeconds, 1), 120) : 15
    let action = switch command {
    case .play: "element.play();"
    case .pause: "window.__ardiaCancelDeparture?.(); element.pause();"
    case .skipBack: "element.currentTime = Math.max(0, element.currentTime - \(skip));"
    case .skipForward: "element.currentTime = Math.min(element.duration || Infinity, element.currentTime + \(skip));"
    case .pictureInPicture: "if (floating(element)) { leave(); } else { enter(); }"
    case .enterPictureInPicture:
      """
      if (element !== video || element.paused || element.ended || element.disablePictureInPicture) { return false; }
      delete window.__ardiaAutoPiP;
      if (!floating(element)) { enter(); }
      """
    case .pauseUnlessFloating: "elements.filter((one) => !one.paused && !floating(one)).forEach((one) => one.pause());"
    case .pauseUnlessFloatingOrFullScreen: "elements.filter((one) => !one.paused && !floating(one) && !fullScreen(one)).forEach((one) => one.pause());"
    }
    return """
    const floating = (one) => one.webkitPresentationMode === 'picture-in-picture' || document.pictureInPictureElement === one;
    const fullScreen = (one) => one instanceof HTMLVideoElement && (one.webkitDisplayingFullscreen === true || one.webkitPresentationMode === 'fullscreen' || [document.fullscreenElement, document.webkitFullscreenElement].some((shown) => !!shown && typeof shown.contains === 'function' && shown.contains(one)));
    const elements = Array.from(document.querySelectorAll('video, audio'));
    const pool = \(command.needsVideo) ? elements.filter((one) => one instanceof HTMLVideoElement) : elements;
    const reported = window.__ardiaMediaReporter?.();
    const video = reported instanceof HTMLVideoElement && reported.isConnected !== false ? reported : null;
    const element = \(command.needsVideo) ? (pool.find(floating) || video || pool.find((one) => !one.paused) || pool[0]) : (video || pool.find((one) => !one.paused) || pool.find(floating) || pool[0]);
    if (!element) { return false; }
    let accepted = true;
    const enter = () => {
      if (typeof element.webkitSetPresentationMode === 'function' && element.webkitSupportsPresentationMode?.('picture-in-picture')) {
        element.webkitSetPresentationMode('picture-in-picture');
      } else if (typeof element.requestPictureInPicture === 'function') {
        accepted = element.requestPictureInPicture().then(() => true, () => false);
      } else {
        accepted = false;
      }
    };
    const leave = () => {
      if (element.webkitPresentationMode === 'picture-in-picture' && typeof element.webkitSetPresentationMode === 'function') {
        element.webkitSetPresentationMode('inline');
      } else if (document.pictureInPictureElement === element && typeof document.exitPictureInPicture === 'function') {
        accepted = document.exitPictureInPicture().then(() => true, () => false);
      } else {
        accepted = false;
      }
    };
    \(action)
    return accepted;
    """
  }
}
