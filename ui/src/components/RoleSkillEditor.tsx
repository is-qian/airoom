import { useState } from 'react';
import { RotateCcw, Search } from 'lucide-react';
import { hardwareRole } from '../engineeringRoles';
import { getT, type Lang } from '../i18n';
import { sameSkills, type LibraryItem } from '../skillLibrary';
import type { RoleChange, RoleSkills } from '../types';
import { ExtensionSkills } from './ExtensionSkills';

interface Props {
  lang: Lang;
  roles: RoleSkills[];
  items: LibraryItem[];
  drafts: Record<string, string[]>;
  changes: RoleChange[];
  busy: boolean;
  onChange: (id: string, ids: string[]) => void;
  onSave: () => void;
  onCancel: () => void;
}

const button = 'inline-flex items-center justify-center gap-1.5 rounded-lg px-3 py-2 bg-slate-800 hover:bg-slate-700 disabled:opacity-45 cursor-pointer';
const field = 'min-w-0 flex-1 rounded-lg bg-slate-950 border border-slate-700 px-3 py-2 focus:border-blue-400 outline-none';

export function RoleSkillEditor({ lang, roles, items, drafts, changes, busy, onChange, onSave, onCancel }: Props) {
  const t = getT(lang);
  const tr = (zh: string, en: string) => lang.startsWith('zh') ? zh : en;
  const [selected, setSelected] = useState(roles[0].id);
  const [search, setSearch] = useState('');
  const [boundOnly, setBoundOnly] = useState(false);
  const role = roles.find(r => r.id === selected) ?? roles[0];
  const ids = drafts[role.id] ?? role.skill_ids;
  const query = search.trim().toLowerCase();
  const update = (next: string[]) => onChange(role.id, next);
  const missing = ids.filter(id => !items.some(s => s.id === id.replace(/^!/, '')));
  const visible = items.filter(s => s.source !== 'plugin')
    .filter(s => (!boundOnly || ids.includes(s.id)) && (s.id + ' ' + s.description).toLowerCase().includes(query))
    .sort((a, b) => Number(role.skill_ids.includes(b.id)) - Number(role.skill_ids.includes(a.id)));
  const sources = { global: t.skillSourceGlobal, built_in: t.skillSourceBuiltIn, external: t.skillSourceExternal };
  const clearFilters = () => { setSearch(''); setBoundOnly(false); };
  const reset = tr('恢复默认', 'Restore defaults');

  return <>
    <div className="space-y-3 p-4 pb-3">
      <div className="flex items-center gap-2">
        <select className={field} aria-label={t.roleTemplateLabel} disabled={busy} value={role.id}
          onChange={e => { setSelected(e.target.value); clearFilters(); }}>
          {[false, true].map(hw => <optgroup key={String(hw)} label={hw ? t.hardwareRoles : t.generalTemplates}>
            {roles.filter(r => hardwareRole(r) === hw).map(r => <option key={r.id} value={r.id}>
              {r.avatar} {r.name} · {r.role}{changes.some(c => c.id === r.id) ? ' *' : ''}
            </option>)}
          </optgroup>)}
        </select>
        <button className={button} disabled={busy || sameSkills(ids, role.default_skill_ids)}
          onClick={() => { update(role.default_skill_ids); clearFilters(); }}>
          <RotateCcw size={14} />{reset}
        </button>
      </div>
      <p className="leading-relaxed text-slate-400">
        {tr('保存后用于新项目和按模板新增的员工，已有员工不变。恢复默认仅重置当前角色。',
          'Applies to new projects and members created from templates. Existing members stay unchanged. Restore resets only the selected role.')}
      </p>
      <div className="flex items-center gap-3">
        <div className="relative flex min-w-0 flex-1">
          <Search size={15} className="absolute left-3 top-2 text-slate-500" />
          <input className={field + ' pl-9!'} type="search" value={search} placeholder={t.findSkill}
            aria-label={t.findSkill} onChange={e => setSearch(e.target.value)} />
        </div>
        <label className="flex cursor-pointer items-center gap-1.5">
          <input type="checkbox" checked={boundOnly} onChange={e => setBoundOnly(e.target.checked)} />
          {t.boundSkills} · {ids.filter(id => !id.includes(':')).length}
        </label>
      </div>
    </div>
    <div key={role.id} inert={busy} className="min-h-0 flex-1 overflow-y-auto border-y border-slate-800 bg-slate-950 px-4 py-1">
      {missing.map(id => <label key={id} className="flex items-center gap-2 py-2 text-amber-300">
        <input type="checkbox" checked onChange={() => update(ids.filter(key => key !== id))} />
        {t.skillMissing} <code>{id}</code>
      </label>)}
      {visible.map(skill => {
        const checked = ids.includes(skill.id);
        return <label key={skill.id} className="flex cursor-pointer items-start gap-3 border-b border-slate-800 py-3 hover:bg-slate-900">
          <input type="checkbox" className="mt-0.5 accent-blue-500" checked={checked}
            disabled={!!skill.error && !checked} aria-label={skill.id}
            onChange={() => update(checked ? ids.filter(id => id !== skill.id) : [...ids, skill.id])} />
          <span className="min-w-0 flex-1">
            <span className="flex flex-wrap items-center gap-2">
              <code className={'break-all font-semibold ' + (checked ? 'text-blue-300' : 'text-slate-100')}>{skill.id}</code>
              {role.default_skill_ids.includes(skill.id) && <span className="text-teal-300">{tr('默认', 'Default')}</span>}
              <span className="ml-auto text-slate-400">{sources[skill.source]}</span>
            </span>
            <span className={'mt-1 block break-words ' + (skill.error ? 'text-rose-300' : 'text-slate-400')}>
              {skill.error || skill.description}
            </span>
          </span>
        </label>;
      })}
      {!visible.length && !missing.length && <p className="py-5 text-center text-slate-400">{t.noMatchingSkills}</p>}
      <ExtensionSkills lang={lang} ids={ids} query={query} boundOnly={boundOnly} onChange={update} />
    </div>
    <footer className="flex flex-wrap items-center justify-end gap-2 p-3">
      {!!changes.length && <span className="mr-auto text-amber-200">
        {tr(`已修改 ${changes.length} 个角色`, `${changes.length} ${changes.length === 1 ? 'role' : 'roles'} changed`)}
      </span>}
      <button className={button} disabled={busy} onClick={onCancel}>{t.cancel}</button>
      <button className={button + ' bg-blue-600! hover:bg-blue-500! text-white'} disabled={busy || !changes.length}
        onClick={onSave}>{busy ? t.saving : t.save}</button>
    </footer>
  </>;
}
