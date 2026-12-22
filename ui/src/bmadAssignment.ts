import { exceedsBmadLimits, roleStages, type Recommendation } from './taskBrief.ts';
import type { Agent, BmadFlow, BmadSpec, BmadStage, BmadTask, ExtraStage } from './types';

export function testFollowUp(task: BmadTask | undefined, note: string) {
  if (task?.status !== 'awaiting_user') return;
  const report = task.reports[task.reports.length - 1];
  const wait = report?.test_wait;
  if (!wait || report.stage !== 'test' || report.revision !== task.revision) return;
  if (wait === 'serial_access' && task.spec.test_serial) return;
  const previous = task.reports[task.reports.length - 2];
  const repeated = previous?.decision !== undefined && previous.stage === 'test'
    && previous.revision === task.revision && previous.content.replace(/^[^。]*。/, '').trim() === note.trim();
  return { wait, valid: !!note.trim() && !repeated };
}

export const stages: Record<BmadFlow, BmadStage[]> = {
  feature: ['analyze', 'design', 'build', 'test', 'review'],
  fix: ['build', 'test', 'review'],
  review: ['review'],
};

export const specialists = {
  business: { name: 'Mary', template: 'bmad-analyst' },
  product: { name: 'John', template: 'bmad-pm' },
  ui_design: { name: 'Sally', template: 'bmad-ux' },
  breakdown: { name: 'Sofia', template: 'bmad-po' },
};

export function isExtra(stage: BmadStage): stage is ExtraStage {
  return stage in specialists;
}

function featureStages(extras: ExtraStage[]): BmadStage[] {
  const result: BmadStage[] = [extras.includes('business') ? 'business' : 'analyze'];
  if (extras.includes('product')) result.push('product');
  result.push('design');
  if (extras.includes('ui_design')) result.push('ui_design');
  if (extras.includes('breakdown')) result.push('breakdown');
  return [...result, ...stages.fix];
}

export function taskStages(spec: BmadSpec) {
  if (spec.flow === 'feature' && spec.extras?.length) return featureStages(spec.extras);
  const list = stages[spec.flow];
  return spec.flow !== 'review' && spec.members.length === list.length - 1
    ? list.filter(s => s !== 'test') : list;
}

const roles: Record<BmadStage, RegExp> = {
  analyze: /架构师|architect/i,
  business: /业务分析|需求分析|business analyst/i,
  product: /产品经理|product manager/i,
  ui_design: /设计师|[Uu][IX] designer/i,
  breakdown: /产品负责人|product owner/i,
  design: /架构师|architect/i,
  build: /开发工程师|软件研发|developer|programmer/i,
  test: /测试验收|测试工程师|硬件测试|\btest(er|ing)?\b/i,
  review: /审查|审核|reviewer/i,
};

const skills: Record<BmadStage, string> = {
  business: 'business-analysis', product: 'product-planning', ui_design: 'ux-design', breakdown: 'story-decomposition',
  analyze: 'architecture-design', design: 'architecture-design',
  build: 'implementation-verification', test: 'test-design', review: 'code-review',
};

export const serialStages = ['build', 'test'] as const;
export type SerialStage = typeof serialStages[number];

export function serialAccess(spec: BmadSpec, members: Agent[], providers: string[], stage: SerialStage) {
  const list = taskStages(spec);
  const id = list.includes('test') ? spec.members[list.indexOf(stage)] : undefined;
  const agent = members.find(a => a.id === id);
  const available = !!agent?.can_use_serial && providers.includes(agent.provider_id);
  const skill = stage === 'build' ? 'feature-implementation' : 'independent-testing';
  const specialist = agent && (roles[stage].test(agent.role) || agent.skill_ids.includes(skill));
  const enabled = available && (spec[`${stage}_serial`] ?? !!specialist);
  return { agent, available, enabled };
}

export function serialSettings(spec: BmadSpec, members: Agent[], providers: string[]) {
  return {
    build_serial: serialAccess(spec, members, providers, 'build').enabled,
    test_serial: serialAccess(spec, members, providers, 'test').enabled,
  };
}

