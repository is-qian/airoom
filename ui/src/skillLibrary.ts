import type { RoleChange, RoleSkills, SkillBinding, SkillDefinition, SkillLibrary } from './types';

type PluginSkill = { id: string; description: string; bind: string[] };
export type LibraryItem = (SkillDefinition | (PluginSkill & { source: 'plugin'; error: null })) & {
  members: string[];
};

export function skillBindings(library: SkillLibrary, id: string): SkillBinding[] {
  return Object.prototype.hasOwnProperty.call(library.bindings, id) ? library.bindings[id] : [];
}

export function libraryItems(library: SkillLibrary, plugins: PluginSkill[]): LibraryItem[] {
  const members = (id: string) => skillBindings(library, id).map(m => `${m.workspace_name} · ${m.agent_name}`);
  const base = library.skills.map(skill => ({ ...skill, members: members(skill.id) }));
  const extension = plugins.map(skill => ({
    ...skill, source: 'plugin' as const, error: null, members: members(skill.id),
  }));
  return [...base.filter(s => s.source !== 'built_in'), ...base.filter(s => s.source === 'built_in'), ...extension];
}

export function newDocument(name: string, description: string, body: string) {
  return ['---', 'name: ' + JSON.stringify(name.trim()), 'description: ' + JSON.stringify(description.trim()),
    '---', '', body.trim(), ''].join('\n');
}

export function sameSkills(a: string[], b: string[]) {
  return a.length === b.length && a.every(id => b.includes(id));
}

export function roleChanges(roles: RoleSkills[], drafts: Record<string, string[]>): RoleChange[] {
  return roles.flatMap(({ id, skill_ids: previous, default_skill_ids }) => {
    const draft = drafts[id];
    if (!draft || sameSkills(previous, draft)) return [];
    const skill_ids = sameSkills(default_skill_ids, draft) ? default_skill_ids : draft;
    return [{ id, previous, skill_ids }];
  });
}
