import type { BmadSpec } from './types';

export type TaskBrief = Pick<BmadSpec, 'flow' | 'goal' | 'criteria'>;

export function exceedsBmadLimits({ goal, criteria }: Pick<TaskBrief, 'goal' | 'criteria'>) {
  return Array.from(goal).length > 12000 || criteria.length > 24 ||
    criteria.some(item => Array.from(item).length > 500);
}
