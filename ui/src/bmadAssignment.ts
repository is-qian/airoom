import { exceedsBmadLimits, isPluginStage, maxPluginStages, maxSpecialists, roleStages, stages, type Recommendation, type TaskBrief } from './taskBrief.ts';
import type { Agent, BmadDuty, BmadFlow, BmadSpec, BmadStage, BmadStep, BmadTask, ExtraStage, PluginStageId, StageCatalog } from './types';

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

export { maxSpecialists, stages };

export const specialists = {
  business: { name: 'Mary', template: 'bmad-analyst' },
  product: { name: 'John', template: 'bmad-pm' },
  ui_design: { name: 'Sally', template: 'bmad-ux' },
  breakdown: { name: 'Sofia', template: 'bmad-po' },
};

export function isExtra(stage: BmadStep | PluginStageId | 'specialist'): stage is ExtraStage {
  return typeof stage === 'string' && stage in specialists;
}

function legacyFeatureStages(extras: ExtraStage[]): BmadStage[] {
  const result: BmadStage[] = [extras.includes('business') ? 'business' : 'analyze'];
  if (extras.includes('product')) result.push('product');
  result.push('design');
  if (extras.includes('ui_design')) result.push('ui_design');
  if (extras.includes('breakdown')) result.push('breakdown');
  return [...result, ...stages.fix];
}

export function taskStages(spec: BmadSpec): BmadStep[] {
  if (spec.extra_positions?.length || spec.plugin_stages?.length) {
    const list: BmadStep[] = [...stages[spec.flow]];
    const additions = (spec.extra_positions ?? []).map((pos, i) => ({ pos, step: spec.extras![i] as BmadStep }));
    spec.specialist_positions?.forEach((pos, specialist) => additions.push({ pos, step: { specialist } }));
    spec.plugin_stages?.forEach(({ position: pos }, plugin) => additions.push({ pos, step: { plugin } }));
    for (const { pos, step } of additions.sort((a, b) => a.pos - b.pos)) list.splice(pos, 0, step);
    return list;
  }
  if (spec.extras?.length || spec.specialist_roles?.length) {
    const list: BmadStep[] = spec.flow === 'feature' ? legacyFeatureStages(spec.extras ?? []) : [...stages[spec.flow]];
    // Existing tasks stored specialists immediately before design or the first step.
    const legacyStart = spec.flow === 'feature' ? list.indexOf('design') : 0;
    spec.specialist_roles?.forEach((_, specialist) => {
      list.splice(spec.specialist_positions?.[specialist] ?? legacyStart + specialist, 0, { specialist });
    });
    return list;
  }
  const list = stages[spec.flow];
  return spec.flow !== 'review' && spec.members.length === list.length - 1
    ? list.filter(s => s !== 'test') : list;
}

export function stepName(spec: BmadSpec, stage: BmadStep, labels: Record<BmadStage, string>, lang = 'zh', catalog: StageCatalog = {}) {
  if (typeof stage === 'string') return labels[stage];
  if ('specialist' in stage) return spec.specialist_roles?.[stage.specialist];
  const item = spec.plugin_stages?.[stage.plugin];
  if (!item) return;
  const def = item.definition ?? catalog[item.id];
  return def ? lang.startsWith('zh') ? def.titleZh : def.title : item.id;
}

export function availableStages(spec: BmadSpec, catalog: StageCatalog) {
  return Object.entries(catalog).filter(([id, def]) => def.flows.includes(spec.flow) &&
    (!spec.extension || id.startsWith(spec.extension.plugin + ':')));
}

