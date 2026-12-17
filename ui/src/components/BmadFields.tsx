import { configureTeam, isExtra, specialists, initialSpec, stages, taskStages } from '../bmadAssignment';
import type { Agent, BmadFlow, BmadSpec, ExtraStage } from '../types';

export const field = 'block w-full mt-1.5 rounded-lg border border-slate-700 bg-slate-950 p-2.5 text-sm text-slate-100 focus:outline-none focus:border-sky-500';
export const button = 'rounded-lg px-3 py-2 cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed font-medium';

export function bmadLabels(lang: string) {
  const tr = (zh: string, en: string) => lang.startsWith('zh') ? zh : en;
  const flows = { feature: tr('功能开发', 'Feature'), fix: tr('快速修复', 'Quick fix'), review: tr('代码审查', 'Review') };
  const labels = {
    business: tr('业务分析', 'Business analysis'), product: tr('产品规划', 'Product plan'),
    ui_design: tr('界面设计', 'UI design'), breakdown: tr('任务拆分', 'Breakdown'),
    analyze: tr('需求分析', 'Analyze'), design: tr('方案设计', 'Design'), build: tr('开发实现', 'Build'), test: tr('测试验收', 'Test & verify'), review: tr('代码审查', 'Review') };
  return { tr, flows, labels };
}

interface Props {
  lang: string;
  members: Agent[];
  agents: Agent[];
  serialProviders: string[];
  form: BmadSpec;
  setEditing: (form: BmadSpec) => void;
}

export function BmadFields({ serialProviders, lang, members, agents, form, setEditing }: Props) {
  const { tr, flows, labels } = bmadLabels(lang);
  const list = taskStages(form);
  const tester = list.indexOf('test');
  const developer = form.members[list.indexOf('build')];
  const outside = agents.filter(a => !members.some(m => m.id === a.id));
  const extras = form.extras ?? [];
  const source = members.find(a => a.id === form.members[list.indexOf('design')]);
  const testerAgent = members.find(a => a.id === form.members[tester]);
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
      : form.flow === 'fix' ? tr('开发后由另一位成员测试验收，再进行代码审查。', 'Build, test independently, then review.')
      : tr('仅审查当前工作区，交付审查报告。', 'Review the current workspace and deliver findings.')}</p>
    <label className="block">{tr('任务目标与约束', 'Goal and constraints')}
      <textarea className={field} rows={4} maxLength={12000} placeholder={tr('例如，设备重新插入后恢复通信，主动关闭时不重连。', 'Describe the desired change and constraints.')}
        value={form.goal} onChange={e => setEditing({ ...form, goal: e.target.value })} />
    </label>
    <label className="block">{tr('验收标准 · 每行一条', 'Acceptance criteria · one per line')}
      <textarea className={field} rows={3} placeholder={tr('设备重插后可收发数据\n主动关闭后不重连', 'One verifiable outcome per line')}
        value={form.criteria.join('\n')} onChange={e => setEditing({ ...form, criteria: e.target.value.split('\n') })} />
    </label>
    {form.flow === 'feature' && <div className="space-y-2">
      <h4 className="font-medium">{tr('添加专业人员（可选）', 'Optional specialists')}</h4>
      <div className="grid grid-cols-2 gap-2">
        {(Object.keys(specialists) as ExtraStage[]).map(s => <label key={s} className="flex gap-2 items-center">
          <input type="checkbox" checked={extras.includes(s)} onChange={e => setEditing(configureTeam(form,
            e.target.checked ? [...extras, s] : extras.filter(x => x !== s), members, agents))} />
          {labels[s]} · {specialists[s].name}
        </label>)}
      </div>
      {extras.includes('ui_design') && <p className="text-sky-300">{tr('界面预览需你确认后才能开发。', 'Implementation waits for your approval of the preview.')}</p>}
      {form.members.some(id => id.startsWith('new:')) && <p className="text-amber-300 break-words">{tr(
        '保存时按模板新增所选员工并加入本群，沿用方案负责人的模型', 'Saving creates the selected employees in this group using the architect’s model')} · {source?.provider_id} / {source?.model}</p>}
      {form.members.some(id => id.startsWith('invite:')) && <p className="text-amber-300">{tr('保存时将所选群外员工加入本群。', 'Saving adds selected workspace members to this group.')}</p>}
    </div>}
    <div className="space-y-2">
      {list.map((s, i) => <label key={s} className="grid grid-cols-[100px_1fr] items-center gap-2">
        <span>{i + 1}　{labels[s]}</span>
        <select className={field + ' min-w-0 !mt-0 !py-2'} value={form.members[i]} onChange={e => setEditing({
          ...form, test_serial: s === 'test' ? false : form.test_serial, members: form.members.map((id, j) => j === i ? e.target.value : id),
        })}>
          {!members.some(a => a.id === form.members[i]) && !form.members[i]?.startsWith('new:') && !form.members[i]?.startsWith('invite:') && <option value="">{tr('选择成员', 'Select member')}</option>}
          {isExtra(s) && <>
            {!agents.some(a => a.name === specialists[s].name) && <option value={'new:' + specialists[s].template}>{tr('新增', 'Create')} · {specialists[s].name}</option>}
            {outside.map(a => <option key={a.id} value={'invite:' + a.id}>{tr('加入本群', 'Invite')} · {a.name} · {a.provider_id}</option>)}
          </>}
          {members.map(a => <option key={a.id} value={a.id}>{a.name} · {a.provider_id}</option>)}
        </select>
      </label>)}
    </div>
    {testerAgent?.can_use_serial && serialProviders.includes(testerAgent.provider_id) && <label className="flex gap-2 items-center">
      <input type="checkbox" checked={!!form.test_serial} onChange={e => setEditing({ ...form, test_serial: e.target.checked })} />
      {tr('仅测试验收阶段允许使用串口工具，写入需审批', 'Allow serial tools only during testing, with write approval')}
    </label>}
    {tester >= 0 && developer && developer === form.members[tester] && <p role="alert" className="text-amber-300">
      {tr('请选择另一位成员负责测试验收。', 'Select a different member for independent testing.')}
    </p>}
    {form.flow !== 'review' && <div className="space-y-2">
      <label className="grid grid-cols-[100px_1fr] items-center gap-2">
        <span>{tr('测试或审查退回', 'If changes are requested')}</span>
        <select className={field + ' min-w-0 !mt-0 !py-2'} value={form.auto_fix_limit}
          onChange={e => setEditing({ ...form, auto_fix_limit: Number(e.target.value) })}>
          <option value={0}>{tr('等待我处理', 'Wait for me')}</option>
          {[1, 2, 3].map(n => <option key={n} value={n}>
            {tr(`自动返工，最多 ${n} 次`, `Auto-rework up to ${n} ${n === 1 ? 'time' : 'times'}`)}
          </option>)}
        </select>
      </label>
      {form.auto_fix_limit > 0 && <p className="text-slate-400 leading-5">
        {tr('每次返工后重新测试和审查。次数用完仍需修改时，等待你处理。', 'Each rework includes retesting and review. Further changes require your input once the limit is reached.')}
      </p>}
    </div>}
  </>;
}
