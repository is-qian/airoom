import assert from 'node:assert/strict';
import test from 'node:test';
import { usageGroups, usageSince, usageTotals } from '../src/apiUsage.ts';

const row = {
  agent_id: 'a', provider_kind: 'CLI', model: 'default', is_estimated: false,
  input_tokens: 100, cached_input_tokens: 50, output_tokens: 20, total_tokens: 120,
  turns: 2, cost_usd: null, priced_turns: 0,
};

test('estimates and cache hits are separate from reported totals, free turns retain a price', () => {
  const rows = [row, { ...row, is_estimated: true }, { ...row, cost_usd: 0, priced_turns: 1 }];
  assert.deepEqual(usageTotals(rows), {
    input: 200, output: 40, cached: 100, reported: 240, estimated: 120, turns: 6, priced: 1, cost: 0,
  });
});

test('group by agent or by provider and model, ordered by reported usage', () => {
  const rows = [row, { ...row, provider_kind: 'API' }, { ...row, agent_id: 'b', provider_kind: 'API' }];
  const agents = usageGroups(rows, 'agent');
  assert.equal(agents.length, 2);
  assert.equal(agents[0].key, 'a');
  assert.equal(agents[0].totals.reported, 240);
  const models = usageGroups(rows, 'model');
  assert.equal(models.length, 2);
  assert.equal(models[0].first.provider_kind, 'API');
  assert.equal(models[0].totals.reported, 240);
});

test('date filters start at local midnight and include today', () => {
  const now = new Date(2026, 0, 3, 23, 59);
  assert.equal(usageSince(0, now), 0);
  assert.equal(usageSince(1, now), new Date(2026, 0, 3).getTime() / 1000);
  assert.equal(usageSince(7, now), new Date(2025, 11, 28).getTime() / 1000);
  assert.equal(usageSince(30, now), new Date(2025, 11, 5).getTime() / 1000);
});
