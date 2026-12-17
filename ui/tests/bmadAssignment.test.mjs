import assert from 'node:assert/strict';
import test from 'node:test';
import { initialSpec, assignment, taskStages } from '../src/bmadAssignment.ts';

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
