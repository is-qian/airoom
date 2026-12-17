import { exceedsBmadLimits } from '../taskBrief';
import type { Agent, BmadFlow, BmadSpec, BmadStage } from '../types';

export const stages: Record<BmadFlow, BmadStage[]> = {
  feature: ['analyze', 'design', 'build', 'review'],
  fix: ['build', 'review'],
  review: ['review'],
};
const skills: Record<BmadStage, string> = {
  analyze: 'requirements-clarification', design: 'architecture-design',
  build: 'implementation-verification', review: 'code-review',
};
export const field = 'block w-full mt-1.5 rounded-lg border border-slate-700 bg-slate-950 p-2.5 text-sm text-slate-100 focus:outline-none focus:border-sky-500';
export const button = 'rounded-lg px-3 py-2 cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed font-medium';

export function bmadLabels(lang: string) {
  const tr = (zh: string, en: string) => lang.startsWith('zh') ? zh : en;
  const flows = { feature: tr('功能开发', 'Feature'), fix: tr('快速修复', 'Quick fix'), review: tr('代码审查', 'Review') };
  const labels = { analyze: tr('需求分析', 'Analyze'), design: tr('方案设计', 'Design'), build: tr('开发与测试', 'Build & test'), review: tr('代码审查', 'Review') };
  return { tr, flows, labels };
}

export function initialSpec(members: Agent[], flow: BmadFlow, text: string): BmadSpec {
  const people = members.some(a => a.provider_id !== 'mock') ? members.filter(a => a.provider_id !== 'mock') : members;
  const ids = stages[flow].map((stage, i) => (
    people.find(a => a.skill_ids.includes(skills[stage])) ?? people[i % people.length]
  )?.id ?? '');
  return { flow, goal: text, criteria: [''], members: ids, auto_fix_limit: 0 };
}

export function assignment(spec: BmadSpec | undefined, members: Agent[]) {
  const assigned = spec?.members.map(id => members.find(m => m.id === id)) ?? [];
  const mocks = assigned.filter(a => a?.provider_id === 'mock').length;
  const mixed = mocks > 0 && mocks !== assigned.length;
  const [developer, reviewer] = spec?.members.slice(-2) ?? [];
  const criteria = spec?.criteria.map(s => s.trim()).filter(Boolean) ?? [];
  const tooLong = !!spec && exceedsBmadLimits({ goal: spec.goal, criteria });
  return {
    demo: mocks > 0, mixed, criteria, tooLong, sameReviewer: !!developer && developer === reviewer,
    valid: !tooLong && !!spec?.goal.trim() && !!criteria.length && !mixed && assigned.every(Boolean),
  };
}

interface Props {
  lang: string;
  members: Agent[];
  form: BmadSpec;
  setEditing: (form: BmadSpec) => void;
}

export function BmadFields({ lang, members, form, setEditing }: Props) {
  const { tr, flows, labels } = bmadLabels(lang);
  return <>
    <div className="grid grid-cols-3 gap-1 bg-slate-950 p-1 rounded-xl">
      {(Object.keys(stages) as BmadFlow[]).map(flow => <button key={flow} type="button"
        className={button + (flow === form.flow ? ' bg-slate-700 text-white' : ' text-slate-400')}
        onClick={() => {
          if (form.flow === flow) return;
          setEditing({
            ...initialSpec(members, flow, form.goal), criteria: form.criteria,
            auto_fix_limit: flow === 'review' ? 0 : form.auto_fix_limit,
          });
        }}>{flows[flow]}</button>)}
    </div>
    <p className="text-slate-400 leading-5">{form.flow === 'feature'
      ? tr('分析和设计完成后，由你确认方案再开发。', 'Confirm the design before implementation.')
      : form.flow === 'fix' ? tr('启动后直接进入开发，随后自动审查。', 'Build immediately, then review automatically.')
      : tr('仅审查当前工作区，交付审查报告。', 'Review the current workspace and deliver findings.')}</p>
    <label className="block">{tr('任务目标与约束', 'Goal and constraints')}
      <textarea className={field} rows={4} maxLength={12000} placeholder={tr('例如，设备重新插入后恢复通信，主动关闭时不重连。', 'Describe the desired change and constraints.')}
        value={form.goal} onChange={e => setEditing({ ...form, goal: e.target.value })} />
    </label>
    <label className="block">{tr('验收标准 · 每行一条', 'Acceptance criteria · one per line')}
      <textarea className={field} rows={3} placeholder={tr('设备重插后可收发数据\n主动关闭后不重连', 'One verifiable outcome per line')}
        value={form.criteria.join('\n')} onChange={e => setEditing({ ...form, criteria: e.target.value.split('\n') })} />
    </label>
    <div className="space-y-2">
      {stages[form.flow].map((s, i) => <label key={s} className="grid grid-cols-[100px_1fr] items-center gap-2">
        <span>{i + 1}　{labels[s]}</span>
        <select className={field + ' min-w-0 !mt-0 !py-2'} value={form.members[i]} onChange={e => setEditing({
          ...form, members: form.members.map((id, j) => j === i ? e.target.value : id),
        })}>
          {!members.some(a => a.id === form.members[i]) && <option value="">{tr('选择成员', 'Select member')}</option>}
          {members.map(a => <option key={a.id} value={a.id}>{a.name} · {a.provider_id}</option>)}
        </select>
      </label>)}
    </div>
    {form.flow !== 'review' && <div className="space-y-2">
      <label className="grid grid-cols-[100px_1fr] items-center gap-2">
        <span>{tr('审查要求修改时', 'If changes are requested')}</span>
        <select className={field + ' min-w-0 !mt-0 !py-2'} value={form.auto_fix_limit}
          onChange={e => setEditing({ ...form, auto_fix_limit: Number(e.target.value) })}>
          <option value={0}>{tr('等待我处理', 'Wait for me')}</option>
          {[1, 2, 3].map(n => <option key={n} value={n}>
            {tr(`自动返工，最多 ${n} 次`, `Auto-rework up to ${n} ${n === 1 ? 'time' : 'times'}`)}
          </option>)}
        </select>
      </label>
      {form.auto_fix_limit > 0 && <p className="text-slate-400 leading-5">
        {tr('每次返工后自动复审。次数用完仍需修改时，等待你处理。', 'Each rework includes another review. Further changes require your input once the limit is reached.')}
      </p>}
    </div>}
  </>;
}
