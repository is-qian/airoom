import assert from 'node:assert/strict';
import test from 'node:test';
import { initialSpec, assignment, taskStages, testFollowUp } from '../src/bmadAssignment.ts';

const agent = (id, role, skill_ids = [], provider_id = 'real') => ({ id, role, skill_ids, provider_id });
const team = [
  agent('Alice', '系统架构师 / 固件开发', ['bmad-task-brief']),
  agent('Bob', '硬件测试 / 串口联调'),
  agent('Carol', '质量审查 / 纪要记录'),
  agent('Mary', '业务分析师', ['requirements-clarification']),
  agent('Amelia', '开发工程师 / 嵌入式', ['implementation-verification']),
];

test('legacy roles fill the right stages independently of group order', () => {
  for (const members of [team, [...team].reverse()]) {
    assert.deepEqual(initialSpec(members, 'feature', '').members, ['Alice', 'Alice', 'Amelia', 'Bob', 'Carol']);
    assert.deepEqual(initialSpec(members, 'fix', '').members, ['Amelia', 'Bob', 'Carol']);
    assert.deepEqual(initialSpec(members, 'review', '').members, ['Carol']);
  }
});

test('the tester takes priority over an architect with test design skills', () => {
  const people = [
    agent('a', 'System Architect', ['architecture-design', 'test-design']),
    agent('d', 'Developer / Embedded', ['implementation-verification']),
    agent('r', 'QA Reviewer / Technical Scribe', ['code-review']),
    agent('t', 'Test & Acceptance Engineer', ['test-design']),
  ];
  assert.deepEqual(initialSpec(people, 'fix', '').members, ['d', 't', 'r']);
  assert.equal(initialSpec([team[1], team[2]], 'fix', '').members[0], '');
});

test('new tasks reject self-testing, old tasks preserve review position', () => {
  const spec = { ...initialSpec(team, 'feature', 'goal'), criteria: ['check'] };
  assert.ok(assignment(spec, team).valid);
  spec.members[3] = spec.members[2];
  assert.ok(!assignment(spec, team).valid);
  spec.members.splice(3, 1);
  assert.deepEqual(taskStages(spec), ['analyze', 'design', 'build', 'review']);
  assert.ok(assignment(spec, team.map(a => a.id === 'Carol' ? { ...a, provider_id: 'mock' } : a)).valid);
  assert.deepEqual(taskStages({ flow: 'fix', members: ['d', 'r'] }), ['build', 'review']);
});

test('optional roles append in recommendation order and can be removed without changing other assignments', async () => {
  const {configureTeam, recommendedSpec} = await import('../src/bmadAssignment.ts');
  const base = { ...initialSpec(team, 'feature', 'goal'), criteria: ['check'] };
  const ux = agent('artist', 'Designer', ['ux-design']);
  const all = [...team, ux];
  const roles = ['po', 'ui_designer', 'analyst', 'pm'].map(role => ({role, reason: 'reason'}));
  const full = recommendedSpec(base, roles, team, all);
  assert.deepEqual(taskStages(full), [...taskStages(base), 'breakdown', 'ui_design', 'business', 'product']);
  assert.deepEqual(full.members, [...base.members, 'new:bmad-po', 'invite:artist', 'Mary', 'new:bmad-pm']);
  assert.ok(assignment(full, team, all).valid);
  assert.deepEqual(configureTeam(full, [], team, all).members, base.members);
  assert.equal(configureTeam(base, ['ui_design'], team, team).members[5], 'new:bmad-ux');
  assert.equal(configureTeam(base, ['ui_design'], all, all).members[5], 'artist');
  assert.equal(configureTeam(initialSpec(team, 'fix', ''), ['ui_design'], team, all).members.length, 3);
});

test('serial defaults require a capable specialist and respect explicit opt-out', async () => {
  const { serialAccess } = await import('../src/bmadAssignment.ts');
  const members = team.map(a => ({ ...a, can_use_serial: a.id === 'Bob' }));
  for (const flow of ['feature', 'fix']) {
    const spec = initialSpec(members, flow, 'goal');
    const access = (form = spec, people = members) => serialAccess(form, people, ['real'], 'test');
    assert.equal(access().enabled, true);
    assert.equal(access({ ...spec, test_serial: false }).enabled, false);
    assert.equal(access({ ...spec, test_serial: true }, team).enabled, false);
    assert.equal(serialAccess(spec, members, [], 'test').enabled, false);
    const custom = members.map(a => ({ ...a, role: 'Custom' }));
    assert.equal(access(spec, custom).enabled, false);
    assert.equal(access({ ...spec, test_serial: true }, custom).enabled, true);
  }
  assert.equal(serialAccess(initialSpec(members, 'review', ''), members, ['real'], 'test').available, false);
  assert.equal(serialAccess({ flow: 'fix', members: ['Amelia', 'Bob'] }, members, ['real'], 'test').enabled, false);
});

