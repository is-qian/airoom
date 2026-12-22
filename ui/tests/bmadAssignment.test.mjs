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

test('new tasks reject self-testing and mixed models, old tasks preserve review position', () => {
  const spec = { ...initialSpec(team, 'feature', 'goal'), criteria: ['check'] };
  assert.ok(assignment(spec, team).valid);
  spec.members[3] = spec.members[2];
  assert.ok(!assignment(spec, team).valid);
  spec.members.splice(3, 1);
  assert.deepEqual(taskStages(spec), ['analyze', 'design', 'build', 'review']);
  assert.ok(!assignment(spec, team.map(a => a.id === 'Carol' ? { ...a, provider_id: 'mock' } : a)).valid);
  assert.deepEqual(taskStages({ flow: 'fix', members: ['d', 'r'] }), ['build', 'review']);
});

test('optional roles have a fixed order and can be removed without changing other assignments', async () => {
  const {configureTeam, recommendedSpec} = await import('../src/bmadAssignment.ts');
  const base = { ...initialSpec(team, 'feature', 'goal'), criteria: ['check'] };
  const ux = agent('artist', 'Designer', ['ux-design']);
  const all = [...team, ux];
  const roles = ['po', 'ui_designer', 'analyst', 'pm'].map(role => ({role, reason: 'reason'}));
  const full = recommendedSpec(base, roles, team, all);
  assert.deepEqual(taskStages(full), ['business', 'product', 'design', 'ui_design', 'breakdown', 'build', 'test', 'review']);
  assert.deepEqual(full.members, ['Mary', 'new:bmad-pm', 'Alice', 'invite:artist', 'new:bmad-po', 'Amelia', 'Bob', 'Carol']);
  assert.ok(assignment(full, team, all).valid);
  assert.deepEqual(configureTeam(full, [], team, all).members, base.members);
  assert.equal(configureTeam(base, ['ui_design'], team, team).members[2], 'new:bmad-ux');
  assert.equal(configureTeam(base, ['ui_design'], all, all).members[2], 'artist');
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
