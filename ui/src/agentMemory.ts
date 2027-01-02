import type { AgentMemoryEntry } from './types';

export type MemoryFilter = 'all' | 'index' | 'note' | 'episode' | 'sessions';

export function filterMemoryEntries(
  entries: AgentMemoryEntry[],
  filter: MemoryFilter,
): AgentMemoryEntry[] {
  if (filter === 'all') return entries;
  if (filter === 'sessions') return [];
  return entries.filter((entry) => entry.category === filter);
}

export function countMemoryCategories(
  entries: AgentMemoryEntry[],
  pendingEpisodes: string[],
): {
  all: number;
  index: number;
  note: number;
  episode: number;
  pendingEpisodes: number;
} {
  let index = 0;
  let note = 0;
  let episode = 0;
  for (const entry of entries) {
    if (entry.category === 'index') index += 1;
    else if (entry.category === 'note') note += 1;
    else if (entry.category === 'episode') episode += 1;
  }
  return {
    all: entries.length,
    index,
    note,
    episode,
    pendingEpisodes: pendingEpisodes.length,
  };
}

export function indexBudgetStatus(
  chars: number,
  budget: number,
): { percent: number; level: 'ok' | 'warn' | 'over' } {
  if (budget <= 0) return { percent: 0, level: 'ok' };
  const raw = (chars / budget) * 100;
  const percent = Math.min(100, Math.round(raw));
  if (chars > budget) return { percent: 100, level: 'over' };
  if (raw >= 75) return { percent, level: 'warn' };
  return { percent, level: 'ok' };
}

export function sessionContextStatus(
  contextTokens: number,
  contextWindow: number,
): { percent: number; nearRotate: boolean } {
  if (contextWindow <= 0) return { percent: 0, nearRotate: false };
  const percent = Math.min(100, Math.round((contextTokens / contextWindow) * 100));
  return { percent, nearRotate: percent >= 70 };
}

export function computeIdleAge(
  iso: string,
  nowMs: number = Date.now(),
): { hours: number; minutes: number; nearRotate: boolean } {
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return { hours: 0, minutes: 0, nearRotate: false };
  const diffMins = Math.max(0, Math.floor((nowMs - ts) / 60_000));
  const hours = Math.floor(diffMins / 60);
  const minutes = diffMins % 60;
  return { hours, minutes, nearRotate: hours >= 5 };
}

export function parseSourceIdsInput(raw: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of raw.split(/[\s,，;；]+/)) {
    const clean = part.trim().replace(/^#+/, '');
    if (!clean || seen.has(clean)) continue;
    seen.add(clean);
    out.push(clean);
    if (out.length >= 10) break;
  }
  return out;
}

export function formatByteSize(bytes?: number): string {
  if (bytes === undefined || bytes < 0) return '';
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}
