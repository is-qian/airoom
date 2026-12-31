import { parseTabOrder } from '../rightPanelLayout';
import { useListOrder } from './useListOrder';

export function usePanelTabOrder<T extends readonly [string, ...unknown[]]>(
  tabs: T[],
  select: (tab: T) => void,
) {
  return useListOrder('airoom_right_panel_tab_order', tabs, tab => tab[0], select, {
    parse: parseTabOrder,
    keepMissing: true,
  }).map(({ item, ...props }) => ({ tab: item, ...props }));
}
