import { ClipboardList } from 'lucide-react';
import { specialists } from '../bmadAssignment';
import { roleStages, type TaskBrief } from '../taskBrief';
import { bmadLabels, button } from './BmadFields';
import { highlightMatches } from './MarkdownText';

interface Props {
  lang: string;
  spec: TaskBrief;
  dm: boolean;
  highlight?: string;
  onOpen: () => void;
}

export function BmadTaskCard({ lang, spec, dm, highlight, onOpen }: Props) {
  const { tr, flows, labels } = bmadLabels(lang);
  return <section className="my-2 rounded-xl border border-sky-500/30 bg-slate-950/50 p-3 space-y-2 text-sm leading-6 [overflow-wrap:anywhere]">
    <h4 className="flex items-center gap-2 font-semibold text-sky-300">
      <ClipboardList size={16} />{tr('BMAD 任务草稿', 'BMAD task draft')} · {flows[spec.flow]}
    </h4>
    <p className="whitespace-pre-wrap">{highlightMatches(spec.goal, highlight)}</p>
    <h5 className="text-xs font-medium text-slate-400">{tr('验收标准', 'Acceptance criteria')}</h5>
    <ol className="list-decimal pl-5 marker:text-slate-400">
      {spec.criteria.map((item, i) => <li key={i}>{highlightMatches(item, highlight)}</li>)}
    </ol>
    {!!spec.recommendedRoles?.length && <div className="text-sky-200 text-xs leading-5">
      <h5>{tr('建议增配（创建时可调整）', 'Suggested specialists (editable)')}</h5>
      {spec.recommendedRoles.map(({role, reason}) => <p key={role}>
        {specialists[roleStages[role]].name} · {labels[roleStages[role]]} · {reason}
      </p>)}
      {spec.recommendedRoles.some(r => r.role === 'ui_designer') && tr('预览确认后再开发', 'Approve the preview before implementation')}
    </div>}
    <button type="button" className={button + ' bg-sky-500/15 text-sky-200 hover:bg-sky-500/25 text-xs'} onClick={onOpen}>
      {dm ? tr('转交群聊创建 BMAD 任务', 'Create BMAD task in group') : tr('新建 BMAD 任务', 'New BMAD task')}
    </button>
  </section>;
}
