async function check() {
  const tab = await chrome.tabs.getCurrent();
  const created = `created-${tab.id}`;
  const request = `request-${tab.id}`;
  const values = await chrome.storage.session.get([created, request]);
  if (!(created in values) || !(request in values)) return;
  chrome.storage.onChanged.removeListener(check);
  const { opener, result } = values[request];
  const event = values[created];
  document.querySelector("pre").textContent = [
    `Requested opener    ${opener}`,
    `tabs.onCreated      ${event}`,
    `tabs.create         ${result}`,
  ].join("\n");
  document.title = event === opener ? "Opener matches" : `Opener ${event}`;
  if (event !== opener || result !== opener || !tab.active) {
    throw new Error("The new tab must be active with the requested opener in both responses");
  }
}

chrome.storage.onChanged.addListener(check);
check();
