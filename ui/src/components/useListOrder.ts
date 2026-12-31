import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react';
import { getDemoScene } from '../demoData';
import { saveStoredValue } from '../layoutDrag';
import { moveItem, parseOrder } from '../listOrder';

export function useListOrder<T>(
  storageKey: string,
  items: T[],
  getId: (item: T) => string,
  select: (item: T) => void,
  { parse = parseOrder, keepMissing = false } = {},
) {
  function loadOrder() {
    try {
      return { key: storageKey, ids: getDemoScene() ? [] : parse(localStorage.getItem(storageKey)) };
    } catch {
      return { key: storageKey, ids: [] };
    }
  }

  const [saved, setSaved] = useState(loadOrder);
  if (saved.key !== storageKey) setSaved(loadOrder());
  const [drag, setDrag] = useState<{ id: string; target: string } | null>(null);
  const suppressClick = useRef(false);
  const cleanup = useRef<(() => void) | null>(null);

  const byId = new Map(items.map(item => [getId(item), item]));
  const order = [...new Set([...saved.ids, ...byId.keys()])];
  const visible = order.filter(id => byId.has(id));
  const visibleKey = JSON.stringify([storageKey, visible]);
  useEffect(() => () => cleanup.current?.(), [visibleKey]);

  function move(id: string, target: string) {
    const current = keepMissing ? order : visible;
    const next = moveItem(current, id, target);
    if (next === current) return;
    setSaved({ key: storageKey, ids: next });
    saveStoredValue(storageKey, JSON.stringify(next));
  }

  function start(e: ReactPointerEvent<HTMLButtonElement>, id: string) {
    if (e.button !== 0 || !e.isPrimary) return;
    cleanup.current?.();
    suppressClick.current = false;
    const button = e.currentTarget;
    const list = button.closest<HTMLElement>('[data-order-list]') ?? button.parentElement!;
    const scroll = list.closest<HTMLElement>('.overflow-y-auto') ?? list;
    const handles = list.querySelectorAll('[data-order-handle]');
    if (handles.length !== visible.length || handles.length < 2) return;
    const from = visible.indexOf(id);
    const startY = e.clientY;
    const pointerId = e.pointerId;
    let y = startY;
    let target = id;
    let frame = 0;

    function update() {
      const rect = scroll.getBoundingClientRect();
      const first = handles[0].getBoundingClientRect();
      const last = handles[handles.length - 1].getBoundingClientRect();
      const speed = y < rect.top + 24 && first.top < rect.top ? -8
        : y > rect.bottom - 24 && last.bottom > rect.bottom ? 8 : 0;
      const previous = scroll.scrollTop;
      if (speed) scroll.scrollTop += speed;
      if (scroll.scrollTop !== previous) frame = requestAnimationFrame(update);

      let index = 0;
      for (const [i, child] of handles.entries()) {
        if (i === from) continue;
        const bounds = child.getBoundingClientRect();
        // A drop on the center of a row should move it in either direction.
        const center = bounds.top + bounds.height / 2;
        if (i < from ? y > center + 1 : y >= center - 1) index++;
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
    const item = byId.get(id)!;
    return {
      item,
      direction,
      dragging: drag?.id === id,
      rowClass: drag?.id === id ? 'opacity-50'
        : direction < 0 ? 'shadow-[0_-2px_0_#60a5fa]'
        : direction > 0 ? 'shadow-[0_2px_0_#60a5fa]' : '',
      handleClass: visible.length > 1 ? 'select-none cursor-grab active:cursor-grabbing' : 'cursor-pointer',
      handlers: {
        'data-order-handle': id,
        onPointerDown: (event: ReactPointerEvent<HTMLButtonElement>) => start(event, id),
        onClick: (event: React.MouseEvent) => {
          if (!event.detail || !suppressClick.current) select(item);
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