export function serialOptOuts(spec: BmadSpec) {
  return {
    build_serial: spec.build_serial === false ? false : undefined,
    test_serial: spec.test_serial === false ? false : undefined,
  };
}

export function initialSpec(members: Agent[], flow: BmadFlow, text: string): BmadSpec {
  const real = members.filter(a => a.provider_id !== 'mock');
  const people = real.length ? real : members;
  const ids: Partial<Record<BmadStage, string>> = {};
  const used = new Set<string>();
  // Reserve specialists before filling gaps in teams with older, unskilled templates.
  const order = stages[flow];
  for (const stage of order) {
    const available = people.filter(a => !used.has(a.id));
    const match = available.find(a => roles[stage].test(a.role) && a.skill_ids.includes(skills[stage]))
      ?? available.find(a => roles[stage].test(a.role))
      ?? available.find(a => a.skill_ids.includes(skills[stage]) &&
        !(stage === 'test' && roles.design.test(a.role)));
    if (match) {
      ids[stage] = match.id;
      if (stage === 'build' || stage === 'test' || stage === 'review') used.add(match.id);
    }
  }
  for (const stage of order) {
    if (ids[stage]) continue;
    const eligible = people.filter(a => !(stage === 'test' && ids.build === a.id)
      && !(stage === 'build' && (roles.test.test(a.role) || roles.review.test(a.role))));
    const match = eligible.find(a => !used.has(a.id)) ?? eligible.find(a => a.id !== ids.build) ?? eligible[0];
    if (match) {
      ids[stage] = match.id;
      used.add(match.id);
    }
  }
  return { flow, goal: text, criteria: [''], members: order.map(s => ids[s] ?? ''), auto_fix_limit: 0 };
}

export function configureTeam(form: BmadSpec, extras: ExtraStage[], members: Agent[], agents: Agent[]): BmadSpec {
  if (form.flow !== 'feature') return form;
  const old = taskStages(form);
  const architect = form.members[old.indexOf('design')];
  const ids = featureStages(extras).map(stage => {
    if (old.includes(stage)) return form.members[old.indexOf(stage)];
    if (!isExtra(stage)) return architect;
    const matches = (a: Agent) => a.skill_ids.includes(skills[stage]) || roles[stage].test(a.role);
    const match = members.find(matches) ?? agents.find(matches) ?? agents.find(a => a.name === specialists[stage].name);
    if (!match) return 'new:' + specialists[stage].template;
    return members.some(m => m.id === match.id) ? match.id : 'invite:' + match.id;
  });
  return { ...form, extras, members: ids };
}

export function recommendedSpec(form: BmadSpec, recommendations: Recommendation[] | undefined, members: Agent[], agents: Agent[]) {
  return configureTeam(form, recommendations?.map(item => roleStages[item.role]) ?? [], members, agents);
}

export function assignment(spec: BmadSpec | undefined, members: Agent[], agents = members) {
  const ids = spec?.members ?? [];
  const list = spec ? taskStages(spec) : [];
  const assigned = ids.map((id, i) => {
    const stage = list[i];
    if (stage && isExtra(stage)) {
      if (id.startsWith('invite:')) return agents.find(a => a.id === id.slice(7));
      if (id === 'new:' + specialists[stage].template) return members.find(a => a.id === ids[list.indexOf('design')]);
    }
    return members.find(m => m.id === id);
  });
  const mocks = assigned.filter(a => a?.provider_id === 'mock').length;
  const mixed = mocks > 0 && mocks !== assigned.length;
  const developer = ids[list.indexOf('build')];
  const tester = ids[list.indexOf('test')];
  const reviewer = ids[list.indexOf('review')];
  const conflict = !!developer && developer === tester;
  const criteria = spec?.criteria.map(s => s.trim()).filter(Boolean) ?? [];
  const tooLong = !!spec && exceedsBmadLimits({ goal: spec.goal, criteria });
  return {
    demo: mocks > 0, mixed, criteria, tooLong, sameReviewer: !!developer && developer === reviewer,
    valid: !tooLong && !!spec?.goal.trim() && !!criteria.length && !mixed && !conflict
      && assigned.length === list.length && assigned.every(Boolean),
  };
}
