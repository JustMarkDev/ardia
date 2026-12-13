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
    const report = (element, state, force) => {
      if (!element.muted && element.volume > 0) { heard.add(element); }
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
        video: element instanceof HTMLVideoElement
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
    listen('timeupdate', null, false);
  })();
  """#

  public static func mediaCommand(_ command: MediaCommand, skipSeconds: Double) -> String {
    let skip = skipSeconds.isFinite ? min(max(skipSeconds, 1), 120) : 15
    let action = switch command {
    case .play: "element.play();"
    case .pause: "element.pause();"
    case .skipBack: "element.currentTime = Math.max(0, element.currentTime - \(skip));"
    case .skipForward: "element.currentTime = Math.min(element.duration || Infinity, element.currentTime + \(skip));"
    case .pictureInPicture: "if (element.webkitSupportsPresentationMode && element.webkitSupportsPresentationMode('picture-in-picture')) { element.webkitSetPresentationMode(element.webkitPresentationMode === 'picture-in-picture' ? 'inline' : 'picture-in-picture'); }"
    }
    return """
    const elements = Array.from(document.querySelectorAll('video, audio'));
    const element = elements.find((candidate) => !candidate.paused) || elements[0];
    if (!element) { return false; }
    \(action)
    return true;
    """
  }
}
