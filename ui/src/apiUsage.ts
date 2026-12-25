import type { ApiUsageRow } from './types';

export function usageSince(days: number, now = new Date()): number {
  if (days === 0) return 0;
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate() - days + 1);
  return Math.floor(start.getTime() / 1000);
}

export function usageTotals(rows: ApiUsageRow[]) {
  const sum = { input: 0, output: 0, cached: 0, reported: 0, estimated: 0, turns: 0, priced: 0, cost: 0 };
  for (const row of rows) {
    sum.turns += row.turns;
    sum.priced += row.priced_turns;
    sum.cost += row.cost_usd ?? 0;
    if (row.is_estimated) {
      sum.estimated += row.total_tokens;
    } else {
      sum.reported += row.total_tokens;
      sum.input += row.input_tokens;
      sum.output += row.output_tokens;
      sum.cached += row.cached_input_tokens;
    }
  }
  return sum;
}

export function usageGroups(rows: ApiUsageRow[], by: 'agent' | 'model') {
  const groups = new Map<string, ApiUsageRow[]>();
  for (const row of rows) {
    const key = by === 'agent' ? row.agent_id : JSON.stringify([row.provider_kind, row.model]);
    const group = groups.get(key);
    if (group) group.push(row);
    else groups.set(key, [row]);
  }
  return [...groups].map(([key, items]) => ({ key, first: items[0], totals: usageTotals(items) }))
    .sort((a, b) => b.totals.reported - a.totals.reported || b.totals.estimated - a.totals.estimated);
}
