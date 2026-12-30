import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react';
import { getDemoScene } from '../demoData';
import { saveStoredValue } from '../layoutDrag';
import { moveTab, parseTabOrder } from '../rightPanelLayout';

const storageKey = 'airoom_right_panel_tab_order';

function loadOrder() {
  try {
    return getDemoScene() ? [] : parseTabOrder(localStorage.getItem(storageKey));
  } catch {
    return [];
  }
}

export function usePanelTabOrder<T extends readonly [string, ...unknown[]]>(
  tabs: T[],
  select: (tab: T) => void,
) {
  const [saved, setSaved] = useState(loadOrder);
  const [drag, setDrag] = useState<{ id: string; target: string } | null>(null);
  const suppressClick = useRef(false);
  const cleanup = useRef<(() => void) | null>(null);

  // Keep disabled and still-loading plugins in the saved order.
  const byId = new Map(tabs.map(tab => [tab[0], tab]));
  const order = [...new Set([...saved, ...byId.keys()])];
  const visible = order.filter(id => byId.has(id));
  const visibleKey = JSON.stringify(visible);
  useEffect(() => () => cleanup.current?.(), [visibleKey]);

  function move(id: string, target: string) {
    const next = moveTab(order, id, target);
    if (next === order) return;
    setSaved(next);
    saveStoredValue(storageKey, JSON.stringify(next));
  }

  function start(e: ReactPointerEvent<HTMLButtonElement>, id: string) {
    if (e.button !== 0 || !e.isPrimary) return;
    cleanup.current?.();
    suppressClick.current = false;
    const button = e.currentTarget;
    const list = button.parentElement!;
    const startY = e.clientY;
    const pointerId = e.pointerId;
    let y = startY;
    let target = id;
    let frame = 0;

    function update() {
      const rect = list.getBoundingClientRect();
      const speed = y < rect.top + 24 ? -8 : y > rect.bottom - 24 ? 8 : 0;
      const previous = list.scrollTop;
      if (speed) list.scrollTop += speed;
      if (list.scrollTop !== previous) frame = requestAnimationFrame(update);

      let index = 0;
      for (const child of list.children) {
        const bounds = child.getBoundingClientRect();
        if (child !== button && y > bounds.top + bounds.height / 2) index++;
      }
      target = visible[index] ?? id;
      setDrag(prev => prev?.target === target ? prev : { id, target });
    }

    function onMove(event: PointerEvent) {
      if (event.pointerId !== pointerId) return;
      y = event.clientY;
      if (!suppressClick.current && Math.abs(y - startY) < 5) return;
      suppressClick.current = true;
      cancelAnimationFrame(frame);
      update();
    }

    function onKey(event: KeyboardEvent) {
      if (event.key === 'Escape') finish();
    }

    function finish() {
      cancelAnimationFrame(frame);
      button.removeEventListener('pointermove', onMove);
      button.removeEventListener('pointerup', onUp);
      button.removeEventListener('lostpointercapture', finish);
      window.removeEventListener('blur', finish);
      window.removeEventListener('keydown', onKey);
      cleanup.current = null;
      setDrag(null);
    }

    function onUp(event: PointerEvent) {
      if (event.pointerId !== pointerId) return;
      finish();
      move(id, target);
    }

    button.setPointerCapture(pointerId);
    button.addEventListener('pointermove', onMove);
    button.addEventListener('pointerup', onUp);
    button.addEventListener('lostpointercapture', finish);
    window.addEventListener('blur', finish);
    window.addEventListener('keydown', onKey);
    cleanup.current = finish;
  }

  return visible.map((id, index) => {
    const direction = drag?.target === id ? index - visible.indexOf(drag.id) : 0;
    const tab = byId.get(id)!;
    return {
      tab,
      direction,
      dragging: drag?.id === id,
      handlers: {
        onPointerDown: (event: ReactPointerEvent<HTMLButtonElement>) => start(event, id),
        onClick: (event: React.MouseEvent) => {
          if (!event.detail || !suppressClick.current) select(tab);
        },
        onKeyDown: (event: React.KeyboardEvent) => {
          if (!event.altKey || !['ArrowUp', 'ArrowDown'].includes(event.key)) return;
          event.preventDefault();
          move(id, visible[index + (event.key === 'ArrowUp' ? -1 : 1)] ?? id);
        },
      },
    };
  });
}
