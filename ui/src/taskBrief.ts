import type { BmadSpec } from './types';

export const roleStages = { analyst: 'business', pm: 'product', ui_designer: 'ui_design', po: 'breakdown' } as const;
export type Recommendation = { role: keyof typeof roleStages; reason: string };
export type TaskBrief = Pick<BmadSpec, 'flow' | 'goal' | 'criteria'> & {
  recommendedRoles?: Recommendation[];
  confirmAfter?: ['ui_design'];
};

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
    if (!data || Object.keys(data).some(k => !['flow', 'goal', 'criteria', 'recommendedRoles', 'confirmAfter'].includes(k))) return null;
    const { flow, goal, criteria } = data;
    if (!['feature', 'fix', 'review'].includes(flow) || typeof goal !== 'string' || !goal.trim() ||
        !Array.isArray(criteria) || !criteria.length ||
        !criteria.every(c => typeof c === 'string' && c.trim() && !/[\r\n]/.test(c))) return null;
    const spec: TaskBrief = { flow, goal: goal.trim(), criteria: criteria.map(c => c.trim()) };
    const { recommendedRoles, confirmAfter } = data;
    if (recommendedRoles !== undefined) {
      if (flow !== 'feature' || !Array.isArray(recommendedRoles) || recommendedRoles.length > 4 ||
          !recommendedRoles.every(item => item && Object.keys(item).length === 2 &&
            typeof item.role === 'string' && Object.prototype.hasOwnProperty.call(roleStages, item.role) &&
            typeof item.reason === 'string' && item.reason.trim() && !/[\r\n]/.test(item.reason) && Array.from(item.reason).length <= 200) ||
          new Set(recommendedRoles.map(item => item.role)).size !== recommendedRoles.length) return null;
      spec.recommendedRoles = recommendedRoles;
    }
    if (confirmAfter !== undefined) {
      if (!Array.isArray(confirmAfter) || confirmAfter.length !== 1 || confirmAfter[0] !== 'ui_design' ||
          !spec.recommendedRoles?.some(item => item.role === 'ui_designer')) return null;
      spec.confirmAfter = ['ui_design'];
    }
    if (exceedsBmadLimits(spec)) return null;
    return { spec, introduction: text.slice(0, start).trimEnd() };
  } catch {
    return null;
  }
}