test('build and test serial grants have separate defaults and never cross stages', async () => {
  const { serialSettings, serialOptOuts, configureTeam } = await import('../src/bmadAssignment.ts');
  const people = team.map(a => ({ ...a, can_use_serial: true }));
  const access = (form, members = people, providers = ['real']) => serialSettings(form, members, providers);
  const neither = { build_serial: false, test_serial: false };
  const both = { build_serial: true, test_serial: true };
  for (const flow of ['feature', 'fix']) {
    const spec = initialSpec(people, flow, 'goal');
    assert.deepEqual(access(spec), both);
    assert.deepEqual(access(configureTeam(spec, ['ui_design'], people, people)), both);
    assert.deepEqual(access({ ...spec, ...neither }), neither);
    assert.deepEqual(access({ ...spec, build_serial: false }), { ...both, build_serial: false });
    assert.deepEqual(access({ ...spec, test_serial: false }), { ...both, test_serial: false });
    assert.deepEqual(access({ ...spec, ...both }, people, []), neither);
    const denied = people.map(a => a.id === 'Amelia' ? { ...a, can_use_serial: false } : a);
    assert.deepEqual(access({ ...spec, ...both }, denied), { ...both, build_serial: false });
    const custom = people.map(a => a.id === 'Amelia' ? { ...a, role: 'Custom' } : a);
    assert.deepEqual(access(spec, custom), { ...both, build_serial: false });
    assert.deepEqual(access({ ...spec, build_serial: true }, custom), both);
    assert.deepEqual(serialOptOuts({ ...spec, build_serial: false, test_serial: true }),
      { build_serial: false, test_serial: undefined });
  }
  assert.deepEqual(access({ ...initialSpec(people, 'review', ''), ...both }), neither);
  assert.deepEqual(access({ flow: 'fix', members: ['Amelia', 'Carol'], ...both }), neither);
});

test('test follow-up requires new input without blocking a newly granted serial permission', () => {
  const task = {
    status: 'awaiting_user', revision: 2, spec: { test_serial: true },
    reports: [
      { stage: 'test', revision: 2, decision: true, content: '用户确认并继续。target A' },
      { stage: 'test', revision: 2, test_wait: 'serial_not_opened' },
    ],
  };
  for (const wait of ['serial_not_opened', 'serial_error', 'device_evidence', 'repeated']) {
    task.reports[1].test_wait = wait;
    assert.deepEqual(testFollowUp(task, ' '), { wait, valid: false });
    assert.equal(testFollowUp(task, ' target A ').valid, false);
    assert.equal(testFollowUp(task, 'target B').valid, true);
  }
  task.reports[1].test_wait = 'serial_access';
  assert.equal(testFollowUp(task, ''), undefined);
  task.spec.test_serial = false;
  assert.equal(testFollowUp(task, '').valid, false);
  task.status = 'acceptance';
  assert.equal(testFollowUp(task, ''), undefined);
  task.status = 'awaiting_user';
  task.revision++;
  assert.equal(testFollowUp(task, ''), undefined);
});

