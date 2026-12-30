import assert from 'node:assert/strict';
import test from 'node:test';
import { panelWidthLimit, parseTabOrder, moveTab } from '../src/rightPanelLayout.ts';

test('right panel can grow to 700px and adapts to the space left for chat', () => {
  assert.equal(panelWidthLimit(1360, 256), 700);
  assert.equal(panelWidthLimit(1920, 480), 700);
  assert.equal(panelWidthLimit(1200, 256), 580);
  assert.equal(panelWidthLimit(960, 480), 240);
});

test('invalid saved order falls back to defaults and duplicates are ignored', () => {
  assert.deepEqual(parseTabOrder(null), []);
  assert.deepEqual(parseTabOrder('{'), []);
  assert.deepEqual(parseTabOrder('{}'), []);
  assert.deepEqual(parseTabOrder('["changes",1,"changes","extension:demo"]'), ['changes', 'extension:demo']);
});

test('move a plugin in either direction while preserving the other tabs', () => {
  const order = ['project', 'extension:demo', 'changes', 'extensions'];
  const end = moveTab(order, 'extension:demo', 'extensions');
  assert.deepEqual(end, ['project', 'changes', 'extensions', 'extension:demo']);
  assert.deepEqual(moveTab(end, 'extension:demo', 'project'), ['extension:demo', 'project', 'changes', 'extensions']);
  assert.equal(moveTab(order, 'project', 'project'), order);
  assert.equal(moveTab(order, 'missing', 'changes'), order);
  assert.equal(moveTab(order, 'changes', 'missing'), order);
});

test('old panel keys migrate once without reordering saved tabs', () => {
  assert.deepEqual(parseTabOrder('["terminal","changes","serial","extension:serial","hardware"]'),
    ['extension:terminal', 'changes', 'extension:serial', 'extension:hardware']);
});
