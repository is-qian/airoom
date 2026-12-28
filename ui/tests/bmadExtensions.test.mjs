import assert from 'node:assert/strict';
import test from 'node:test';
import { currentDesign, firmwareSnapshot, linkDesign, recommendTeam, reviewRows, setPreference, validLink } from '../src/bmadExtensions.ts';
import { serialSettings, transferTeam } from '../src/bmadAssignment.ts';
import { parseTaskBrief } from '../src/taskBrief.ts';

const form = {
  flow: 'feature', goal: 'Design', criteria: ['ERC'], members: ['a','a','b','c','d'], auto_fix_limit: 0,
};
const checks = ['ERC','DRC','CubeMX','Batch','Assembly','Simulation'];
const agent = (id, ...skill_ids) => ({
  id, name: id, role: id, provider_id: 'local', can_use_fs: true, can_use_serial: true, skill_ids,
});

test('opt-in and matching never implicitly authorize a serial port or a proposal', () => {
  const members = [
    agent('a', 'architecture-design'), agent('b', 'kicad-schematic'),
    agent('c', 'independent-testing'), agent('d', 'hardware-review'), agent('e','hardware-architecture'),
  ];
  const next = recommendTeam(linkDesign(form, checks), members);
  assert.deepEqual(next.members, ['a','e','b','c','d']);
  assert.deepEqual(serialSettings(next, members, ['local']), { build_serial: false, test_serial: false });
  assert.equal(serialSettings({ ...next, test_serial: undefined }, members, ['local']).test_serial, false);
  assert.equal(next.extension.propose, false);
  assert.equal(next.extension.planning_access, false);
  assert.equal(transferTeam(next, members, members).extension, undefined);
  assert.equal(form.extension, undefined);
  const brief = { flow: 'review', goal: 'Only review', criteria: ['DRC'], extension: next.extension };
  assert.equal(parseTaskBrief('```bmad-task\n' + JSON.stringify(brief) + '\n```'), null);
});

test('the report prioritizes selected errors without altering the evidence', () => {
  const result = { rows: [['DFM', 'error'], ['DRC', 'unverified'], ['ERC', 'warning'], ['DRC', 'error']] };
  const rows = reviewRows({ checks: ['ERC', 'DRC'], result });
  assert.deepEqual(rows, [result.rows[3], result.rows[2], result.rows[1]]);
  assert.equal(result.rows[0][0], 'DFM');
});

test('missing project, unavailable checks, stale JSON and reusing a factory batch fail validation', () => {
  const empty = linkDesign(form, checks).extension;
  assert.equal(validLink(empty, checks), false);
  const link = { ...empty, path: 'board.kicad_pro', revision: 'rev' };
  assert.equal(validLink(link, checks), true);
  assert.equal(validLink(link), false);
  assert.equal(validLink({ ...link, checks: [] }, checks), false);
  assert.equal(validLink({ ...link, inputs: '{"power":{"input":1}}' }, checks), false);
  assert.equal(validLink({ ...link, checks: ['Batch'], propose: true }, checks), false);
  assert.equal(validLink({ ...link, checks: ['Assembly'] }, checks), false);
  assert.equal(validLink({ ...link, checks: ['Simulation'] }, checks), false);
});

test('CubeMX snapshot keeps selected fields and mapping only', () => {
  const inputs = firmwareSnapshot('Mcu.CPN=ABC\r\nProjectManager.ProjectName=Ignored\nMcu.Package=T\nPA2.Signal=GPIO_Input\nPA13 (JTMS-SWDIO).Signal=SYS_JTMS-SWDIO\nPA2.GPIO_Label=TX\nPA2.Speed=X', '{"firmware":{"ref":"U7","expected":{"TX":"USART2_TX"}}}');
  const { firmware } = JSON.parse(inputs);
  assert.equal(firmware.ref, 'U7');
  assert.equal(firmware.expected.TX, 'USART2_TX');
  assert.equal(firmware.ioc.split('\n').length, 5);
  assert.ok(firmware.ioc.includes('PA13 (JTMS-SWDIO).Signal='));
  assert.doesNotMatch(inputs, /ProjectManager|Speed/);
  assert.throws(() => firmwareSnapshot('Mcu.Name=XYZ', ''));
  const link = { path: 'board.kicad_pro', revision: 'rev', checks: ['CubeMX'], inputs };
  assert.equal(validLink(link, checks), true);
  assert.equal(validLink(link, ['ERC','DRC']), false);
});

test('manual preferences are namespaced, reversible and preserve unrelated bindings', () => {
  const base = ['code-review','hardware-review','other:design-audit'];
  const id = 'hardware:design-audit';
  const bound = setPreference(base, id, 'on');
  const muted = setPreference(bound, id, 'off');
  assert.deepEqual(muted, [...base, '!' + id]);
  assert.deepEqual(setPreference(muted, id, 'auto'), base);
});

test('editing uses the approved copy while preserving the original task and unlinked specs', () => {
  const spec = linkDesign(form, checks);
  const extension_state = { path: 'copy/Board.kicad_pro', revision: 'new' };
  const draft = currentDesign({ spec, extension_state });
  assert.equal(draft.extension.path, extension_state.path);
  assert.equal(draft.extension.revision, 'new');
  assert.equal(spec.extension.path, '');
  assert.equal(currentDesign({ spec: form }), form);
});
