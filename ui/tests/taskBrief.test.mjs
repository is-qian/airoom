import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { parseTaskBrief } from '../src/taskBrief.ts';
import { transferDraft } from '../src/transferDraft.ts';

const card = spec => '```bmad-task\n' + JSON.stringify(spec) + '\n```';
const spec = { flow: 'fix', goal: '修复重连\n不改变独占行为', criteria: ['恢复通信；能收发', '主动关闭不重连'] };

test('the built-in skill example works with the actual task parser', () => {
  const skill = readFileSync(new URL('../../crates/airoom-core/skills/bmad-task-brief/SKILL.md', import.meta.url), 'utf8');
  const example = skill.match(/```bmad-task[\s\S]*?```/)[0];
  const result = parseTaskBrief(example).spec;
  assert.equal(result.flow, 'feature');
  assert.equal(result.criteria.length, 2);
  assert.match(result.goal, /串口/);
});

test('all workflows preserve the exact criteria and exclude the private introduction', () => {
  for (const flow of ['feature', 'fix', 'review']) {
    const message = ('私聊说明\n' + card({ ...spec, flow })).replaceAll('\n', '\r\n');
    const result = transferDraft(message, 'zh', 'feature');
    assert.deepEqual(result, { ...spec, flow, explicit: true, source: 'brief' });
    assert.equal(parseTaskBrief(message).introduction, '私聊说明');
  }
});

test('ambiguous and malformed cards cannot turn the surrounding chat into requirements', () => {
  for (const invalid of [
    card(spec) + '\n' + card(spec), card(spec).slice(0, -1), card(spec) + '\n[BMAD_OK]',
    '```bmad-task\n{bad}\n```', card({ ...spec, flow: 'execute' }), card({ ...spec, members: ['a'] }),
    card({ ...spec, auto_fix_limit: 3 }), card({ ...spec, goal: '  ' }), card({ ...spec, criteria: [1] }),
    card({ ...spec, criteria: [] }), card({ ...spec, criteria: ['one\ntwo'] }), card({ ...spec, criteria: [' '] }),
  ]) {
    const draft = transferDraft('内部讨论\n' + invalid, 'zh', 'feature');
    assert.equal(draft.source, 'invalid');
    assert.equal(draft.goal, '');
    assert.deepEqual(draft.criteria, []);
  }
});

test('task limits match Rust Unicode character counts without truncation', () => {
  const max = { ...spec, goal: '🧪'.repeat(12000), criteria: Array(24).fill('字'.repeat(500)) };
  assert.deepEqual(parseTaskBrief(card(max)).spec, max);
  assert.equal(parseTaskBrief(card({ ...max, goal: max.goal + 'A' })), null);
  assert.equal(parseTaskBrief(card({ ...max, criteria: [...max.criteria, 'another'] })), null);
  assert.equal(parseTaskBrief(card({ ...max, criteria: ['字'.repeat(501)] })), null);
});

test('plain selected text and existing Markdown handoffs still work', () => {
  const plain = transferDraft('支持右键转交', 'zh', 'feature');
  assert.equal(plain.explicit, false);
  assert.equal(plain.goal, '支持右键转交');
  assert.ok(plain.criteria.length);
  const md = transferDraft('任务要求：修复重连\n## 验收标准\n- [ ] 能收发\n- 主动关闭不重连', 'zh', 'feature');
  assert.equal(md.goal, '修复重连');
  assert.deepEqual(md.criteria, ['能收发', '主动关闭不重连']);
});

test('role recommendations are limited to the feature workflow and never authorize actions', () => {
  const ux = {role: 'ui_designer', reason: '先确认预览'};
  const feature = {...spec, flow: 'feature', recommendedRoles: [ux], confirmAfter: ['ui_design']};
  assert.deepEqual(parseTaskBrief(card(feature)).spec, feature);
  assert.deepEqual(transferDraft(card(feature), 'zh', 'feature').recommendedRoles, [ux]);
  for (const patch of [
    {flow:'fix'}, {test_serial:true}, {build_serial:true}, {recommendedRoles:[ux, ux]}, {recommendedRoles:[]},
    {recommendedRoles:[{...ux, role:'__proto__'}]}, {recommendedRoles:[{...ux, reason:' '}]},
    {recommendedRoles:[{...ux, id:'a'}]}, {confirmAfter:['build']}, {recommendedRoles:[{...ux, reason:'a'.repeat(201)}]},
  ]) assert.equal(parseTaskBrief(card({...feature,...patch})), null);
});
