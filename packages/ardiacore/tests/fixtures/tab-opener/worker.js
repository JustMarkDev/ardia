chrome.tabs.onCreated.addListener((tab) => {
  chrome.storage.session.set({ [`created-${tab.id}`]: tab.openerTabId ?? null });
});

chrome.action.onClicked.addListener(async (source) => {
  const tab = await chrome.tabs.create({
    url: chrome.runtime.getURL("notes.html"),
    windowId: source.windowId,
    openerTabId: source.id,
    index: source.index + 1,
  });
  await chrome.storage.session.set({
    [`request-${tab.id}`]: { opener: source.id, result: tab.openerTabId ?? null },
  });
});
