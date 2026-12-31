import assert from 'node:assert/strict';
import test from 'node:test';
import { BmadSync, bmadStatuses, needsBmadAction, panelBmadActions, withBmadBadges } from '../src/bmadNotifications.ts';

const event = (status, version, ws = 'a', room = 'room') => ({
  workspace_id: ws, room_id: room, task_id: 'task', version, status,
});

test('only manual BMAD decisions draw attention', () => {
  const all = Object.keys(bmadStatuses('zh-CN'));
  assert.deepEqual(all.filter(needsBmadAction).sort(),
    ['acceptance', 'awaiting_user', 'blocked', 'changes', 'confirm']);
  assert.equal(bmadStatuses('zh-CN').acceptance, '待人工验收');
  assert.equal(bmadStatuses('en').confirm, 'Confirm plan');
});

test('deduplicates events and evidence saves but alerts again after a revision', () => {
  const sync = new BmadSync();
  assert.equal(sync.record(event('running', 1)), false);
  assert.equal(sync.record(event('awaiting_user', 2)), true);
  assert.equal(sync.record(event('awaiting_user', 2)), false);
  assert.equal(sync.record(event('running', 3)), false);
  assert.equal(sync.record(event('awaiting_user', 2)), false);
  assert.deepEqual(withBmadBadges({}, sync.rooms), {});
  assert.equal(sync.record(event('awaiting_user', 4)), true);
  assert.equal(sync.record(event('running', 5)), false);
  assert.equal(sync.record(event('acceptance', 6)), true);
  assert.equal(sync.record(event('acceptance', 7)), false);
  assert.equal(sync.record(event('done', 8)), false);
  assert.deepEqual(withBmadBadges({}, sync.rooms), {});
  assert.equal(sync.record({ ...event('confirm', 2), task_id: 'another' }), true);
});

test('reading chat does not dismiss a task or change ordinary unread counts', () => {
  const sync = new BmadSync();
  sync.record(event('confirm', 1));
  sync.record(event('blocked', 1, 'b'));
  sync.record(event('changes', 1, 'b', 'other'));
  const unread = { a: { room: 2 } };
  assert.deepEqual(withBmadBadges(unread, sync.rooms), { a: { room: 3 }, b: { room: 1, other: 1 } });
  assert.equal(unread.a.room, 2);
  assert.deepEqual(withBmadBadges({}, sync.rooms).a, { room: 1 });
  sync.record(event('dropped', 2, 'b'));
  sync.record(event('running', 2));
  assert.deepEqual(withBmadBadges(unread, sync.rooms), { a: { room: 2 }, b: { other: 1 } });
});

test('snapshot restore is silent, cannot undo a live decision and clears removed tasks', async () => {
  const sync = new BmadSync();
  const loading = sync.restore(async () => [event('acceptance', 2), event('confirm', 2, 'b')]);
  sync.record(event('done', 3));
  const rooms = await loading;
  assert.deepEqual(withBmadBadges({}, rooms), { b: { room: 1 } });
  assert.equal(sync.record(event('confirm', 2, 'b')), false);
  await sync.restore(async () => []);
  assert.deepEqual(withBmadBadges({}, sync.rooms), {});
});

test('panel actions target current project groups by ID and clear independently of chat reads', async () => {
  const sync = new BmadSync();
  const project = { workspace: { id: 'a' }, rooms: ['first', 'second', 'dm'].map(id =>
    ({ id, name: 'Review', kind: id === 'dm' ? 'dm' : 'group' })) };
  const opened = [];
  const actions = (lang = 'zh-CN') => panelBmadActions(project, sync.rooms, lang, task => opened.push(task.room_id));
  await sync.restore(async () => [
    event('confirm', 1, 'a', 'first'), event('awaiting_user', 2, 'a', 'second'),
    event('blocked', 1, 'b', 'first'), event('acceptance', 1, 'a', 'removed'), event('changes', 1, 'a', 'dm'),
  ]);
  assert.deepEqual(actions().map(a => [a.roomId, a.label]), [['first', '待确认方案'], ['second', '等待用户确认']]);
  actions()[1].open();
  assert.deepEqual(opened, ['second']);
  assert.equal(actions('en').length, 2);
  sync.record(event('running', 3, 'a', 'second'));
  assert.deepEqual(actions('en').map(a => a.label), ['Confirm plan']);
  sync.record(event('done', 4, 'a', 'first'));
  assert.deepEqual(actions(), []);
  assert.deepEqual(panelBmadActions(null, sync.rooms, 'en', () => {}), []);
});