test('adding, replacing and removing specialists keeps all unrelated owners and serial choices', async () => {
  const { changeRole, specialistRows, stepName, transferTeam } = await import('../src/bmadAssignment.ts');
  const id = agent('designer', 'ID 设计工程师');
  const pcba = agent('board', 'PCBA 工程师');
  const group = [...team, id];
  const all = [...group, pcba];
  for (const flow of ['feature', 'fix', 'review']) {
    const base = { ...initialSpec(group, flow, 'goal'), criteria: ['check'], test_serial: false };
    const empty = changeRole(base, group, all, undefined, { role: '' });
    assert.ok(!assignment(empty, group, all).valid);
    const first = changeRole(empty, group, all, { specialist: 0 }, { role: id.role });
    const both = changeRole(first, group, all, undefined, { role: pcba.role });
    assert.deepEqual(specialistRows(both), [
      { role: id.role, member: id.id }, { role: pcba.role, member: 'invite:board' },
    ]);
    const steps = taskStages(both);
    assert.deepEqual(steps.slice(0, -2), taskStages(base));
    assert.equal(stepName(both, steps.at(-2), {}), id.role);
    assert.equal(stepName(both, steps.at(-1), {}), pcba.role);
    assert.ok(assignment(both, group, all).valid);
    assert.ok(!assignment(both, group).valid);
    const moved = transferTeam(both, [...team, pcba], all);
    assert.deepEqual(specialistRows(moved).map(r => r.member), ['invite:designer', 'board']);
    const one = changeRole(both, group, all, { specialist: 0 });
    assert.equal(specialistRows(one)[0].member, 'invite:board');
    const original = changeRole(one, group, all, { specialist: 0 });
    assert.deepEqual(original.members, base.members);
    assert.equal(original.test_serial, false);
    assert.deepEqual(taskStages(original), taskStages(base));
  }
});

test('custom roles coexist with specialist templates without duplicate assignments', async () => {
  const { changeRole, specialistRows } = await import('../src/bmadAssignment.ts');
  const base = { ...initialSpec(team, 'feature', 'goal'), criteria: ['check'] };
  const first = changeRole(base, team, team, undefined, { role: 'Future role' });
  first.members[5] = 'Alice';
  const second = changeRole(first, team, team, undefined, { role: 'future role' });
  second.members[6] = 'Alice';
  assert.equal(assignment(second, team).valid, false);
  second.members[6] = 'Bob';
  assert.ok(assignment(second, team).valid);
  const preview = changeRole(second, team, team, { specialist: 0 }, 'ui_design');
  assert.deepEqual(preview.members, [...base.members, 'new:bmad-ux', 'Bob']);
  assert.deepEqual(specialistRows(preview), [{role: 'future role', member: 'Bob'}]);
  const product = changeRole(preview, team, team, 'ui_design', 'product');
  assert.deepEqual(product.members, [...base.members, 'new:bmad-pm', 'Bob']);
  assert.ok(assignment(product, team).valid);
  assert.deepEqual(changeRole(product, team, team, 'product').extras, []);
});

test('specialists move with their employee across all stages and persist through group transfer', async () => {
  const { changeRole, moveAssignment, transferTeam, serialSettings, specialistRows } = await import('../src/bmadAssignment.ts');
  const group = team.map(a => ({ ...a, can_use_serial: true }));
  const all = [...group, agent('expert', 'Expert')];
  for (const flow of ['feature', 'fix', 'review']) {
    const base = { ...initialSpec(group, flow, 'goal'), criteria: ['check'], test_serial: false };
    const first = changeRole(base, group, all, undefined, { role: team[1].role });
    let form = changeRole(first, group, all, undefined, { role: 'Expert' });
    const last = form.members.length - 1;
    assert.equal(moveAssignment(form, last, last + 1), form);
    for (let i = last; i > 0; --i) {
      form = moveAssignment(form, i, i - 1);
      assert.equal(form.members[i - 1], 'invite:expert');
      assert.equal(form.specialist_roles[0], 'Expert');
      assert.deepEqual(taskStages(form).filter(s => typeof s === 'string'), taskStages(base));
      assert.ok(assignment(form, group, all).valid);
      assert.deepEqual(serialSettings(form, group, ['real']), serialSettings(base, group, ['real']));
      const transferred = transferTeam(JSON.parse(JSON.stringify(form)), all, all);
      assert.deepEqual(taskStages(transferred), taskStages(form));
      assert.deepEqual(specialistRows(transferred)[0], { role: 'Expert', member: 'expert' });
    }
    assert.equal(moveAssignment(form, 0, -1), form);
    assert.equal(moveAssignment(form, 1, 0), form);
    const down = moveAssignment(form, 0, 1);
    assert.deepEqual(down.specialist_positions, [1, last]);
    assert.deepEqual(changeRole(down, group, all, { specialist: 0 }).members, first.members);
  }
});

