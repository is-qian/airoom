export const MIN_PANEL_WIDTH = 240;
export const MAX_PANEL_WIDTH = 700;

export function panelWidthLimit(windowWidth: number, sidebarWidth: number) {
  const rails = 64 + 44;
  const minChatWidth = 256;
  return Math.max(MIN_PANEL_WIDTH, Math.min(MAX_PANEL_WIDTH, windowWidth - sidebarWidth - rails - minChatWidth));
}

export function parseTabOrder(raw: string | null): string[] {
  if (!raw) return [];
  try {
    const ids = JSON.parse(raw);
    return Array.isArray(ids) ? [...new Set(ids.filter(id => typeof id === 'string')
      .map(id => ['serial', 'terminal', 'hardware'].includes(id) ? 'extension:' + id : id))] : [];
  } catch {
    return [];
  }
}

export function moveTab(order: string[], id: string, target: string): string[] {
  const from = order.indexOf(id);
  const to = order.indexOf(target);
  if (from < 0 || to < 0 || from === to) return order;
  const next = [...order];
  next.splice(from, 1);
  next.splice(to, 0, id);
  return next;
}
