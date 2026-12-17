import type { BmadSpec } from './types';

export type TaskBrief = Pick<BmadSpec, 'flow' | 'goal' | 'criteria'>;

export function exceedsBmadLimits({ goal, criteria }: Pick<TaskBrief, 'goal' | 'criteria'>) {
  return Array.from(goal).length > 12000 || criteria.length > 24 ||
    criteria.some(item => Array.from(item).length > 500);
}

export function parseTaskBrief(text: string) {
  if (!text.includes('bmad-task')) return;
  const blocks = [...text.matchAll(/^[ \t]*```bmad-task[ \t]*\r?$/gm)];
  if (!blocks.length) return;
  const start = blocks[0].index!;
  const block = text.slice(start).trim();
  if (blocks.length !== 1 || !/\n[ \t]*```$/.test(block)) return null;
  try {
    const data = JSON.parse(block.slice(block.indexOf('\n'), -3));
    if (!data || Object.keys(data).length !== 3) return null;
    const { flow, goal, criteria } = data;
    if (!['feature', 'fix', 'review'].includes(flow) || typeof goal !== 'string' || !goal.trim() ||
        !Array.isArray(criteria) || !criteria.length ||
        !criteria.every(c => typeof c === 'string' && c.trim() && !/[\r\n]/.test(c))) return null;
    const spec: TaskBrief = { flow, goal: goal.trim(), criteria: criteria.map(c => c.trim()) };
    if (exceedsBmadLimits(spec)) return null;
    return { spec, introduction: text.slice(0, start).trimEnd() };
  } catch {
    return null;
  }
}
