import type React from 'react';
import { getDemoScene } from './demoData';

export function clampNumber(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}

export function loadStoredNumber(
  key: string,
  fallback: number,
  min: number,
  max: number,
): number {
  if (getDemoScene()) return fallback;
  try {
    const raw = window.localStorage.getItem(key);
    if (!raw) return fallback;
    const parsed = Number(raw);
    if (Number.isFinite(parsed)) {
      return clampNumber(parsed, min, max);
    }
  } catch {
    // Ignore storage read errors
  }
  return fallback;
}

export function loadStoredBool(key: string, fallback: boolean): boolean {
  if (getDemoScene()) return fallback;
  try {
    const raw = window.localStorage.getItem(key);
    if (raw === 'true') return true;
    if (raw === 'false') return false;
  } catch {
    // Ignore storage read errors
  }
  return fallback;
}

export function saveStoredValue(key: string, value: string): void {
  if (getDemoScene()) return;
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Ignore storage write errors
  }
}

export function startPointerResize(
  e: React.PointerEvent<HTMLElement>,
  axis: 'x' | 'y',
  onDelta: (delta: number) => number,
  onCommit?: (finalValue: number) => void,
): void {
  if (e.button !== 0) return;
  e.preventDefault();
  const startCoord = axis === 'x' ? e.clientX : e.clientY;
  let lastValue: number | null = null;
  const prevUserSelect = document.body.style.userSelect;
  const prevCursor = document.body.style.cursor;
  document.body.style.userSelect = 'none';
  document.body.style.cursor = axis === 'x' ? 'col-resize' : 'row-resize';

  const onMove = (ev: PointerEvent) => {
    const coord = axis === 'x' ? ev.clientX : ev.clientY;
    lastValue = onDelta(coord - startCoord);
  };

  const finish = () => {
    window.removeEventListener('pointermove', onMove);
    window.removeEventListener('pointerup', finish);
    window.removeEventListener('pointercancel', finish);
    document.body.style.userSelect = prevUserSelect;
    document.body.style.cursor = prevCursor;
    if (lastValue !== null) {
      onCommit?.(lastValue);
    }
  };

  window.addEventListener('pointermove', onMove);
  window.addEventListener('pointerup', finish);
  window.addEventListener('pointercancel', finish);
}