test('legacy positions and the required analyst survive edits with specialists before analysis', async () => {
  const { changeRole, moveAssignment } = await import('../src/bmadAssignment.ts');
  const base = initialSpec(team, 'feature', 'goal');
  const legacy = { ...base, specialist_roles: ['Expert'], members: ['Alice', 'Bob', ...base.members.slice(1)] };
  assert.deepEqual(taskStages(legacy), ['analyze', { specialist: 0 }, 'design', 'build', 'test', 'review']);
  const form = moveAssignment(legacy, 1, -1);
  const append = changeRole(form, team, team, undefined, { role: '' });
  const business = changeRole(append, team, team, { specialist: 1 }, 'business');
  assert.deepEqual(business.members, [...form.members, 'Mary']);
  assert.deepEqual(changeRole(business, team, team, 'business').members, form.members);
  assert.deepEqual(taskStages({ ...initialSpec(team, 'fix', ''), specialist_roles: ['Expert'] })[0], { specialist: 0 });
});

test('all optional roles stay in place on selection and move freely across fixed assignments', async () => {
  const { changeRole, moveAssignment, transferTeam } = await import('../src/bmadAssignment.ts');
  const base = { ...initialSpec(team, 'feature', 'goal'), criteria: ['test'] };
  const extras = ['business', 'product', 'ui_design', 'breakdown'];
  let form = base;
  for (const stage of extras) {
    const blank = changeRole(form, team, team, undefined, { role: '' });
    form = changeRole(blank, team, team, { specialist: 0 }, stage);
    assert.equal(taskStages(form).at(-1), stage);
    assert.deepEqual(form.members.slice(0, 5), base.members);
  }
  form = changeRole(form, team, team, undefined, { role: team[1].role });
  const expected = [...taskStages(base), ...extras, { specialist: 0 }];
  assert.deepEqual(taskStages(form), expected);
  for (const [i, stage] of expected.entries()) {
    for (let to = 0; to < expected.length; to++) {
      const result = moveAssignment(form, i, to);
      if (i < 5 || i === to) {
        assert.equal(result, form);
        continue;
      }
      const order = [...expected];
      order.splice(i, 1);
      order.splice(to, 0, stage);
      assert.deepEqual(taskStages(result), order);
      assert.equal(result.members[to], form.members[i]);
      assert.ok(assignment(result, team).valid);
      const transferred = transferTeam(JSON.parse(JSON.stringify(result)), team, team);
      assert.deepEqual(taskStages(transferred), order);
      assert.deepEqual(transferred.members, result.members);
    }
  }
  const first = moveAssignment(form, 5, 0);
  const replace = changeRole(first, team, team, 'business', { role: team[0].role });
  assert.deepEqual(taskStages(replace)[0], { specialist: 0 });
  assert.deepEqual(replace.members.slice(1), first.members.slice(1));
  const restored = changeRole(replace, team, team, { specialist: 0 }, 'business');
  assert.deepEqual(restored, first);
});

test('old tasks keep their original analysis until the user edits the team', async () => {
  const { editableTeam, changeRole } = await import('../src/bmadAssignment.ts');
  const old = { ...initialSpec(team, 'feature', 'goal'), extras: ['product', 'business'],
    members: ['Mary', 'Alice', 'Bob', 'Carol', 'Amelia', 'Bob', 'Carol'],
    specialist_roles: ['Advisor'], specialist_positions: [2] };
  const order = ['business', 'product', { specialist: 0 }, 'design', 'build', 'test', 'review'];
  assert.deepEqual(taskStages(old), order);
  const draft = editableTeam(old);
  assert.deepEqual(taskStages(draft), ['analyze', ...order]);
  assert.deepEqual(draft.members, ['Carol', ...old.members]);
  assert.deepEqual(taskStages(old), order);
  const removed = changeRole(draft, team, team, 'business');
  assert.deepEqual(taskStages(removed), ['analyze', ...order.slice(1)]);
  assert.deepEqual(removed.members, ['Carol', ...old.members.slice(1)]);
});

test('an explicit preview request survives group transfer and checks the chosen order', async () => {
  const { moveAssignment, transferTeam, recommendedSpec, restorePreview, changeRole } = await import('../src/bmadAssignment.ts');
  const form = recommendedSpec({ ...initialSpec(team, 'feature', 'goal'), criteria: ['preview'], preview_before_build: true },
    [{ role: 'ui_designer', reason: 'preview' }], team, team);
  const draft = transferTeam(form, team, team);
  assert.equal(taskStages(draft)[2], 'ui_design');
  assert.ok(assignment(draft, team).valid);
  const late = moveAssignment(draft, 2, 5);
  assert.ok(assignment(late, team).latePreview);
  assert.ok(!assignment(late, team).valid);
  const removed = changeRole(draft, team, team, 'ui_design');
  assert.ok(!assignment(removed, team).valid);
  assert.ok(assignment({ ...removed, preview_before_build: false }, team).valid);
  const restored = restorePreview(removed);
  assert.ok(assignment(restored, team).valid);
  assert.equal(restored.members[2], restored.members[3]);
  assert.equal(restorePreview(restored), restored);
});

