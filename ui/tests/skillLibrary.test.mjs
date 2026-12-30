import assert from 'node:assert/strict';
import test from 'node:test';
import { libraryItems, newDocument, roleChanges, skillBindings } from '../src/skillLibrary.ts';

test('skill metadata is quoted without changing Markdown', () => {
  const description = 'Review: "draft" #1\n---';
  const raw = newDocument(' review ', description, '## Notes\n\n- Check');
  assert.equal(raw.split('\n')[1], 'name: "review"');
  assert.equal(JSON.parse(raw.split('\n')[2].slice(13)), description);
  assert.ok(raw.endsWith('---\n\n## Notes\n\n- Check\n'));
});

test('custom, external and extension skills show only their direct bindings', () => {
  const library = {
    skills: [{ id: 'base', source: 'built_in' }, { id: 'constructor', source: 'global' },
      { id: 'extra', source: 'external' }],
    bindings: {
      base: [{ workspace_name: 'A', agent_name: 'Member' }],
      'plugin:base': [{ workspace_name: 'B', agent_name: 'Member' }],
      '!plugin:base': [{ workspace_name: 'C', agent_name: 'Member' }],
    },
  };
  const items = libraryItems(library, [{ id: 'plugin:base', bind: ['base'] }]);
  assert.deepEqual(items.map(s => [s.source, s.members]), [
    ['global', []], ['external', []], ['built_in', ['A · Member']], ['plugin', ['B · Member']],
  ]);
});

test('confirmation retains distinct identities even when names match', () => {
  const first = { workspace_id: '1', agent_id: 'a', workspace_name: 'A', agent_name: 'Member' };
  const second = { ...first, workspace_id: '2' };
  const library = { bindings: { custom: [first, second] } };
  assert.deepEqual(skillBindings(library, 'custom'), [first, second]);
  assert.deepEqual(skillBindings(library, 'constructor'), []);
});

test('role drafts keep an empty selection and restore only the chosen role in default order', () => {
  const roles = [
    { id: 'a', skill_ids: ['one'], default_skill_ids: ['one'] },
    { id: 'b', skill_ids: ['two'], default_skill_ids: ['one', 'two'] },
    { id: 'c', skill_ids: ['three', 'four'], default_skill_ids: ['three', 'four'] },
  ];
  const drafts = { a: [], b: ['two', 'one'], c: ['four', 'three'] };
  assert.deepEqual(roleChanges(roles, drafts), [
    { id: 'a', previous: ['one'], skill_ids: [] },
    { id: 'b', previous: ['two'], skill_ids: ['one', 'two'] },
  ]);
  assert.deepEqual(roleChanges(roles, { a: ['one'] }), []);
  assert.deepEqual(roleChanges(roles, {}), []);
});
