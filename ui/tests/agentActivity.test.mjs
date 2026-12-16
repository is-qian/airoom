import assert from 'node:assert/strict';
import test from 'node:test';
import { ActivitySync, applyActivityEvent, summarizeActivity } from '../src/agentActivity.ts';

const empty = { pending_approvals: [], agent_activity: [] };
const event = (trace_id, status, room_id = 'dm') => ({
  type: 'agent_status_changed', workspace_id: 'project', agent_id: 'agent', trace_id, status, room_id,
});

test('a late idle from a canceled turn leaves its replacement running', () => {
  const state = [
    event('old', 'thinking'),
    event('new', 'thinking'),
    event('old', 'idle'),
    event('old', 'idle'),
  ].reduce(applyActivityEvent, empty);
  assert.deepEqual(state.agent_activity.map((item) => item.trace_id), ['new']);
  assert.equal(summarizeActivity(state).agentStatuses.agent, 'thinking');
  assert.ok(summarizeActivity(state).runningRooms.has('dm'));
  assert.deepEqual(applyActivityEvent(state, event('new', 'idle')), empty);
});

test('approvals take precedence while independent rooms keep their own activity', () => {
  const approval = { id: 'req', agent_id: 'agent', room_id: 'dm', status: 'pending', workspace_id: 'project' };
  const state = [
    event('one', 'thinking'),
    event('two', 'thinking', 'group'),
    { type: 'approval_requested', approval },
    event('one', 'waiting_approval'),
    event('two', 'error', 'group'),
  ].reduce(applyActivityEvent, empty);
  assert.equal(summarizeActivity(state).agentStatuses.agent, 'waiting_approval');
  assert.deepEqual([...summarizeActivity(state).runningRooms], ['dm']);
  const resolved = applyActivityEvent(state, { type: 'approval_resolved', approval_id: 'req' });
  assert.equal(summarizeActivity(resolved).agentStatuses.agent, 'thinking');
});

test('reconnect replays only matching workspace events over a stale snapshot', async () => {
  const sync = new ActivitySync();
  const stale = applyActivityEvent(empty, event('old', 'thinking'));
  const read = sync.read('project', async () => ({ ...stale, pending_approvals: [{ id: 'req' }] }));
  sync.record(event('new', 'thinking'));
  sync.record(event('old', 'idle'));
  sync.record({ ...event('new', 'idle'), workspace_id: 'other' });
  sync.record({ type: 'approval_resolved', workspace_id: 'project', approval_id: 'req' });
  assert.deepEqual(await read, applyActivityEvent(empty, event('new', 'thinking')));
  assert.equal(sync.isReading('project'), false);
});

test('superseded requests are discarded and failures allow another refresh', async () => {
  const sync = new ActivitySync();
  const old = sync.read('project', async () => empty);
  const next = sync.read('project', async () => empty);
  sync.record(event('new', 'thinking'));
  assert.equal(await old, undefined);
  assert.deepEqual(await next, applyActivityEvent(empty, event('new', 'thinking')));
  await assert.rejects(sync.read('project', async () => { throw new Error('offline'); }));
  assert.equal(sync.isReading('project'), false);
});

test('legacy room events cannot erase a trace from a newer server', () => {
  const state = [
    event(undefined, 'thinking'),
    event('new', 'thinking'),
    event(undefined, 'idle', null),
  ].reduce(applyActivityEvent, empty);
  assert.deepEqual(state, applyActivityEvent(empty, event('new', 'thinking')));
});
