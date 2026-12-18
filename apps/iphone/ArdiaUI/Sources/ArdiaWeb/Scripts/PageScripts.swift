import Foundation

nonisolated public enum PageScripts {
  static let nextFrames = "await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))"

  public static let mediaWorldName = "ArdiaMedia"
  public static let mediaHandler = "ardiaMedia"

  public static let mediaReporter = #"""
  (() => {
    if (window.__ardiaMediaReporter) { return; }
    window.__ardiaMediaReporter = true;
    const post = (body) => {
      try { window.webkit.messageHandlers.ardiaMedia.postMessage(body); } catch (error) {}
    };
    let last = 0;
    const heard = new WeakSet();
    const floating = (element) => {
      try { return element.webkitPresentationMode === 'picture-in-picture' || document.pictureInPictureElement === element; } catch (error) { return false; }
    };
    const report = (target, given, force) => {
      if (!target.muted && target.volume > 0) { heard.add(target); }
      const floater = floating(target) ? null : Array.from(document.querySelectorAll('video')).find((one) => heard.has(one) && floating(one));
      const element = floater || target;
      const state = floater ? (floater.paused ? 'paused' : 'playing') : given;
      if (!heard.has(element)) { return; }
      const now = Date.now();
      if (!force && now - last < 1000) { return; }
      last = now;
      const session = navigator.mediaSession && navigator.mediaSession.metadata;
      post({
        state,
        title: String((session && session.title) || document.title || '').slice(0, 300),
        artist: String((session && session.artist) || '').slice(0, 300),
        duration: Number.isFinite(element.duration) ? element.duration : 0,
        position: Number.isFinite(element.currentTime) ? element.currentTime : 0,
        rate: Number.isFinite(element.playbackRate) ? element.playbackRate : 1,
        video: element instanceof HTMLVideoElement,
        pip: floating(element)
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

  public static func mediaCommand(_ command: MediaCommand, skipSeconds: Double) -> String {
    let skip = skipSeconds.isFinite ? min(max(skipSeconds, 1), 120) : 15
    let action = switch command {
    case .play: "element.play();"
    case .pause: "element.pause();"
    case .skipBack: "element.currentTime = Math.max(0, element.currentTime - \(skip));"
    case .skipForward: "element.currentTime = Math.min(element.duration || Infinity, element.currentTime + \(skip));"
    case .pictureInPicture: "if (floating(element)) { leave(); } else { enter(); }"
    case .pauseUnlessFloating: "elements.filter((one) => !one.paused && !floating(one)).forEach((one) => one.pause());"
    case .pauseUnlessFloatingOrFullScreen: "elements.filter((one) => !one.paused && !floating(one) && !fullScreen(one)).forEach((one) => one.pause());"
    }
    return """
    const floating = (one) => one.webkitPresentationMode === 'picture-in-picture' || document.pictureInPictureElement === one;
    const fullScreen = (one) => one instanceof HTMLVideoElement && (one.webkitDisplayingFullscreen === true || one.webkitPresentationMode === 'fullscreen' || [document.fullscreenElement, document.webkitFullscreenElement].some((shown) => !!shown && typeof shown.contains === 'function' && shown.contains(one)));
    const elements = Array.from(document.querySelectorAll('video, audio'));
    const pool = \(command.needsVideo) ? elements.filter((one) => one instanceof HTMLVideoElement) : elements;
    const element = \(command.needsVideo) ? (pool.find(floating) || pool.find((one) => !one.paused) || pool[0]) : (pool.find((one) => !one.paused) || pool.find(floating) || pool[0]);
    if (!element) { return false; }
    const enter = () => {
      if (typeof element.webkitSupportsPresentationMode === 'function' && element.webkitSupportsPresentationMode('picture-in-picture')) {
        element.webkitSetPresentationMode('picture-in-picture');
      } else if (typeof element.requestPictureInPicture === 'function') {
        element.requestPictureInPicture().catch(() => {});
      }
    };
    const leave = () => {
      if (element.webkitPresentationMode === 'picture-in-picture') {
        element.webkitSetPresentationMode('inline');
      } else if (document.pictureInPictureElement === element && typeof document.exitPictureInPicture === 'function') {
        document.exitPictureInPicture().catch(() => {});
      }
    };
    \(action)
    return true;
    """
  }
}
