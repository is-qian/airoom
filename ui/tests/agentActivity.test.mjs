import assert from 'node:assert/strict';
import test from 'node:test';
import { ActivitySync, WorkSync, applyActivityEvent, petActivity, summarizeActivity } from '../src/agentActivity.ts';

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

test('switching to an idle workspace leaves a background conversation working', async () => {
  const sync = new WorkSync();
  const first = applyActivityEvent(empty, event('one', 'thinking', 'group'));
  sync.seed('project', first);
  assert.equal(petActivity(sync.seed('other', empty)).mood, 'busy');
  await sync.restore(async () => ({ project: { agent_activity: first.agent_activity, pending_ids: [] } }));
  assert.equal(petActivity(sync.seed('project', empty)).mood, 'busy');
  assert.equal(petActivity(sync.record({ id: 'project', event: event('one', 'idle', 'group') })).mood, 'idle');
});

test('the pet works until the last turn ends across agents, rooms and workspaces', () => {
  const sync = new WorkSync();
  const status = (id, trace, state, room, agent) =>
    petActivity(sync.record({ id, event: { ...event(trace, state, room), workspace_id: id, agent_id: agent } })).mood;
  assert.equal(status('a', '1', 'thinking', 'dm', 'x'), 'busy');
  status('a', '2', 'thinking', 'group', 'y');
  status('b', '1', 'thinking', 'dm', 'x');
  assert.equal(status('a', '1', 'idle', 'dm', 'x'), 'busy');
  assert.equal(status('a', '2', 'error', 'group', 'y'), 'busy');
  assert.equal(status('a', '1', 'idle', 'dm', 'x'), 'busy');
  assert.equal(status('b', '1', 'idle', 'dm', 'x'), 'idle');
});

test('working wins over approval while the badge stays visible', () => {
  const sync = new WorkSync();
  const record = event => petActivity(sync.record({ id: 'project', event }));
  const request = { type: 'approval_requested', approval: { id: 'req' } };
  record(request);
  record(request);
  record(event('a', 'waiting_approval'));
  assert.deepEqual(record(event('b', 'thinking', 'group')), { mood: 'busy', waiting: 1 });
  assert.deepEqual(record(event('b', 'idle', 'group')), { mood: 'waiting', waiting: 1 });
  assert.deepEqual(record({ type: 'approval_resolved', approval_id: 'req' }), { mood: 'busy', waiting: 0 });
  assert.equal(record(event('a', 'idle')).mood, 'idle');
});

test('reconnect replays starts, stops and project removal over the global snapshot', async () => {
  const sync = new WorkSync();
  const stale = { agent_activity: [event('old', 'thinking')], pending_ids: [] };
  const read = sync.restore(async () => ({ a: stale, b: stale }));
  sync.record({ id: 'a', event: event('old', 'idle') });
  sync.record({ id: 'b', snapshot: null });
  sync.record({ id: 'c', event: event('new', 'thinking') });
  const work = await read;
  assert.deepEqual(Object.keys(work), ['c']);
  assert.equal(petActivity(work).mood, 'busy');
  await assert.rejects(sync.restore(async () => { throw new Error('offline'); }));
  assert.equal(petActivity(sync.seed('a', empty)).mood, 'busy');
  const old = sync.restore(async () => ({ a: stale }));
  const fresh = sync.restore(async () => ({}));
  assert.equal(await old, undefined);
  assert.equal(petActivity(await fresh).mood, 'idle');
});
