import type { BmadDuty, BmadFlow, BmadSpec, BmadStage, PluginStageId } from './types';

export const stages: Record<BmadFlow, BmadStage[]> = {
  feature: ['analyze', 'design', 'build', 'test', 'review'],
  fix: ['build', 'test', 'review'],
  review: ['review'],
};
export const maxSpecialists = 24;
export const maxPluginStages = 24;
export type TeamPlan = (Required<BmadDuty> & { stage: BmadStage | PluginStageId | 'specialist' })[];

export function isPluginStage(id: string): id is PluginStageId {
  return /^[a-z][a-z0-9-]{0,47}:[a-z][a-z0-9-]{0,47}$/.test(id);
}

export const roleStages = { analyst: 'business', pm: 'product', ui_designer: 'ui_design', po: 'breakdown' } as const;
export type Recommendation = { role: keyof typeof roleStages; reason: string };
export type TaskBrief = Pick<BmadSpec, 'flow' | 'goal' | 'criteria'> & {
  recommendedRoles?: Recommendation[];
  team?: TeamPlan;
  confirmAfter?: ['ui_design'];
};

function validTeam(team: unknown, flow: BmadFlow): team is TeamPlan {
  const required = stages[flow];
  const extras = new Set<string>(flow === 'feature' ? Object.values(roleStages) : []);
  if (!Array.isArray(team) || team.length > required.length + extras.size + maxSpecialists + maxPluginStages) return false;
  const plugins = new Set<string>();
  let step = 0, specialists = 0;
  const line = (s: unknown, max: number) => typeof s === 'string' && s.trim() &&
    !/\p{Cc}/u.test(s) && Array.from(s).length <= max;
  for (const item of team) {
    if (!item || Object.keys(item).length !== 4 || typeof item.stage !== 'string' ||
        !line(item.role, 80) || !line(item.task, 500) || !Array.isArray(item.candidates) ||
        !item.candidates.every((id: unknown) => typeof id === 'string' && /^[\w-]{1,128}$/.test(id)) ||
        new Set(item.candidates).size !== item.candidates.length) return false;
    if (item.stage === 'specialist') specialists++;
    else if (isPluginStage(item.stage)) {
      if (plugins.has(item.stage) || plugins.size >= maxPluginStages) return false;
      plugins.add(item.stage);
    } else if (item.stage === required[step]) step++;
    else if (!extras.delete(item.stage)) return false;
  }
  return step === required.length && specialists <= maxSpecialists;
}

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
    if (!data || Object.keys(data).some(k => !['flow', 'goal', 'criteria', 'team', 'recommendedRoles', 'confirmAfter'].includes(k))) return null;
    const { flow, goal, criteria } = data;
    if (!['feature', 'fix', 'review'].includes(flow) || typeof goal !== 'string' || !goal.trim() ||
        !Array.isArray(criteria) || !criteria.length ||
        !criteria.every(c => typeof c === 'string' && c.trim() && !/[\r\n]/.test(c))) return null;
    const spec: TaskBrief = { flow, goal: goal.trim(), criteria: criteria.map(c => c.trim()) };
    const { recommendedRoles, confirmAfter, team } = data;
    if (team !== undefined) {
      if (recommendedRoles !== undefined || !validTeam(team, flow)) return null;
      spec.team = team;
    }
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
          !(spec.team?.some(item => item.stage === 'ui_design') ||
            spec.recommendedRoles?.some(item => item.role === 'ui_designer'))) return null;
      spec.confirmAfter = ['ui_design'];
    }
    if (exceedsBmadLimits(spec)) return null;
    return { spec, introduction: text.slice(0, start).trimEnd() };
  } catch {
    return null;
  }
}
