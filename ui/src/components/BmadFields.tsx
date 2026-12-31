import { useTeamDrag } from './useTeamDrag';
import { GripVertical, Plus, Trash2 } from 'lucide-react';
import { useStageCatalog } from '../extensions';
import { isPluginStage, maxPluginStages } from '../taskBrief';
import { assignment, rankedCandidates, realFirst, availableStages, changeRole, maxSpecialists, moveAssignment, restorePreview, serialAccess, serialOptOuts, serialStages, type SerialStage, isExtra, specialists, initialSpec, stages, taskStages } from '../bmadAssignment';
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
  const mixedWarning = tr('真实员工按权限执行，Mock 仅模拟所负责的阶段。模拟报告不能作为验收证据。',
    'Real agents run with their assigned permissions. Mock agents simulate only their own steps. Simulated reports are not acceptance evidence.');
  return { tr, flows, labels, mixedWarning };
}

export function candidateLabel(agent: Agent) {
  return agent.provider_id === 'mock' ? agent.name + ' (Mock)' : agent.name;
}

interface Props {
  children?: React.ReactNode;
  waitingForGroup?: boolean;
  lang: string;
  members: Agent[];
  agents: Agent[];
  serialProviders: string[];
  form: BmadSpec;
  setEditing: (form: BmadSpec) => void;
}

