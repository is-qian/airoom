import test from 'node:test';
import assert from 'node:assert/strict';
import {
  computeIdleAge,
  countMemoryCategories,
  filterMemoryEntries,
  formatByteSize,
  indexBudgetStatus,
  parseSourceIdsInput,
  sessionContextStatus,
} from '../src/agentMemory.ts';

const SAMPLE = [
  { path: 'MEMORY.md', category: 'index', title: '记忆索引', modified_at: '2027-01-02T10:00:00Z' },
  { path: 'notes/a.md', category: 'note', title: '串口上限', kind: 'decision', modified_at: '2027-01-02T09:00:00Z' },
  { path: 'episodes/ep1.md', category: 'episode', title: '研发群 1', consolidated: true, modified_at: '2027-01-02T08:00:00Z' },
  { path: 'episodes/ep2.md', category: 'episode', title: '研发群 2', consolidated: false, modified_at: '2027-01-02T09:30:00Z' },
];

test('filterMemoryEntries and countMemoryCategories classify index, notes, episodes, and pending', () => {
  const counts = countMemoryCategories(SAMPLE, ['episodes/ep2.md']);
  assert.deepEqual(counts, {
    all: 4,
    index: 1,
    note: 1,
    episode: 2,
    pendingEpisodes: 1,
  });
  assert.equal(filterMemoryEntries(SAMPLE, 'all').length, 4);
  assert.deepEqual(filterMemoryEntries(SAMPLE, 'index').map((e) => e.path), ['MEMORY.md']);
  assert.deepEqual(filterMemoryEntries(SAMPLE, 'note').map((e) => e.path), ['notes/a.md']);
  assert.deepEqual(filterMemoryEntries(SAMPLE, 'episode').map((e) => e.path), ['episodes/ep1.md', 'episodes/ep2.md']);
  assert.deepEqual(filterMemoryEntries(SAMPLE, 'sessions'), []);
});

test('indexBudgetStatus and sessionContextStatus report thresholds accurately', () => {
  assert.deepEqual(indexBudgetStatus(1000, 4000), { percent: 25, level: 'ok' });
  assert.deepEqual(indexBudgetStatus(3200, 4000), { percent: 80, level: 'warn' });
  assert.deepEqual(indexBudgetStatus(4500, 4000), { percent: 100, level: 'over' });

  assert.deepEqual(sessionContextStatus(20_000, 200_000), { percent: 10, nearRotate: false });
  assert.deepEqual(sessionContextStatus(150_000, 200_000), { percent: 75, nearRotate: true });
});

test('computeIdleAge flags sessions approaching the 6h rotation mark', () => {
  const now = Date.parse('2027-01-02T12:30:00Z');
  assert.deepEqual(computeIdleAge('2027-01-02T12:05:00Z', now), {
    hours: 0,
    minutes: 25,
    nearRotate: false,
  });
  assert.deepEqual(computeIdleAge('2027-01-02T07:15:00Z', now), {
    hours: 5,
    minutes: 15,
    nearRotate: true,
  });
});

test('parseSourceIdsInput splits, deduplicates, strips hashes, and caps at 10', () => {
  assert.deepEqual(
    parseSourceIdsInput('#aaaa1111, bbbb2222；#aaaa1111  ##cccc3333'),
    ['aaaa1111', 'bbbb2222', 'cccc3333'],
  );
  const many = Array.from({ length: 15 }, (_, i) => `#id${i}`).join(' ');
  assert.equal(parseSourceIdsInput(many).length, 10);
});

test('formatByteSize formats bytes, KB, and MB cleanly', () => {
  assert.equal(formatByteSize(512), '512 B');
  assert.equal(formatByteSize(2048), '2.0 KB');
  assert.equal(formatByteSize(1.5 * 1024 * 1024), '1.5 MB');
  assert.equal(formatByteSize(undefined), '');
});