const duty = (stage, role, ...candidates) => ({ stage, role, task: '负责' + role, candidates });
test('a real architect can work with mock specialists and suitable real candidates always win', async () => {
  const { changeRole } = await import('../src/bmadAssignment.ts');
  const group = team.map(a => a.id === 'Alice' ? a : { ...a, provider_id: 'mock' });
  const form = { ...initialSpec(group, 'feature', 'goal'), criteria: ['check'] };
  assert.deepEqual(form.members, ['Alice', 'Alice', 'Amelia', 'Bob', 'Carol']);
  assert.ok(assignment(form, group).valid && assignment(form, group).mixed);
  const real = [...group, agent('dev', 'Developer'), agent('analyst', '业务分析师'),
    agent('layout', 'PCB', ['boards:route']), agent('pcb', 'PCB', ['layout'], 'mock')];
  assert.equal(initialSpec(real, 'feature', 'goal').members[2], 'dev');
  for (const [role, expected] of [['business', 'analyst'], [{ role: 'PCB' }, 'layout'],
    [{ plugin: 'boards:layout', skills: ['layout', 'route'] }, 'layout']]) {
    assert.equal(changeRole(form, real, real, undefined, role).members.at(-1), expected);
  }
});

test('candidate matching preserves order within each model type and falls back only in the selected group', async () => {
  const { fromBrief, transferTeam, rankedCandidates } = await import('../src/bmadAssignment.ts');
  const group = [...team, agent('m1', 'Developer', [], 'mock'), agent('m2', 'Developer', [], 'mock')];
  const ids = ['m2', 'Amelia', 'm1', 'Alice'];
  const brief = { flow: 'fix', goal: 'goal', criteria: ['check'], team: [
    duty('build', '开发', ...ids), duty('test', '测试', 'Amelia', 'm2'), duty('review', '审查', 'Carol'),
  ] };
  assert.deepEqual(rankedCandidates(ids, new Map(group.map(a => [a.id, a]))).map(a => a.id),
    ['Amelia', 'Alice', 'm2', 'm1']);
  const direct = fromBrief(brief, group, group);
  assert.deepEqual(direct.members, ['Amelia', 'm2', 'Carol']);
  assert.ok(assignment(direct, group).valid);
  const smaller = group.filter(a => !['Amelia', 'Alice'].includes(a.id));
  const fallback = transferTeam(direct, smaller, group);
  assert.deepEqual(fallback.members, ['m2', '', 'Carol']);
  assert.ok(!assignment(fallback, smaller).valid);
  assert.deepEqual(transferTeam(fallback, group, group).members, direct.members);
  assert.deepEqual(ids, ['m2', 'Amelia', 'm1', 'Alice']);
});

const planned = { flow: 'feature', goal: '板卡设计', criteria: ['验收'], team: [
  duty('analyze', '架构师', 'Alice'), duty('specialist', '原理图工程师', 'Iris', 'Mary'),
  duty('design', '硬件架构师', 'Ada', 'Alice'), duty('build', 'PCB 工程师', 'gone', 'Leo', 'Amelia'),
  duty('test', '板级测试工程师', 'Leo', 'Amelia', 'Bob'), duty('review', '硬件审查工程师', 'Nora', 'Carol'),
] };