export function BmadFields({ children, waitingForGroup, serialProviders, lang, members, agents, form, setEditing }: Props) {
  const { tr, flows, labels } = bmadLabels(lang);
  const catalog = useStageCatalog();
  const plugins = availableStages(form, catalog);
  const list = taskStages(form);
  const tester = list.indexOf('test');
  const developer = form.members[list.indexOf('build')];
  const inside = realFirst(members);
  const outside = realFirst(agents.filter(a => !members.some(m => m.id === a.id)));
  const byId = new Map(agents.map(a => [a.id, a]));
  const extras = form.extras ?? [];
  const source = members.find(a => a.id === form.members[list.indexOf('design')]);

  const builtins = form.flow === 'feature' ? Object.keys(specialists) as ExtraStage[] : [];
  const projectRoles = agents.map(a => a.role.trim())
    .filter(role => role && Array.from(role).length <= 80 && !/\p{Cc}/u.test(role));
  const plannedRoles = list.flatMap((stage, i) =>
    typeof stage === 'object' && 'specialist' in stage && form.duties?.[i] ? [form.duties[i].role] : []);
  const roleNames = [...new Set([...projectRoles, ...plannedRoles])];
  const select = field + ' min-w-0 !mt-0 !py-2';
  const { duplicate, latePreview } = assignment(form, members, agents);
  const full = (form.specialist_roles?.length ?? 0) >= maxSpecialists;
  const { team, handle, rowStyle } = useTeamDrag(list.length, (from, to) => {
    setEditing(moveAssignment(form, from, to));
    showRow(to, true);
  });

  function showRow(index: number, moved = false) {
    requestAnimationFrame(() => {
      const row = team.current?.querySelector<HTMLElement>(`[data-row="${index}"]`);
      row?.scrollIntoView({ block: 'nearest' });
      row?.querySelector<HTMLElement>(moved ? '[data-grip]' : 'select')?.focus({ preventScroll: true });
    });
  }

  return <>
    <div className="grid grid-cols-3 gap-1 bg-slate-950 p-1 rounded-xl">
      {(Object.keys(stages) as BmadFlow[]).map(flow => <button key={flow} type="button"
        disabled={!!form.preview_before_build && flow !== 'feature'}
        title={form.preview_before_build && flow !== 'feature' ? tr('此任务卡需要界面预览确认', 'This brief requires UI preview approval') : undefined}
        className={button + (flow === form.flow ? ' bg-slate-700 text-white' : ' text-slate-400')}
        onClick={() => {
          if (form.flow === flow) return;
          setEditing({
            ...initialSpec(members, flow, form.goal), criteria: form.criteria,
            ...serialOptOuts(form),
            ...(form.extension && { extension: {
              ...form.extension, propose: flow !== 'review' && form.extension.propose, planning_access: false,
            } }),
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
    {children}
    <section ref={team} className="space-y-2">
      <div className="flex items-center justify-between gap-2">
        <h4 className="font-medium">{tr('人员配置', 'Team assignments')}</h4>
        <button type="button" className={button + ' inline-flex items-center gap-1 bg-sky-500/10 text-sky-200 hover:bg-sky-500/20'}
          disabled={full} onClick={() => {
            setEditing(changeRole(form, members, agents, undefined, { role: '' }));
            showRow(list.length);
          }}>
          <Plus size={14} />{tr('添加人员', 'Add member')}
        </button>
      </div>
      {list.map((s, i) => {
        const optional = typeof s === 'object' || isExtra(s);
        const plugin = typeof s === 'object' && 'plugin' in s ? form.plugin_stages![s.plugin].id : undefined;
        const definition = plugins.find(([id]) => plugin === id)?.[1];
        const role = typeof s === 'object' && 'specialist' in s ? form.specialist_roles![s.specialist] : '';
        const preset = roleNames.includes(role);
        const id = form.members[i];
        const duty = form.duties?.[i];
        const candidates = duty?.candidates && rankedCandidates(duty.candidates, byId);
        const name = typeof s === 'string' ? labels[s] : plugin
          ? definition ? tr(definition.titleZh, definition.title) : plugin : role || tr('专业人员', 'Specialist');
        const create = isExtra(s) && !agents.some(a => a.name === specialists[s].name);
        const available = members.some(a => a.id === id) || (optional && outside.some(a => 'invite:' + a.id === id))
          || (create && isExtra(s) && id === 'new:' + specialists[s].template);
        return <div key={typeof s === 'string' ? s : 'plugin' in s ? plugin : 'custom-' + s.specialist} data-row={i}
          className={'grid grid-cols-[2.5rem_minmax(0,2fr)_minmax(0,3fr)_28px] items-center gap-1.5' + rowStyle(i)}>
          <div className="flex items-center justify-end text-slate-400 tabular-nums">
            {optional && <button type="button" data-grip {...handle(i)}
              aria-label={tr('拖动排序', 'Reorder') + ' · ' + name + ' · ' + (i + 1)}
              title={tr('拖动排序，或用上下方向键移动', 'Drag or use the up and down arrow keys')}
              className="flex h-9 w-6 shrink-0 touch-none select-none items-center justify-center rounded cursor-grab active:cursor-grabbing text-sky-300 hover:bg-sky-500/15">
              <GripVertical size={17} />
            </button>}
            <span className="w-4 text-right">{i + 1}</span>
          </div>
          {optional ? <select className={select} aria-label={tr('选择角色', 'Select role')}
            value={typeof s === 'string' ? s : plugin ?? (preset ? 'role/' + role : 'custom')}
            onChange={e => {
              const value = e.target.value;
              setEditing(changeRole(form, members, agents, s,
                isPluginStage(value) ? { plugin: value, skills: catalog[value].skills } :
                value === 'custom' ? { role: '' } : value.startsWith('role/') ? { role: value.slice(5) } : value as ExtraStage));
            }}>
            <option value="custom" disabled={full && (typeof s === 'string' || !!plugin)}>{tr('自定义角色', 'Custom role')}</option>
            {plugin && !definition && <option value={plugin} disabled>{plugin}</option>}
            {(!!builtins.length || !!plugins.length) && <optgroup label={tr('标准分工', 'Workflow roles')}>
              {builtins.map(stage => <option key={stage} value={stage} disabled={stage !== s && extras.includes(stage)}>{labels[stage]}</option>)}
              {plugins.map(([id, def]) => <option key={id} value={id} title={def.description}
                disabled={plugin !== id && ((form.plugin_stages?.length ?? 0) >= maxPluginStages ||
                  form.plugin_stages?.some(step => step.id === id))}>{tr(def.titleZh, def.title)}</option>)}
            </optgroup>}
            {!!roleNames.length && <optgroup label={tr('项目与任务角色', 'Project and task roles')} disabled={full && (typeof s === 'string' || !!plugin)}>
              {roleNames.map(r => <option key={r} value={'role/' + r}>{r}</option>)}
            </optgroup>}
          </select> : <span>{labels[s]}</span>}
          <select className={select + (optional ? '' : ' col-span-2')} aria-label={name + ' · ' + tr('选择员工', 'Select member')}
            value={available ? id : ''} onChange={e => setEditing({
              ...form, ...(s === 'build' || s === 'test' ? { [`${s}_serial`]: false } : {}),
              members: form.members.map((member, j) => j === i ? e.target.value : member),
            })}>
            {!available && <option value="">{tr('选择员工', 'Select member')}</option>}
            {create && isExtra(s) && <option value={'new:' + specialists[s].template}>{tr('新增', 'Create')} · {specialists[s].name}</option>}
            {inside.map(a => <option key={a.id} value={a.id}>{a.name} · {a.provider_id}</option>)}
            {optional && outside.map(a => <option key={a.id} value={'invite:' + a.id}>{tr('加入本群', 'Invite')} · {a.name} · {a.provider_id}</option>)}
          </select>
          {optional && <button type="button" aria-label={tr('移除分工', 'Remove assignment') + ' · ' + name}
            title={tr('仅移除此项分工', 'Remove from this task only')}
            className="cursor-pointer rounded-md p-1.5 text-slate-400 hover:bg-rose-500/10 hover:text-rose-300"
            onClick={() => setEditing(changeRole(form, members, agents, s))}><Trash2 size={15} /></button>}
          {plugin && <div className="col-start-2 col-span-3 text-xs leading-5 text-slate-400 [overflow-wrap:anywhere]">
            {definition ? <p>{definition.description}</p> :
              <p role="alert" className="text-amber-300">{tr('阶段不可用，请启用对应插件、检查关联工程或移除此项。', 'Stage unavailable. Enable the plugin, check the linked project or remove this step.')}</p>}
            {!available && !duty && <p role="alert" className="text-amber-300">{tr('请为此阶段添加或选择员工。', 'Add or select a member for this step.')}</p>}
          </div>}
          {typeof s === 'object' && 'specialist' in s && !preset && <input className={select + ' col-start-2 col-span-3'} maxLength={80}
            aria-label={tr('自定义角色名称', 'Custom role name')} placeholder={tr('填写角色名称', 'Type a role name')}
            value={role} onChange={e => setEditing({ ...form,
              duties: form.duties?.map((d, j) => j === i ? null : d),
              specialist_roles: form.specialist_roles!.map((r, j) => j === s.specialist ? e.target.value : r) })} />}
          {duty && <div className="col-start-2 col-span-3 text-xs leading-5 text-slate-400 [overflow-wrap:anywhere]">
            <p>{duty.role} · {duty.task}</p>
            {!!candidates?.length && <p>{tr('候选', 'Candidates')} · {candidates.map(candidateLabel).join(' → ')}</p>}
            {!available && <p role="alert" className="text-amber-300">{!candidates?.length
              ? tr('暂无候选。请在项目中添加相应员工并加入群聊，或手动选择员工。', 'No candidates. Add a project member to the group or select a member manually.')
              : waitingForGroup ? tr('选择群聊后按顺序匹配。', 'Select a group to match candidates.')
              : tr('本群缺少可用候选。请将候选人加入本群，或手动选择其他员工。', 'No eligible candidate in this group. Add a candidate or select another member.')}</p>}
          </div>}
        </div>;
      })}
      {(extras.length > 0 || !!form.plugin_stages?.length || !!form.specialist_roles?.length) && <p className="text-slate-400 leading-5">{tr(
        '按列表顺序执行。拖动新增人员左侧的手柄调整顺序，也可选中手柄用上下键移动。默认岗位顺序固定。',
        'Steps run in list order. Drag a handle or focus it and use the arrow keys. Default roles stay in order.')}</p>}
      {full && <p className="text-amber-300">{tr('专业人员已达上限。', 'Specialist limit reached.')}</p>}
      {duplicate && <p role="alert" className="text-amber-300">{tr(
        '同一员工不能重复担任同一专业角色。', 'This member already has that specialist role.')}</p>}
      {latePreview && !extras.includes('ui_design') ? <div role="alert" className="text-amber-300">
        {tr('任务卡要求先确认预览。请在开发前添加界面设计。', 'Add UI design before Build for preview approval.')}
        <button type="button" className={button + ' bg-slate-700 ml-1'} onClick={() => setEditing(restorePreview(form))}>
          {tr('由开发成员先做预览', 'Assign preview to developer')}
        </button>
      </div> : latePreview ? <p role="alert" className="text-amber-300">{tr(
        '任务卡要求先确认预览。请将界面设计拖到开发实现之前再保存。',
        'The task requires preview approval first. Move UI design before Build to save.')}</p>
        : extras.includes('ui_design') && <p className="text-sky-300">{list.indexOf('ui_design') < list.indexOf('build')
        ? tr('界面预览需你确认后才能开发。', 'Implementation waits for your approval of the preview.')
        : tr('界面设计排在开发之后。如需先确认预览，请将界面设计拖到开发实现之前。', 'UI design follows development. Drag it before Build to approve the preview first.')}</p>}
      {form.members.some(id => id.startsWith('new:')) && <p className="text-amber-300 break-words">{tr(
        '保存时按模板新增所选员工并加入本群，沿用方案负责人的模型', 'Saving creates the selected employees in this group using the architect’s model')} · {source?.provider_id} / {source?.model}</p>}
      {form.members.some(id => id.startsWith('invite:')) && <p className="text-amber-300">{tr('保存时将所选群外员工加入本群。', 'Saving adds selected workspace members to this group.')}</p>}
    </section>
    <SerialFields lang={lang} spec={form} members={members} serialProviders={serialProviders}
      onChange={(stage, enabled) => setEditing({ ...form, [`${stage}_serial`]: enabled })} />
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

export function SerialFields({ lang, spec, members, serialProviders, onChange, saved = false, busy }: {
  lang: string;
  spec: BmadSpec;
  members: Agent[];
  serialProviders: string[];
  onChange: (stage: SerialStage, enabled: boolean) => void;
  saved?: boolean;
  busy?: boolean;
}) {
  const { tr } = bmadLabels(lang);
  const fields = serialStages.map(stage => {
    const { agent, available, enabled } = serialAccess(spec, members, serialProviders, stage);
    if (!agent || agent.provider_id === 'mock') return null;
    const checked = saved ? !!spec[`${stage}_serial`] : enabled;
    return <div key={stage}>
      <label className="flex items-center gap-2">
        <input type="checkbox" checked={checked} disabled={busy || (!available && !checked)}
          onChange={e => onChange(stage, e.target.checked)} />
        {stage === 'build' ? tr('允许开发阶段使用串口', 'Allow serial access during development')
          : tr('允许测试阶段使用串口', 'Allow serial access during testing')} · {agent.name}
      </label>
      {!available && <p className="text-amber-300">{!agent.can_use_serial
        ? tr('请先在该成员设置中开启串口权限。', 'Enable serial access in this member’s settings first.')
        : tr('串口调试和测试支持 Codex CLI 和支持工具的 API 模型。', 'Serial access requires Codex CLI or an API model with tools.')}</p>}
    </div>;
  });
  if (!fields.some(Boolean)) return null;
  return <div className="rounded-lg bg-slate-950/60 p-3 space-y-1 leading-5">
    {fields}
    <p className="text-slate-400">{tr('可列出端口、读取日志。打开端口、发送数据和切换控制线需逐次审批。', 'Port listing and log reads are allowed. Opening, sending and control line changes each require approval.')}</p>
    {saved && <p className="text-sky-300">{tr('更改立即保存，保留当前进度。继续执行时生效。', 'Saved immediately without restarting. Applies when you resume.')}</p>}
  </div>;
}
