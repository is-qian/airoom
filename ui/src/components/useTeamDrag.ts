import { useEffect, useRef, useState, type PointerEvent } from 'react';

type Drag = { pointer: number; from: number; to: number; y: number; handle: HTMLButtonElement };

export function useTeamDrag(count: number, move: (from: number, to: number) => void) {
  const team = useRef<HTMLElement>(null);
  const active = useRef<Drag | null>(null);
  const [marker, setMarker] = useState<{ from: number; to: number } | null>(null);

  function target(drag: Drag, y: number) {
    drag.y = y;
    const rows = team.current!.querySelectorAll<HTMLElement>('[data-row]');
    let to = drag.from;
    for (const [i, row] of rows.entries()) {
      const rect = row.getBoundingClientRect();
      if (i < drag.from && y <= rect.bottom) {
        to = i;
        break;
      }
      if (i > drag.from && y >= rect.top) to = i;
    }
    if (to !== drag.to) {
      drag.to = to;
      setMarker({ from: drag.from, to });
    }
  }

  function stop() {
    const drag = active.current;
    active.current = null;
    setMarker(null);
    if (drag?.handle.hasPointerCapture(drag.pointer)) drag.handle.releasePointerCapture(drag.pointer);
  }

  const dragging = marker !== null;
  useEffect(() => {
    if (!dragging) return;
    const panel = team.current!.closest<HTMLElement>('.overflow-y-auto');
    const scroll = panel ?? document.scrollingElement!;
    function tick() {
      const drag = active.current;
      if (!drag) return;
      const bounds = panel?.getBoundingClientRect();
      const dy = drag.y < (bounds?.top ?? 0) + 36 ? -9 : drag.y > (bounds?.bottom ?? innerHeight) - 36 ? 9 : 0;
      if (dy) {
        scroll.scrollTop += dy;
        target(drag, drag.y);
      }
      frame = requestAnimationFrame(tick);
    }
    function cancel(event: KeyboardEvent) {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      stop();
    }
    let frame = requestAnimationFrame(tick);
    window.addEventListener('keydown', cancel, true);
    window.addEventListener('blur', stop);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener('keydown', cancel, true);
      window.removeEventListener('blur', stop);
    };
  }, [dragging]);

  function handle(from: number) {
    return {
      onPointerDown(e: PointerEvent<HTMLButtonElement>) {
        if (!e.isPrimary || e.button !== 0 || active.current) return;
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        active.current = { pointer: e.pointerId, from, to: from, y: e.clientY, handle: e.currentTarget };
        setMarker({ from, to: from });
      },
      onPointerMove(e: PointerEvent<HTMLButtonElement>) {
        const drag = active.current;
        if (drag?.pointer === e.pointerId) target(drag, e.clientY);
      },
      onPointerUp(e: PointerEvent<HTMLButtonElement>) {
        const drag = active.current;
        if (drag?.pointer !== e.pointerId) return;
        target(drag, e.clientY);
        stop();
        if (drag.from !== drag.to) move(drag.from, drag.to);
      },
      onLostPointerCapture(e: PointerEvent<HTMLButtonElement>) {
        if (active.current?.pointer === e.pointerId) stop();
      },
      onKeyDown(e: React.KeyboardEvent<HTMLButtonElement>) {
        const to = { ArrowUp: from - 1, ArrowDown: from + 1, Home: 0, End: count - 1 }[e.key];
        if (to === undefined || active.current) return;
        e.preventDefault();
        if (to >= 0 && to < count && to !== from) move(from, to);
      },
    };
  }

  function rowStyle(i: number) {
    if (!marker) return '';
    if (i === marker.from) return ' rounded-md bg-sky-500/15 ring-1 ring-sky-400/60';
    if (i !== marker.to) return '';
    return i < marker.from ? ' shadow-[0_-3px_0_#38bdf8]' : ' shadow-[0_3px_0_#38bdf8]';
  }
  return { team, handle, rowStyle };
}
