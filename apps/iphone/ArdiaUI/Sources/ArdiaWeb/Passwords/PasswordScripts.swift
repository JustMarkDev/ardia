import Foundation

nonisolated public enum PasswordScripts {
  public static let worldName = "ArdiaPasswordFields"
  public static let handler = "ardiaLoginReport"

  public static func tracker(armed: String) -> String {
    #"""
    (() => {
      if (window.__ardiaLoginTracker) { return; }
      window.__ardiaLoginTracker = true;
      const ARMED = "\#(armed)";
      const post = (body) => { try { window.webkit.messageHandlers.ardiaLoginReport.postMessage(body); } catch (error) {} };
      const hex = () => Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, '0')).join('');
      const refused = (input) => {
        const mode = (input.getAttribute('autocomplete') || '').toLowerCase();
        return mode.includes('new-password') || mode.includes('one-time-code') || input.type === 'hidden' || input.disabled;
      };
      const visible = (input) => input.offsetParent !== null && input.getClientRects().length > 0;
      const passwordIn = (root) => {
        const all = Array.from(root.querySelectorAll('input[type=password]')).filter((input) => visible(input) && !refused(input));
        return all.length === 1 ? all[0] : null;
      };
      const usernameBefore = (password) => {
        const inputs = Array.from((password.form || document).querySelectorAll('input'));
        if (inputs.length > 2000) { return ''; }
        let found = '';
        for (const input of inputs) {
          if (input === password) { break; }
          if (/^(text|email|tel)$/.test(input.type) && visible(input) && input.value) { found = input.value; }
        }
        return found;
      };
      const fields = new WeakMap();
      const tokenFor = (input) => { if (!fields.has(input)) { fields.set(input, hex()); } return fields.get(input); };
      let last = 0;
      const capture = (root) => {
        const password = passwordIn(root);
        if (!password || !password.value) { return; }
        const now = Date.now();
        if (now - last < 2000) { return; }
        last = now;
        const field = tokenFor(password);
        post({ kind: 'submit', armed: ARMED, field, username: usernameBefore(password).slice(0, 512), password: password.value.slice(0, 4096) });
        for (const delay of [1000, 2500, 5000]) {
          setTimeout(() => { if (!password.isConnected) { post({ kind: 'gone', armed: ARMED, field }); } }, delay);
        }
      };
      document.addEventListener('submit', (event) => capture(event.target), true);
      document.addEventListener('keydown', (event) => {
        if (event.key === 'Enter' && event.target instanceof HTMLInputElement) { capture(event.target.form || document); }
      }, true);
      document.addEventListener('click', (event) => {
        const button = event.target instanceof Element ? event.target.closest('button, input[type=submit]') : null;
        if (button) { capture(button.form || document); }
      }, true);
      document.addEventListener('focusin', (event) => {
        const input = event.target;
        if (input instanceof HTMLInputElement && (input.type === 'password' || /username|email/.test(input.autocomplete || '')) && !refused(input)) {
          post({ kind: 'focus' });
        }
      }, true);
      document.addEventListener('focusout', (event) => {
        if (event.target instanceof HTMLInputElement) { post({ kind: 'blur' }); }
      }, true);
    })();
    """#
  }

  public static let fill = #"""
  const inputs = Array.from(document.querySelectorAll('input[type=password]')).filter((input) => input.offsetParent !== null);
  if (inputs.length !== 1) { return false; }
  const password = inputs[0];
  const set = (input, value) => {
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    setter.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
  };
  if (username) {
    const candidates = Array.from((password.form || document).querySelectorAll('input')).filter((input) => /^(text|email|tel)$/.test(input.type) && input.offsetParent !== null);
    const before = candidates.filter((input) => input.compareDocumentPosition(password) & Node.DOCUMENT_POSITION_FOLLOWING);
    const target = before[before.length - 1];
    if (target) { set(target, username); }
  }
  set(password, secret);
  return password.value === secret;
  """#
}