export function unavailableStages(spec: BmadSpec | undefined, catalog: StageCatalog) {
  if (!spec?.plugin_stages?.length) return [];
  const allowed = new Set(availableStages(spec, catalog).map(([id]) => id));
  return spec.plugin_stages.filter(item => !allowed.has(item.id));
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
  const enabled = available && (spec[`${stage}_serial`] ?? (!spec.extension && !!specialist));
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

export function realFirst(people: Agent[]) {
  return [...people].sort((a, b) => Number(a.provider_id === 'mock') - Number(b.provider_id === 'mock'));
}

function preferred(people: Agent[], pick: (group: Agent[]) => Agent | undefined) {
  return pick(people.filter(a => a.provider_id !== 'mock')) ?? pick(people.filter(a => a.provider_id === 'mock'));
}

export function initialSpec(members: Agent[], flow: BmadFlow, text: string): BmadSpec {
  const ids: Partial<Record<BmadStage, string>> = {};
  const used = new Set<string>();
  // Reserve specialists before filling gaps in teams with older, unskilled templates.
  const order = stages[flow];
  for (const stage of order) {
    const match = preferred(members.filter(a => !used.has(a.id)), available =>
      available.find(a => roles[stage].test(a.role) && a.skill_ids.includes(skills[stage]))
      ?? available.find(a => roles[stage].test(a.role))
      ?? available.find(a => a.skill_ids.includes(skills[stage]) &&
        !(stage === 'test' && roles.design.test(a.role))));
    if (match) {
      ids[stage] = match.id;
      if (stage === 'build' || stage === 'test' || stage === 'review') used.add(match.id);
    }
  }
  for (const stage of order) {
    if (ids[stage]) continue;
    const eligible = members.filter(a => !(stage === 'test' && ids.build === a.id)
      && !(stage === 'build' && (roles.test.test(a.role) || roles.review.test(a.role))));
    const match = preferred(eligible, group =>
      group.find(a => !used.has(a.id)) ?? group.find(a => a.id !== ids.build) ?? group[0]);
    if (match) {
      ids[stage] = match.id;
      used.add(match.id);
    }
  }
  return { flow, goal: text, criteria: [''], members: order.map(s => ids[s] ?? ''), auto_fix_limit: 0 };
}

type TeamRow = { member: string; duty?: BmadDuty | null } &
  ({ stage: BmadStage | PluginStageId } | { stage: 'specialist'; role: string });

function teamRows(form: BmadSpec): TeamRow[] {
  return taskStages(form).map((stage, i) => typeof stage === 'string'
    ? { stage, member: form.members[i], duty: form.duties?.[i] }
    : 'plugin' in stage ? { stage: form.plugin_stages![stage.plugin].id, member: form.members[i], duty: form.duties?.[i] }
    : { stage: 'specialist', role: form.specialist_roles![stage.specialist], member: form.members[i], duty: form.duties?.[i] });
}

export function specialistRows(form: BmadSpec) {
  return teamRows(form).flatMap(row => row.stage === 'specialist' ? [{ role: row.role, member: row.member }] : []);
}

function saveRows(form: BmadSpec, rows: TeamRow[]): BmadSpec {
  const plugins: NonNullable<BmadSpec['plugin_stages']> = [];
  const extras: ExtraStage[] = [];
  const extra_positions: number[] = [];
  const specialist_roles: string[] = [];
  const specialist_positions: number[] = [];
  rows.forEach((row, index) => {
    if (row.stage === 'specialist') {
      specialist_roles.push(row.role);
      specialist_positions.push(index);
    } else if (isPluginStage(row.stage)) {
      plugins.push({ id: row.stage, position: index });
    } else if (isExtra(row.stage)) {
      extras.push(row.stage);
      extra_positions.push(index);
    }
  });
  const next = { ...form, extras, extra_positions, specialist_roles, specialist_positions, members: rows.map(row => row.member) };
  if (plugins.length) next.plugin_stages = plugins;
  else delete next.plugin_stages;
  if (rows.some(row => row.duty)) next.duties = rows.map(row => row.duty ?? null);
  else delete next.duties;
  return next;
}

export function editableTeam(form: BmadSpec): BmadSpec {
  // Old business analysis replaced the required analysis step.
  if (!form.extras?.includes('business') || form.extra_positions?.length) return form;
  const rows = teamRows(form);
  const design = rows.find(row => row.stage === 'design')!;
  rows.splice(rows.findIndex(row => row.stage === 'business'), 0, { stage: 'analyze', member: design.member });
  return saveRows(form, rows);
}

export function moveAssignment(form: BmadSpec, from: number, to: number): BmadSpec {
  const rows = teamRows(form);
  const row = rows[from];
  if (!row || !rows[to] || from === to || (row.stage !== 'specialist' && !isExtra(row.stage) && !isPluginStage(row.stage))) return form;
  rows.splice(from, 1);
  rows.splice(to, 0, row);
  return saveRows(form, rows);
}

function extraMember(stage: ExtraStage, members: Agent[], agents: Agent[]) {
  const matches = (a: Agent) => a.skill_ids.includes(skills[stage]) || roles[stage].test(a.role);
  const match = realFirst(members).find(matches) ?? preferred(agents, group =>
    group.find(matches) ?? group.find(a => a.name === specialists[stage].name));
  return !match ? 'new:' + specialists[stage].template
    : members.some(m => m.id === match.id) ? match.id : 'invite:' + match.id;
}

export function configureTeam(form: BmadSpec, extras: ExtraStage[], members: Agent[], agents: Agent[]): BmadSpec {
  if (form.flow !== 'feature') return form;
  const rows = teamRows(form).filter(row => !isExtra(row.stage) || extras.includes(row.stage));
  for (const stage of extras) {
    if (!rows.some(row => row.stage === stage)) rows.push({ stage, member: extraMember(stage, members, agents) });
  }
  return saveRows(form, rows);
}

export function changeRole(form: BmadSpec, members: Agent[], agents: Agent[],
    previous?: ExtraStage | { specialist: number } | { plugin: number }, next?: ExtraStage | { role: string } | { plugin: PluginStageId; skills: string[] }) {
  const rows = teamRows(form);
  const index = previous === undefined ? rows.length : taskStages(form).findIndex(s =>
    typeof previous === 'string' ? s === previous : typeof s === 'object' && ('plugin' in previous
      ? 'plugin' in s && s.plugin === previous.plugin : 'specialist' in s && s.specialist === previous.specialist));
  if (index < 0) return form;
  const [removed] = rows.splice(index, 1);
  if (typeof next === 'string') {
    if (form.flow !== 'feature' || rows.some(row => row.stage === next)) return form;
    rows.splice(index, 0, { stage: next, member: extraMember(next, members, agents) });
  } else if (next && 'plugin' in next) {
    if (rows.some(row => row.stage === next.plugin) || rows.filter(r => isPluginStage(r.stage)).length >= maxPluginStages) return form;
    const member = preferred(members, group => next.skills.map(skill => group.find(a => a.skill_ids.includes(skill) ||
      a.skill_ids.includes(next.plugin.split(':')[0] + ':' + skill))).find(Boolean));
    rows.splice(index, 0, { stage: next.plugin, member: member?.id ?? '' });
  } else if (next) {
    const match = (a: Agent) => !!next.role && a.role.trim() === next.role;
    const local = realFirst(members).find(match);
    const other = realFirst(agents).find(match);
    const member = (removed?.stage === 'specialist' && removed.member) || local?.id || (other ? 'invite:' + other.id : '');
    rows.splice(index, 0, { stage: 'specialist', role: next.role, member });
  }
  return saveRows(form, rows);
}

export function rankedCandidates(ids: string[], byId: Map<string, Agent>) {
  return realFirst(ids.flatMap(id => byId.get(id) ?? []));
}

function matchCandidates(rows: TeamRow[], members: Agent[]) {
  const group = new Map(members.map(a => [a.id, a]));
  const specialists = new Map<string, Set<string>>();
  let developer = '';
  for (const row of rows) {
    const role = row.stage === 'specialist' ? row.role.trim().toLowerCase() : undefined;
    const taken = role && specialists.get(role);
    if (row.duty?.candidates) {
      row.member = rankedCandidates(row.duty.candidates, group).find(({ id }) =>
        (!(row.stage === 'test' || row.stage === 'review') || id !== developer) &&
        (!taken || !taken.has(id)))?.id ?? '';
    }
    if (row.stage === 'build') developer = row.member;
    if (role && row.member) {
      const ids = taken || new Set<string>();
      ids.add(row.member);
      specialists.set(role, ids);
    }
  }
}

export function fromBrief(brief: TaskBrief, members: Agent[], agents: Agent[]): BmadSpec {
  const form = { ...initialSpec(members, brief.flow, brief.goal), criteria: brief.criteria,
    preview_before_build: brief.confirmAfter?.includes('ui_design') };
  if (!brief.team) return recommendedSpec(form, brief.recommendedRoles, members, agents);
  const rows: TeamRow[] = brief.team.map(({ stage, ...duty }) => ({
    stage, role: duty.role, duty, member: '',
  }));
  matchCandidates(rows, members);
  return previewFirst(saveRows({ ...form, build_serial: false, test_serial: false }, rows));
}

export function confirmedSpec(form: BmadSpec): BmadSpec {
  if (!form.duties) return form;
  return { ...form, duties: form.duties.map(d => d && ({ role: d.role, task: d.task })) };
}

export function transferTeam(form: BmadSpec, members: Agent[], agents: Agent[]) {
  const base = initialSpec(members, form.flow, form.goal);
  const rows = teamRows(base);
  teamRows(form).forEach((row, i) => {
    if (row.stage !== 'specialist' && !isExtra(row.stage) && !isPluginStage(row.stage)) {
      rows[i].duty = row.duty;
      return;
    }
    if (row.duty?.candidates) {
      rows.splice(i, 0, row);
      return;
    }
    const id = row.member.replace(/^invite:/, '');
    const member = isExtra(row.stage) && (!id || id.startsWith('new:'))
      ? extraMember(row.stage, members, agents)
      : !id || members.some(m => m.id === id) ? id : 'invite:' + id;
    rows.splice(i, 0, { ...row, member });
  });
  matchCandidates(rows, members);
  return saveRows({ ...base, criteria: form.criteria, auto_fix_limit: form.auto_fix_limit,
    preview_before_build: form.preview_before_build, ...serialOptOuts(form) }, rows);
}

export function recommendedSpec(form: BmadSpec, recommendations: Recommendation[] | undefined, members: Agent[], agents: Agent[]) {
  const spec = configureTeam(form, recommendations?.map(item => roleStages[item.role]) ?? [], members, agents);
  return previewFirst(spec);
}

function previewFirst(spec: BmadSpec) {
  const list = taskStages(spec);
  const ui = list.indexOf('ui_design'), build = list.indexOf('build');
  return spec.preview_before_build && build >= 0 && ui > build ? moveAssignment(spec, ui, build) : spec;
}

export function restorePreview(form: BmadSpec): BmadSpec {
  const rows = teamRows(form);
  const build = rows.findIndex(r => r.stage === 'build');
  if (form.flow !== 'feature' || build < 0 || rows.some(r => r.stage === 'ui_design')) return form;
  rows.splice(build, 0, { stage: 'ui_design', member: rows[build].member });
  return saveRows(form, rows);
}

export function assignment(spec: BmadSpec | undefined, members: Agent[], agents = members) {
  const ids = spec?.members ?? [];
  const list = spec ? taskStages(spec) : [];
  const assigned = ids.map((id, i) => {
    const stage = list[i];
    if (stage && (typeof stage === 'object' || isExtra(stage))) {
      if (id.startsWith('invite:')) return agents.find(a => a.id === id.slice(7));
      if (isExtra(stage) && id === 'new:' + specialists[stage].template) return members.find(a => a.id === ids[list.indexOf('design')]);
    }
    return members.find(m => m.id === id);
  });
  const mocks = assigned.filter(a => a?.provider_id === 'mock').length;
  const mixed = mocks > 0 && assigned.some(a => a && a.provider_id !== 'mock');
  const developer = ids[list.indexOf('build')];
  const tester = ids[list.indexOf('test')];
  const reviewer = ids[list.indexOf('review')];
  const conflict = !!developer && developer === tester;
  const latePreview = !!spec?.preview_before_build && (!list.includes('ui_design') || list.indexOf('ui_design') >= list.indexOf('build'));
  const roles = spec?.specialist_roles ?? [];
  const incomplete = roles.length > maxSpecialists || roles.some(role =>
    !role.trim() || Array.from(role).length > 80 || /\p{Cc}/u.test(role));
  const pairs = list.flatMap((s, i) => typeof s === 'string' || 'plugin' in s || !assigned[i] || !roles[s.specialist].trim() ? [] :
    [JSON.stringify([roles[s.specialist].trim().toLowerCase(), assigned[i]?.id])]);
  const duplicate = new Set(pairs).size !== pairs.length;
  const criteria = spec?.criteria.map(s => s.trim()).filter(Boolean) ?? [];
  const tooLong = !!spec && exceedsBmadLimits({ goal: spec.goal, criteria });
  return {
    assigned, demo: mocks > 0, mixed, criteria, tooLong, duplicate, sameReviewer: !!developer && developer === reviewer,
    latePreview, valid: !latePreview && !duplicate && !incomplete && !tooLong && !!spec?.goal.trim() && !!criteria.length && !conflict
      && assigned.length === list.length && assigned.every(Boolean),
  };
}
