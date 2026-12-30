import assert from 'node:assert/strict';
import test from 'node:test';
import { officeSchedules } from '../src/officeMeetings.ts';

const group = (id, ...member_ids) => ({ id, name: id, kind: 'group', member_ids });
const rooms = [
  group('design', 'a', 'b'), group('qa', 'c', 'd'), group('release', 'b', 'e'),
  group('docs', 'f'), { id: 'private', name: 'private', kind: 'dm', member_ids: ['b'] },
];
const snapshot = {
  workspace: { id: 'p' }, agents: Array.from('abcdef', id => ({ id })), rooms,
  agent_activity: [], pending_approvals: [],
};
const turn = (agent_id, room_id, trace_id, status = 'thinking') => ({
  type: 'agent_status_changed', workspace_id: 'p', agent_id, room_id, trace_id, status,
});
function session(initial = snapshot) {
  let state = officeSchedules(new Map(), initial);
  return (...changes) => {
    state = changes.reduce(officeSchedules, state);
    return state.get('p').meetings;
  };
}
const names = meetings => meetings.map(m => m?.name ?? null);

test('two concurrent groups keep their rooms through silence and changes of speaker', () => {
  const step = session();
  assert.deepEqual(step(), [null, null]);
  assert.deepEqual(step(turn('a', 'design', 'a1'))[0],
    { name: 'design', memberIds: ['a', 'b'], speakerIds: ['a'] });
  const both = step(turn('c', 'qa', 'c1'), turn('b', 'design', 'b1'));
  assert.deepEqual(names(both), ['design', 'qa']);
  assert.deepEqual(both.map(m => m.speakerIds), [['a', 'b'], ['c']]);
  assert.deepEqual(step(turn('a', 'design', 'a1', 'idle'))[0].speakerIds, ['b']);
  assert.deepEqual(step(snapshot).map(m => m.speakerIds), [[], []]);
  assert.deepEqual(names(step(turn('f', 'dm-f', 'other'))), ['design', 'qa']);
});

test('a listener starting a DM clears everyone, old turns cannot reopen it', () => {
  const step = session();
  const old = turn('a', 'design', 'a1');
  const task = turn('b', 'private', 'b1');
  assert.deepEqual(names(step(old, task)), [null, null]);
  assert.deepEqual(names(step({ ...task, status: 'idle' }, old, { ...snapshot, agent_activity: [old] })), [null, null]);
  assert.deepEqual(names(step(turn('a', 'design', 'a2'))), ['design', null]);
  assert.deepEqual(names(step({ ...old, status: 'idle' })), ['design', null]);
});

test('a new group with a shared listener ends only the overlapping meeting', () => {
  const step = session();
  step(turn('a', 'design', 'a1'), turn('c', 'qa', 'c1'));
  const next = step(turn('e', 'release', 'e1'));
  assert.deepEqual(names(next), ['release', 'qa']);
  assert.deepEqual(next[0].memberIds, ['b', 'e']);
  assert.deepEqual(next[0].speakerIds, ['e']);
  assert.deepEqual(names(step(snapshot)), ['release', 'qa']);
});

test('more than two groups prefer recent work, then restore the next eligible meeting', () => {
  const step = session();
  const next = step(turn('a', 'design', 'a1'), turn('c', 'qa', 'c1'), turn('f', 'docs', 'f1'));
  assert.deepEqual(names(next), ['docs', 'qa']);
  assert.deepEqual(names(step(turn('f', 'dm-f', 'f2'))), ['design', 'qa']);
});

test('initial snapshot, waiting approvals, renames, deleted employees and removed groups', () => {
  const active = turn('a', 'design', 'a1');
  const approval = { ...active, id: 'request', status: 'pending' };
  const step = session({ ...snapshot, agent_activity: [active], pending_approvals: [approval] });
  assert.deepEqual(step()[0].speakerIds, []);
  assert.deepEqual(step({ type: 'approval_resolved', approval_id: 'request', workspace_id: 'p' })[0].speakerIds, ['a']);
  assert.deepEqual(step({ ...snapshot, rooms: [{ ...group('design', 'b', 'b', 'gone'), name: 'New' }] })[0],
    { name: 'New', memberIds: ['b'], speakerIds: [] });
  assert.deepEqual(step({ ...snapshot, rooms: [] }), [null, null]);
});

test('background private tasks end meetings only in their own workspace', () => {
  const step = session();
  step(turn('a', 'design', 'x'));
  const other = { ...snapshot, workspace: { id: 'other' } };
  assert.deepEqual(names(step(other, { ...turn('b', 'private', 'y'), workspace_id: 'other' })), ['design', null]);
  assert.deepEqual(step(turn('b', 'private', 'z'), turn('b', 'private', 'z', 'idle'), snapshot), [null, null]);
});
