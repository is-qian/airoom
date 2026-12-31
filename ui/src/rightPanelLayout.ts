import { parseOrder } from './listOrder.ts';
export { moveItem as moveTab } from './listOrder.ts';

export const MIN_PANEL_WIDTH = 240;
export const MAX_PANEL_WIDTH = 700;

export function panelWidthLimit(windowWidth: number, sidebarWidth: number) {
  const rails = 64 + 44;
  const minChatWidth = 256;
  return Math.max(MIN_PANEL_WIDTH, Math.min(MAX_PANEL_WIDTH, windowWidth - sidebarWidth - rails - minChatWidth));
}

export function parseTabOrder(raw: string | null): string[] {
  return [...new Set(parseOrder(raw).map(id =>
    ['serial', 'terminal', 'hardware'].includes(id) ? 'extension:' + id : id))];
}