test('direct creation and DM transfer match in candidate order and rematch after dragging and changing group', async () => {
  const { fromBrief, confirmedSpec, transferTeam, moveAssignment } = await import('../src/bmadAssignment.ts');
  const all = [...team, ...['Ada', 'Iris', 'Leo', 'Nora'].map(id => agent(id, id))];
  const direct = fromBrief(planned, team, all);
  const empty = fromBrief(planned, [], all);
  assert.deepEqual(empty.members, Array(6).fill(''));
  assert.deepEqual(transferTeam(empty, team, all), direct);
  assert.deepEqual(direct.members, ['Alice', 'Mary', 'Alice', 'Amelia', 'Bob', 'Carol']);
  assert.equal(direct.build_serial, false);
  assert.equal(direct.test_serial, false);
  const moved = moveAssignment(direct, 1, 4);
  const changed = transferTeam(moved, all, all);
  assert.deepEqual(changed.members, ['Alice', 'Ada', 'Leo', 'Amelia', 'Iris', 'Nora']);
  assert.deepEqual(changed.specialist_positions, [4]);
  assert.equal(changed.duties[4].task, '负责原理图工程师');
  assert.ok(assignment(changed, all).valid);
  const saved = confirmedSpec(changed);
  assert.ok(!JSON.stringify(saved).includes('candidates'));
  assert.deepEqual(saved.duties[2], { role: 'PCB 工程师', task: '负责PCB 工程师' });
  assert.deepEqual(transferTeam(changed, team, all), moved);
});

test('missing candidates stay empty without inviting, creating or substituting employees', async () => {
  const { fromBrief, transferTeam, changeRole } = await import('../src/bmadAssignment.ts');
  const brief = { ...planned, confirmAfter: ['ui_design'], team: [
    ...planned.team, duty('ui_design', '界面设计'), duty('specialist', '机械设计', 'outside'),
  ] };
  const all = [...team, agent('outside', '机械设计')];
  const form = transferTeam(fromBrief(brief, [], all), team, all);
  assert.deepEqual(form.members, ['Alice', 'Mary', 'Alice', '', 'Amelia', 'Bob', 'Carol', '']);
  assert.equal(form.duties[3].role, '界面设计');
  assert.equal(assignment(form, team, all).valid, false);
  const removed = changeRole(form, team, all, { specialist: 1 });
  assert.equal(removed.duties.at(-1).role, '硬件审查工程师');
  assert.equal(transferTeam(removed, all, all).members[3], '');
  const repeated = fromBrief({ ...planned, team: [...planned.team,
    duty('specialist', '原理图工程师', 'Mary', 'Alice')] }, team, team);
  assert.equal(repeated.members.at(-1), 'Alice');
});

test('plugin assignments stay aligned across drag, transfer, disabled extensions and removal', async () => {
  const { fromBrief, transferTeam, changeRole, confirmedSpec, moveAssignment, availableStages, unavailableStages } =
    await import('../src/bmadAssignment.ts');
  const catalog = {
    'boards:layout': { flows: ['feature', 'fix'], skills: ['layout'] },
    'boards:review': { flows: ['review'], skills: [] },
  };
  const row = (stage, ...candidates) => ({ stage, role: stage, task: 'do ' + stage, candidates });
  const plan = { flow: 'feature', goal: 'board', criteria: ['check'], team: [
    row('analyze', 'Alice'), row('design', 'Alice'), row('boards:layout', 'Leo', 'Alice'),
    row('specialist', 'Bob'), row('build', 'Amelia'), row('test', 'Bob'), row('review', 'Carol'),
  ] };
  const agents = [...team, agent('Leo', 'PCB', ['boards:layout'])];
  const form = fromBrief(plan, team, agents);
  assert.equal(form.members[2], 'Alice');
  assert.deepEqual(availableStages(form, catalog).map(([id]) => id), ['boards:layout']);
  assert.deepEqual(unavailableStages(form, {}), [{ id: 'boards:layout', position: 2 }]);
  assert.equal(unavailableStages(form, catalog).length, 0);
  assert.equal(unavailableStages({ ...form, extension: { plugin: 'other' } }, catalog).length, 1);
  const moved = transferTeam(moveAssignment(form, 2, 6), agents, agents);
  assert.deepEqual(taskStages(moved), ['analyze', 'design', { specialist: 0 }, 'build', 'test', 'review', { plugin: 0 }]);
  assert.equal(moved.members[6], 'Leo');
  assert.deepEqual(confirmedSpec(moved).duties[6], { role: 'boards:layout', task: 'do boards:layout' });
  const empty = changeRole(moved, agents, agents, { plugin: 0 });
  assert.equal(empty.plugin_stages, undefined);
  const next = { plugin: 'boards:layout', skills: ['layout'] };
  const added = changeRole(empty, agents, agents, undefined, next);
  assert.equal(added.members[6], 'Leo');
  assert.equal(changeRole(added, agents, agents, undefined, next), added);
  assert.ok(assignment(added, agents).valid);
});
