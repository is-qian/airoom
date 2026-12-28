import { useContributions } from '../extensions';
import { setPreference } from '../bmadExtensions';

export function ExtensionSkills({ lang, ids, query, boundOnly, onChange }: {
  lang: string; ids: string[]; query: string; boundOnly: boolean; onChange: (ids: string[]) => void;
}) {
  const tr = (zh: string, en: string) => lang.startsWith('zh') ? zh : en;
  return <>{useContributions().map(plugin => {
    const skills = plugin.bmad!.skills.map(skill => {
      const mode = ids.includes('!' + skill.id) ? 'off' : ids.includes(skill.id) ? 'on' : 'auto';
      const auto = [skill.id.split(':')[1], ...skill.bind].some(key => ids.includes(key));
      return { skill, mode, auto };
    }).filter(({ skill, mode, auto }) => (!boundOnly || mode === 'on' || (auto && mode === 'auto'))
      && (skill.id + ' ' + skill.description).toLowerCase().includes(query));
    return skills.length > 0 && <details key={plugin.id} className="rounded-lg border border-teal-900 p-2 text-xs">
      <summary className="text-teal-200 cursor-pointer">{tr('插件技能', 'Extension skills')} · {plugin.id} {plugin.version}</summary>
      <p className="my-2 text-slate-400">{tr('按基础技能和阶段匹配。绑定不会授予工具权限。', 'Matches base skills and stages. Preferences never grant tool access.')}</p>
      <div className="max-h-64 overflow-auto divide-y divide-slate-800">
        {skills.map(({ skill, mode, auto }) => <label className="flex items-center gap-2 py-2" key={skill.id}>
          <span className="flex-1 min-w-0 break-words">
            <code className={auto ? 'text-teal-300' : 'text-slate-300'}>{skill.id}</code>
            <span className="block text-slate-400">{skill.description}</span>
            <span className="block text-slate-400">{[...(skill.chat ? [tr('对话', 'Chat')] : []), ...skill.stages, ...(skill.checks ?? []), skill.tool].filter(Boolean).join(' · ')}</span>
          </span>
          <select aria-label={skill.id} className="bg-slate-900 p-1.5 rounded" value={mode}
            onChange={e => onChange(setPreference(ids, skill.id, e.target.value))}>
            <option value="auto">{auto ? tr('自动 · 推荐', 'Auto · matched') : tr('自动', 'Auto')}</option>
            <option value="on">{tr('手动绑定', 'Include')}</option>
            <option value="off">{tr('禁用', 'Exclude')}</option>
          </select>
        </label>)}
      </div>
    </details>;
  })}</>;
}
