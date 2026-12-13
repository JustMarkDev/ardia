export const MENU_ACTIONS = ["reader", "find", "copyLink", "share"] as const;
export type MenuActionId = (typeof MENU_ACTIONS)[number];

export const MENU_ACTION_USES_PATTERN = /^(?:\d{1,3}(?:,\d{1,3}){3})?$/;

function actionCounts(raw: string) {
  return raw ? raw.split(",").map(Number) : MENU_ACTIONS.map(() => 0);
}

export function countMenuActionUse(raw: string, action: MenuActionId) {
  const counts = actionCounts(raw);
  const index = MENU_ACTIONS.indexOf(action);
  counts[index] = (counts[index] ?? 0) + 1;
  return (counts[index] > 999 ? counts.map((count) => Math.floor(count / 2)) : counts).join(",");
}

export function menuActionOrder(raw: string): readonly MenuActionId[] {
  if (!raw) return MENU_ACTIONS;
  const counts = actionCounts(raw);
  const weight = (action: MenuActionId) => {
    const count = counts[MENU_ACTIONS.indexOf(action)] ?? 0;
    return count >= 3 ? count : 0;
  };
  return [...MENU_ACTIONS].sort((a, b) => weight(b) - weight(a));
}

export function orderedMenuActions<T extends { id: MenuActionId }>(actions: T[], order: readonly MenuActionId[]) {
  return actions.sort((a, b) => order.indexOf(a.id) - order.indexOf(b.id));
}
