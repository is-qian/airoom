import assert from 'node:assert/strict';
import test from 'node:test';
import { allowedInputs, eligibleMember, removeInput, unusedInputs, currentDesign, firmwareSnapshot, linkDesign, recommendTeam, reviewRows, setPreference, validLink } from '../src/bmadExtensions.ts';
import { serialSettings, transferTeam } from '../src/bmadAssignment.ts';
import { parseTaskBrief } from '../src/taskBrief.ts';

const form = {
  flow: 'feature', goal: 'Design', criteria: ['ERC'], members: ['a','a','b','c','d'], auto_fix_limit: 0,
};
const checks = ['ERC','DRC','CubeMX','Batch','Assembly','Simulation'];
const workflow = { inputs: { power: 'Power', firmware: 'CubeMX', i2c: 'I2C', mosfet: 'MOSFET' } };
const team = {
  analyze: ['architecture-design'], design: ['hardware-architecture'], build: ['kicad-schematic'],
  test: ['independent-testing'], review: ['hardware-review'],
};
const agent = (id, ...skill_ids) => ({
  id, name: id, role: id, provider_id: 'local', can_use_fs: true, can_use_serial: true, skill_ids,
});

test('opt-in and matching never implicitly authorize a serial port or a proposal', () => {
  const members = [
    agent('a', 'architecture-design'), agent('b', 'kicad-schematic'),
    agent('c', 'independent-testing'), agent('d', 'hardware-review'), agent('e','hardware-architecture'),
  ];
  const next = recommendTeam(linkDesign(form, checks, 'hardware', ['ERC', 'DRC']), members, { local: 'open_ai_compatible' }, { workflow }, team);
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
  const empty = linkDesign(form, checks, 'hardware', ['ERC', 'DRC']).extension;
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
  assert.equal(validLink(link, checks), false);
  assert.equal(validLink(link, checks, { workflow }), true);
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
  const spec = linkDesign(form, checks, 'hardware', ['ERC', 'DRC']);
  const extension_state = { path: 'copy/Board.kicad_pro', revision: 'new' };
  const draft = currentDesign({ spec, extension_state });
  assert.equal(draft.extension.path, extension_state.path);
  assert.equal(draft.extension.revision, 'new');
  assert.equal(spec.extension.path, '');
  assert.equal(currentDesign({ spec: form }), form);
});

test('linked tasks match compatible providers, file access and scoped previews', () => {
  const spec = linkDesign(form, checks, 'hardware', ['ERC', 'DRC']);
  spec.extension.propose = true;
  const kinds = { local: 'codex_cli', agy: 'agy_cli', other: 'claude_cli' };
  const incompatible = { ...agent('x', 'kicad-schematic'), provider_id: 'agy' };
  const claude = { ...agent('y', 'kicad-schematic'), provider_id: 'other' };
  const planner = { ...agent('p', 'architecture-design'), can_use_fs: false };
  const people = [incompatible, claude, planner, agent('b'), agent('c','independent-testing'), agent('d','hardware-review')];
  assert.equal(recommendTeam(spec, people, kinds, {}, team).members[2], 'b');
  assert.equal(recommendTeam(spec, people, kinds, { scopedMcp: true }, team).members[2], 'y');
  assert.equal(recommendTeam(spec, [incompatible], kinds).members[2], '');
  assert.equal(eligibleMember(planner, 'design', kinds, spec.extension), true);
  assert.equal(eligibleMember(planner, 'review', kinds, spec.extension), false);
  assert.equal(eligibleMember(claude, 'build', kinds, { ...spec.extension, propose: false }), true);
  assert.equal(eligibleMember(claude, 'build', {}, spec.extension), false);
  assert.equal(recommendTeam(form, people, kinds), form);
});

test('shared supply data is scoped to declared checks and can outlive CubeMX removal', () => {
  const profile = { workflow, sharedInputs: { power: ['I2C', 'MOSFET'] } };
  const rail = '{"power":{"VDD33":{"volts":3.3}}}';
  for (const name of ['I2C', 'MOSFET']) {
    const link = { path: 'test.kicad_pro', revision: 'rev', checks: [name], inputs: rail };
    assert.equal(validLink(link, [name]), false);
    assert.equal(validLink(link, [name], profile), true);
    assert.deepEqual(allowedInputs(link, profile), ['power', name.toLowerCase()]);
    const inputs = firmwareSnapshot('PA1.Signal=GPIO_Input', rail);
    assert.deepEqual(unusedInputs({ ...link, inputs }, profile), ['firmware']);
    assert.deepEqual(JSON.parse(removeInput(inputs, 'firmware')), JSON.parse(rail));
    assert.equal(validLink({ ...link, checks: ['ERC'] }, checks, profile), false);
  }
  assert.equal(removeInput('{"firmware":{"ref":"U1"}}', 'firmware'), '');
  assert.deepEqual(unusedInputs({ inputs: '{' }, profile), []);
});

test('only compatible plugins can regenerate placement, and Batch is still incompatible', () => {
  const link = { path: 'test.kicad_pro', revision: 'rev', checks: ['Placement'], inputs: '' };
  const available = ['Placement', 'Batch'];
  assert.equal(validLink(link, available), true);
  link.propose = true;
  assert.equal(validLink(link, available), false);
  assert.equal(validLink(link, available, { regeneratePlacement: true }), true);
  link.checks.push('Batch');
  assert.equal(validLink(link, available, { regeneratePlacement: true }), false);
});

test('a workflow selects only its declared defaults and input keys', () => {
  const spec = linkDesign(form, ['A', 'B'], 'sample', ['B', 'missing']);
  assert.equal(spec.extension.plugin, 'sample');
  assert.deepEqual(spec.extension.checks, ['B']);
  assert.deepEqual(allowedInputs(spec.extension, { workflow: { inputs: { sample: 'B', other: 'A' } } }), ['sample']);
});

test('a project review provider only exposes its own checks and cannot publish a design', () => {
  const link = { plugin: 'sample', path: 'model.txt', revision: 'rev', checks: ['Simulation'], inputs: '' };
  assert.equal(validLink(link, ['Simulation']), true);
  assert.equal(validLink({ ...link, propose: true }, ['Simulation']), false);
});
