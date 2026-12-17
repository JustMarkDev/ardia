async function next({ windowId }) {
  const key = String(windowId);
  const state = (await chrome.storage.session.get(key))[key] ?? { step: 0 };
  switch (state.step) {
    case 0: {
      const tab = await chrome.tabs.create({ windowId, url: "https://example.com", active: false });
      state.first = tab.id;
      state.group = await chrome.tabs.group({ tabIds: [tab.id] });
      await chrome.tabGroups.update(state.group, { title: "Agents", color: "blue", collapsed: true });
      break;
    }
    case 1: {
      const tab = await chrome.tabs.create({ windowId, url: "https://example.org", active: false });
      state.second = tab.id;
      await chrome.tabs.group({ groupId: state.group, tabIds: [tab.id] });
      break;
    }
    case 2:
      await chrome.tabGroups.update(state.group, { title: "Review", color: "red", collapsed: false });
      break;
    case 3:
      await chrome.tabGroups.move(state.group, { index: 0 });
      break;
    case 4:
      await chrome.tabs.ungroup(state.first);
      break;
    case 5:
      await chrome.tabs.remove(state.second);
      await chrome.storage.session.remove(key);
      return;
  }
  state.step++;
  await chrome.storage.session.set({ [key]: state });
}

chrome.action.onClicked.addListener(next);
