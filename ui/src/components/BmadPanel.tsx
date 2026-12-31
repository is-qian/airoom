import { useCallback, useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { Check, ChevronRight, Circle, ClipboardList, LoaderCircle, Pause, X } from 'lucide-react';
import { unavailableStages, assignment, editableTeam, confirmedSpec, fromBrief, initialSpec, serialSettings, stepName, taskStages, testFollowUp } from '../bmadAssignment';
import { BmadFields, SerialFields, bmadLabels, button, field } from './BmadFields';
import { BmadDesign, DesignHistory } from './BmadDesign';
import { useContributions, useStageCatalog } from '../extensions';
import { currentDesign, eligibleMember, validLink, type ProviderKinds } from '../bmadExtensions';
import { api } from '../api';
import { bmadStatuses, needsBmadAction } from '../bmadNotifications';
import { parseTaskBrief } from '../taskBrief';
import type { Agent, BmadAction, BmadHistory, BmadSpec, BmadTask, Room } from '../types';

export function formatBmadReport(content: string, lang: string) {
  const zh = lang.startsWith('zh');
  return content.replace(/\n\s*\[BMAD_(OK|FIX|BLOCKED|CONFIRM)\]\s*$/, (_, result) => {
    const label = result === 'FIX' ? (zh ? '需返工' : 'Changes requested')
      : result === 'CONFIRM' ? (zh ? '等待用户确认' : 'Awaiting your input')
      : result === 'BLOCKED' ? (zh ? '已阻塞' : 'Blocked')
      : (zh ? '已提交阶段报告' : 'Stage report submitted');
    return '\n\nBMAD · ' + label;
  });
}

const primary = button + ' bg-blue-600 hover:bg-blue-500 text-white';
const secondary = button + ' bg-slate-800 hover:bg-slate-700 text-slate-200';
const closed = (task: BmadTask) => task.status === 'done' || task.status === 'dropped';

interface Props {
  lang: string;
  workspaceId: string;
  room: Room;
  members: Agent[];
  agents: Agent[];
  serialProviders: string[];
  providerKinds: ProviderKinds;
  update?: string;
  draft: string;
  toolbar: HTMLDivElement | null;
  seed: { text?: string } | null;
  clearSeed: () => void;
  waiting: boolean;
}

export function BmadPanel({ providerKinds, serialProviders, lang, workspaceId, room, members, agents, update, draft, toolbar, seed, clearSeed, waiting }: Props) {
  const { tr, flows, labels, mixedWarning } = bmadLabels(lang);
  const statuses = bmadStatuses(lang);
  const [tasks, setTasks] = useState<BmadTask[]>([]);
  const [open, setOpen] = useState(false);
  const [historyId, setHistoryId] = useState('');
  const [older, setOlder] = useState<BmadHistory>({ entries: [], more: true });
  const [archived, setArchived] = useState<BmadTask>();
  const [loadingHistory, setLoadingHistory] = useState(false);
  const historyRequest = useRef(0);
  const [editing, setEditing] = useState<BmadSpec | null>(null);
  const [base, setBase] = useState<BmadTask | undefined>();
  const [reasonDraft, setReasonDraft] = useState<string | null>(null);
  const [records, setRecords] = useState<string[] | null>(null);
  const [dropping, setDropping] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const request = useRef(0);
  const active = tasks.find(t => !closed(t));
  const group = room.kind === 'group';
  const task = tasks.find(t => t.id === historyId) ?? (archived?.id === historyId ? archived : undefined)
    ?? active ?? (group ? undefined : tasks[0]);
  const recent = tasks.filter(closed);
  const earlier = older.entries.filter(e => !recent.some(t => t.id === e.id));
  const running = task?.status === 'running';
  const list = task ? taskStages(task.spec) : [];
  const legacy = !!task && task.spec.flow !== 'review' && !list.includes('test');
  const awaiting = task?.status === 'awaiting_user';
  const question = awaiting ? task.reports[task.reports.length - 1]?.content
    .replace(/\n\s*\[BMAD_(OK|FIX|CONFIRM|BLOCKED)\]\s*$/, '') ?? '' : '';
  const heading = question.search(/^#{1,6} .*待用户确认\s*$/m);
  const [developer, tester, reviewer] = legacy ? initialSpec(members, 'fix', '').members : [];
  const split = group && legacy && !running && task && !closed(task) && list[task.step] === 'build'
    && developer && tester && reviewer && new Set([developer, tester, reviewer]).size === 3;
  const evidence = records ?? task?.evidence ?? [];
  const name = (id: string) => members.find(a => a.id === id)?.name || tr('成员已移除', 'Unavailable');
  const load = useCallback(async () => {
    const id = ++request.current;
    try {
      const result = await api.bmadTasks(workspaceId, room.id);
      if (id === request.current) setTasks(result);
      return result;
    } catch (e) {
      if (id === request.current) setError(String(e));
    }
  }, [workspaceId, room.id]);

  useEffect(() => { void load(); }, [load, update, open]);
  useEffect(() => {
    if (open) return;
    historyRequest.current++;
    setLoadingHistory(false);
    setOlder({ entries: [], more: true });
    setArchived(undefined);
    setHistoryId('');
  }, [open]);

  async function browseHistory(id?: string) {
    const requestId = ++historyRequest.current;
    setError('');
    setLoadingHistory(true);
    try {
      if (id === undefined) {
        const before = earlier[earlier.length - 1]?.id ?? recent[recent.length - 1]?.id;
        if (!before) return;
        const page = await api.bmadHistory(workspaceId, room.id, before);
        if (requestId !== historyRequest.current) return;
        if (!Array.isArray(page.entries)) throw new Error(tr('请更新服务端以读取历史任务。', 'Update the server to browse history.'));
        setOlder(prev => ({ entries: [...prev.entries, ...page.entries], more: page.more }));
        return;
      }
      if (id && !recent.some(t => t.id === id)) {
        const selected = await api.bmadArchivedTask(workspaceId, room.id, id);
        if (requestId !== historyRequest.current) return;
        if (selected.id !== id || !closed(selected)) throw new Error(tr('历史任务不可用', 'Archived task unavailable'));
        setArchived(selected);
      }
      setHistoryId(id);
    } catch (e) {
      if (requestId === historyRequest.current) setError(String(e));
    } finally {
      if (requestId === historyRequest.current) setLoadingHistory(false);
    }
  }
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(load, 5000);
    return () => window.clearInterval(timer);
  }, [running, load]);
  useEffect(() => {
    setRecords(null);
    setDropping(false);
  }, [task?.id, task?.version]);
  useEffect(() => { setReasonDraft(null); }, [task?.id, task?.revision, task?.status, task?.reports.length]);
  useEffect(() => {
    if (!open) return;
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') setOpen(false); };
    window.addEventListener('keydown', key);
    return () => window.removeEventListener('keydown', key);
  }, [open]);

  function edit(current?: BmadTask, text = draft) {
    setHistoryId('');
    setBase(current);
    const brief = current ? undefined : parseTaskBrief(text);
    const currentSpec = current && editableTeam({
      ...currentDesign(current),
      members: group && legacy ? initialSpec(members, current.spec.flow, '').members : current.spec.members,
      build_serial: !!current.spec.build_serial,
      test_serial: !!current.spec.test_serial,
    });
    setEditing(currentSpec ?? (brief
      ? fromBrief(brief.spec, members, agents)
      : initialSpec(members, 'feature', brief === null ? '' : text)));
    setError(brief === null
      ? tr('任务卡格式或长度不符合要求，请手动填写或让架构师重新生成。', 'Invalid or oversized task card. Fill in the form manually or request a new card.')
      : '');
    setDropping(false);
  }
  useEffect(() => {
    if (!seed || (!group && seed.text !== undefined)) return;
    setOpen(true);
    setHistoryId('');
    if (seed.text === undefined) setEditing(null);
    else if (active) setError(tr('本会话已有任务，请先完成或终止。', 'Finish or stop the active task first.'));
    else edit(undefined, seed.text);
    clearSeed();
  }, [seed]);

  async function act(action: BmadAction) {
    if (busy) return;
    setBusy(true);
    setError('');
    try {
      if (['start', 'confirm', 'respond'].includes(action.action)) api.requestNotificationPermission();
      const target = action.action === 'edit' ? base : task;
      await api.bmadCommand(workspaceId, room.id, { ...action, id: target?.id, version: target?.version });
      setEditing(null);
      setBase(undefined);
      setDropping(false);
      await load();
      if (action.action === 'accept' || action.action === 'drop') setHistoryId(target?.id ?? '');
      if (action.action === 'create') setHistoryId('');
    } catch (e) {
      setError(String(e));
      await load();
    } finally {
      setBusy(false);
    }
  }
  const stage = task && list[task.step];
  const form = editing ?? (group && !task && open ? initialSpec(members, 'feature', draft) : null);
  const selected = form ?? task?.spec;
  const profile = useContributions().find(p => p.id === selected?.extension?.plugin)?.bmad;
  const catalog = useStageCatalog();
  const missingStages = unavailableStages(selected, catalog);
  const linked = !selected?.extension || !!profile;
  const { assigned, demo, mixed, criteria, sameReviewer, valid, tooLong } = assignment(selected, members, agents);
  const incompatible = form?.extension ? taskStages(form).flatMap((step, i) => {
    const agent = assigned[i];
    return agent && !eligibleMember(agent, step, providerKinds, form.extension!, profile)
      ? [stepName(form, step, labels, lang, catalog) + ' · ' + agent.name] : [];
  }) : [];
  const done = task?.status === 'done';
  const pending = task?.status === 'acceptance';
  const canRework = task && task.spec.flow !== 'review' && list.slice(0, task.step + 1).includes('build')
    && ['acceptance', 'changes', 'blocked'].includes(task.status);
  const reason = reasonDraft ?? (task?.status === 'changes'
    ? stage === 'test' ? tr('按照测试报告修复全部问题', 'Address all test failures')
      : tr('按照审查意见全部修复', 'Address all review comments')
    : '');
  const followUp = testFollowUp(task, reason);
  const waitHint = followUp && {
    serial_access: tr('请开启测试串口权限，或补充人工验证结果。', 'Enable test serial access or provide manual verification results.'),
    serial_not_opened: tr('本轮未申请打开串口。请填写目标端口和波特率，或在串口面板连接后补充结果。', 'No open request was made. Enter the target port and baud rate, or connect in the serial panel and report the result.'),
    serial_error: tr('串口操作失败。请核对工具错误并补充处理结果。', 'Serial operation failed. Check the tool error and describe what changed.'),
    device_evidence: tr('请补充已部署的固件版本、设备日志或现场观察结果。', 'Provide the deployed firmware version, device logs or observations.'),
    repeated: tr('验收问题已答复过。请补充变化的条件或新证据，避免重复测试。', 'This check already received a reply. Describe changed conditions or new evidence to avoid repeating it.'),
  }[followUp.wait];
  const draftTeam = form || task?.status === 'ready';
  const isDemo = draftTeam ? demo : task?.demo;
  const isMixed = draftTeam ? mixed : !!task?.demo_steps?.length;
  const simulated = (i: number) => draftTeam ? assigned[i]?.provider_id === 'mock'
    : isDemo && (!task?.demo_steps?.length || task.demo_steps.includes(i));
  const showPanel = () => { setHistoryId(''); setOpen(true); };
  const newTask = tr('新建任务', 'New task');
  return <>
    {!active && toolbar && (group || task) && createPortal(
      <button type="button" onClick={showPanel}
        title={group ? 'BMAD · ' + newTask : tr('BMAD 历史任务', 'BMAD history')}
        className="inline-flex items-center gap-1 rounded-lg border border-sky-500/30 bg-sky-500/10 px-2 py-1 text-xs text-sky-300 hover:bg-sky-500/20 cursor-pointer">
        <ClipboardList size={14} /> BMAD
        <span className="@max-2xl:sr-only">{group ? newTask : tr('历史任务', 'History')}</span>
      </button>, toolbar)}
    {active && <button type="button" onClick={showPanel}
      className={'flex w-full min-w-0 items-center gap-2 text-xs cursor-pointer text-slate-400 hover:text-sky-200 mb-1.5 py-1 ' +
        (needsBmadAction(active.status) ? 'rounded-lg px-2 bg-amber-400/10 ring-1 ring-amber-400/40' : '')}>
      {needsBmadAction(active.status) && <span className="rounded-full bg-rose-500 text-white text-[10px] font-bold w-4 h-4 shrink-0">1</span>}
      <span className="inline-flex gap-1.5 items-center font-semibold text-sky-300">
        <ClipboardList size={15} /> BMAD
      </span>
        <span className="truncate">{active.spec.goal}</span>
        <span className="ml-auto max-w-[55%] truncate shrink-0 text-amber-200">{active.status === 'running'
          ? stepName(active.spec, taskStages(active.spec)[active.step], labels, lang, catalog) + ' · ' + name(active.spec.members[active.step])
          : statuses[active.status]}</span>
      <ChevronRight size={14} className="shrink-0" />
    </button>}
    {open && createPortal(
      <div className="fixed inset-0 z-[80] flex justify-end bg-black/35" onMouseDown={e => { if (e.target === e.currentTarget) setOpen(false); }}>
        <section role="dialog" aria-label="BMAD" className="flex flex-col w-full max-w-[470px] bg-slate-900 border-l border-slate-700 shadow-2xl text-slate-200 text-xs">
          <header className="flex items-center gap-3 p-4 border-b border-slate-800">
            <ClipboardList size={20} className="text-sky-300" />
            <h2 className="text-base font-semibold">BMAD</h2>
            <span className="truncate text-slate-400">{room.name}</span>
            <button className="ml-auto cursor-pointer p-1 hover:text-white" aria-label={tr('收起', 'Close')} onClick={() => setOpen(false)}><X size={19} /></button>
          </header>
          <div key={form ? 'edit' : task?.id} className="flex-1 overflow-y-auto p-5 space-y-4 [overflow-wrap:anywhere]">
            {!editing && recent.length > 0 && <select className={field} disabled={loadingHistory || busy}
              aria-label={tr('BMAD 历史任务', 'BMAD history')} value={historyId || (!group && !active ? task?.id : '')}
              onChange={e => void browseHistory(e.target.value)}>
              {(group || active) && <option value="">{active ? tr('当前任务', 'Active task') : newTask}</option>}
              {[...recent.map(t => ({ id: t.id, status: t.status, demo: t.demo, goal: t.spec.goal })), ...earlier].map(t =>
                <option key={t.id} value={t.id}>{t.demo && t.status === 'done' ? tr('已完成（含演示）', 'Done (includes simulation)') : statuses[t.status]} · {t.goal.slice(0, 44)} · {t.id.slice(0, 6)}</option>)}
            </select>}
            {!editing && tasks.length >= 11 && older.more &&
              <button className={secondary} disabled={loadingHistory || busy} onClick={() => void browseHistory()}>
                {loadingHistory ? tr('读取中…', 'Loading…') : tr('加载更早的任务', 'Load older tasks')}
              </button>}
            {waiting && running && <button className={secondary + ' w-full text-amber-200'} onClick={() => setOpen(false)}>
              {tr('等待操作审批，返回聊天处理', 'Return to chat for approval')} →
            </button>}
            {form ? <>
              <BmadFields serialProviders={serialProviders} agents={agents} lang={lang} members={members} form={form} setEditing={setEditing}>
                <BmadDesign lang={lang} workspaceId={workspaceId} roomId={room.id} members={members} form={form} setEditing={setEditing} providerKinds={providerKinds} />
                {!!incompatible.length && <p role="alert" className="text-amber-300">{incompatible.join(', ')} · {tr(
                  '请使用 API、Codex 或 Claude。开发、测试和审查需要文件权限，Claude 预演需插件支持受控 MCP。',
                  'Use API, Codex or Claude. Build, test and review need file access. Claude previews require scoped MCP.')}</p>}
              </BmadFields>
              {base && <p className="text-amber-300">{tr('保存后从第一阶段重新开始，返工次数归零，验收记录清空，旧报告保留。', 'Saving restarts the workflow and resets the rework count and evidence. Previous reports remain available.')}</p>}
            </> : task && <>
              <div className="flex items-center gap-2 text-sky-300">
                <span>{flows[task.spec.flow]} · V{task.revision}
                  {task.spec.build_serial && tr(' · 开发串口已授权', ' · Development serial enabled')}
                  {task.spec.test_serial && tr(' · 测试串口已授权', ' · Serial test enabled')}</span>
                <span className="ml-auto rounded-full bg-sky-400/10 px-3 py-1">{task.demo && done ? tr('已完成（含演示）', 'Done (includes simulation)') : statuses[task.status]}</span>
              </div>
              <h3 className="text-sm whitespace-pre-wrap leading-6 text-white">{task.spec.goal}</h3>
              {!!missingStages.length && !closed(task) && <p role="alert" className="text-amber-300">
                {tr('请启用对应插件或编辑不可用的阶段', 'Enable the plugin or edit unavailable stages')} · {missingStages.map(s => s.id).join(', ')}
              </p>}
              <DesignHistory lang={lang} workspaceId={workspaceId} roomId={room.id} task={task} reload={load} />
              <ol className="bg-slate-950/60 rounded-xl p-3 space-y-3">
                {list.map((s, i) => <li key={i} className="flex items-center gap-2">
                  {i < task.step || done || pending ? <Check size={15} className="text-emerald-400" />
                    : i === task.step && running ? <LoaderCircle size={15} className="animate-spin text-sky-300" />
                    : <Circle size={14} className="text-slate-500" />}
                  <span>{legacy && s === 'build' ? tr('开发与测试', 'Build & test') : stepName(task.spec, s, labels, lang, catalog)}
                    {task.spec.duties?.[i] && <small className="block text-slate-400">{task.spec.duties[i]?.role} · {task.spec.duties[i]?.task}</small>}
                  </span><span className="ml-auto text-slate-400">{name(task.spec.members[i])}{simulated(i) && <span className="text-amber-300"> · Mock</span>}</span>
                </li>)}
              </ol>
              {group && !running && !closed(task) && !pending && list.includes('test') &&
                <SerialFields lang={lang} spec={task.spec} members={members} serialProviders={serialProviders}
                  saved busy={busy} onChange={(stage, enabled) => act({ action: `set_${stage}_serial`, enabled })} />}
              {split && <div className="space-y-2 rounded-xl bg-sky-400/10 p-3 leading-5 text-sky-200">
                <p>{tr('可保留当前进度和报告，更新后续分工。', 'Keep progress and reports while splitting upcoming work.')}</p>
                <p>{labels.build} · {name(developer)} → {labels.test} · {name(tester)} → {labels.review} · {name(reviewer)}</p>
                <button className={secondary} disabled={busy} onClick={() => act({ action: 'split', developer, tester, reviewer })}>
                  {tr('保留进度并拆分开发与测试', 'Split build and test without restarting')}
                </button>
              </div>}
              {awaiting && <section className="rounded-xl border border-amber-400/30 bg-amber-400/5 p-3 space-y-3 leading-5">
                <h4 className="font-semibold text-amber-200">{statuses.awaiting_user} · {stage && stepName(task.spec, stage, labels, lang, catalog)}</h4>
                {waitHint && <p className="text-amber-200">{waitHint}</p>}
                {heading > 0 && <details>
                  <summary className="text-sky-200 cursor-pointer">{tr('查看前文与预览说明', 'Show preview details')}</summary>
                  <div className="whitespace-pre-wrap max-h-60 overflow-y-auto">{question.slice(0, heading)}</div>
                </details>}
                <div className="whitespace-pre-wrap max-h-72 overflow-y-auto">{heading >= 0 ? question.slice(heading).replace(/^.*\n/, '') : question}</div>
                <textarea className={field} rows={2} maxLength={4000} value={reason} onChange={e => setReasonDraft(e.target.value)}
                  placeholder={followUp ? tr('补充新信息、验证证据或具体修改意见', 'Add new information, evidence or specific changes') : tr('补充意见（选填），要求修改时请说明具体内容', 'Optional comment, required for changes')} />
                <p className="text-slate-400">{task.extension_state?.pending
                  ? tr('请在工程版本区预览并批准另存，或填写修改要求。', 'Review and approve the copy above, or request changes.')
                  : followUp
                  ? tr('继续验收不会代替操作审批或自动刷写固件。请勿重复提交上次答复。', 'Resuming does not grant tool approval or flash firmware. Provide a new reply.')
                  : tr('确认后由当前阶段负责人继续。要求修改会将意见发回本阶段，再次等待确认。', 'Continue the current stage or request changes for another confirmation.')}</p>
              </section>}
              {task.spec.flow !== 'review' && <div className="flex flex-wrap items-center justify-between gap-2 text-slate-400">
                <span>{tr('自动返工', 'Automatic rework')}</span>
                <span className={task.status === 'changes' ? 'text-amber-300' : ''}>
                  {task.spec.auto_fix_limit > 0
                    ? tr(`已用 ${task.retries} / ${task.spec.auto_fix_limit} 次`, `${task.retries} of ${task.spec.auto_fix_limit} used`)
                    : tr('关闭 · 等待我处理', 'Off · Wait for me')}
                  {task.status === 'changes' && task.spec.auto_fix_limit > 0 && tr(' · 已达上限，等待你处理', ' · Limit reached, awaiting your input')}
                </span>
              </div>}
              {task.error && <p className="text-amber-300 whitespace-pre-wrap">{task.error}</p>}
              {task.reports.length > 0 && <div className="space-y-2">
                <h4 className="font-semibold">{tr('阶段交接', 'Handoffs')}</h4>
                {[...task.reports].reverse().map((r, i) =>
                  <details key={task.reports.length - i} open={i === 0 && !running && !awaiting && task.status !== 'blocked'} className="border border-slate-700 rounded-lg p-3">
                    <summary className="cursor-pointer text-sky-200">V{r.revision} · {r.role ?? stepName(task.spec, r.stage, labels, lang, catalog)} · {r.author}</summary>
                    <div className="whitespace-pre-wrap mt-2 leading-5 max-h-60 overflow-auto">{formatBmadReport(r.content, lang)}</div>
                  </details>)}
              </div>}
              <div className="space-y-3">
                <h4 className="font-semibold">{tr('人工验收', 'Human acceptance')}</h4>
                {task.spec.criteria.map((c, i) => <label key={i} className="block leading-5">
                  <span className="text-slate-400 mr-2">{i + 1}.</span>{c}
                  {pending ? <textarea rows={2} className={field} maxLength={2000} value={evidence[i] ?? ''}
                    placeholder={tr('核实通过后，记录测试结果或证据', 'After verification, enter the result or evidence')}
                    onChange={e => setRecords(evidence.map((v, j) => i === j ? e.target.value : v))} />
                    : task.evidence[i] && <p className="whitespace-pre-wrap text-emerald-300">{task.evidence[i]}</p>}
                </label>)}
                {pending && <p className="text-slate-400">{tr('逐项填写并保存通过依据后，才能确认验收。', 'Save evidence for every criterion to enable acceptance.')}</p>}
                {pending && <button className={secondary} disabled={busy || !records} onClick={() => act({ action: 'save', evidence })}>{tr('保存验收记录', 'Save evidence')}</button>}
              </div>
              {canRework && <div>
                <textarea className={field} rows={2} maxLength={4000} value={reason} onChange={e => setReasonDraft(e.target.value)} placeholder={tr('未通过的原因或返工要求', 'Reason for requesting changes')} />
                <button className={secondary + ' mt-2'} disabled={busy || !reason.trim()} onClick={() => act({ action: 'rework', reason })}>{tr('退回开发', 'Return to build')}</button>
              </div>}
            </>}
            {sameReviewer && <p className="leading-5 text-slate-400">{selected?.extension
              ? tr('关联任务需要由开发以外的成员审查。', 'Linked tasks need a reviewer other than the developer.')
              : tr('开发和审查由同一成员执行。需要独立审查时，请在群聊中选择另一位成员。', 'The developer also reviews this task. Select another group member for independent review.')}</p>}
            {selected?.extension ? <p className={isDemo ? 'text-amber-300' : 'text-slate-400'}>{tr('关联任务支持 API、Codex 和 Claude。开发、测试和审查人员需要文件读取权限。', 'Linked tasks support API, Codex and Claude. Build, test and review require file access.')}</p>
              : isMixed ? <p className="text-amber-300">{mixedWarning}</p>
              : isDemo ? <p className="text-amber-300">{tr('Mock 演示仅模拟交接，不会修改文件或执行测试。要实际执行，请为参与成员配置真实模型。', 'Mock demo only. No files, tests or real verification.')}</p>
              : <p className="text-slate-400 leading-5">{tr('Codex 按阶段限制沙箱，其他 CLI 沿用自身配置。请核对命令权限。任务使用目标与交接记录，发送聊天消息会中断任务。', 'Codex uses stage-specific sandbox limits. Other CLIs use their own settings. Only task data and handoffs are passed. Chat interrupts the run.')}</p>}
            {!form && task && !closed(task) && !running && <button className="cursor-pointer text-rose-300" onClick={() => setDropping(true)}>{tr('终止任务', 'Stop task')}</button>}
          </div>
          <footer className="border-t border-slate-700 p-4 space-y-2">
            {form && tooLong && <p role="alert" className="text-amber-300">{tr(
              '请将任务目标缩短至 12000 字以内，验收标准最多 24 条，每条最多 500 字。',
              'Limit the goal to 12,000 characters and use up to 24 criteria of 500 characters each.')}</p>}
            {error && <p role="alert" className="text-rose-300 break-words">{error}</p>}
            {room.is_paused && <p className="text-amber-300">{tr('会话已暂停，请先恢复会话。', 'Resume the room first.')}</p>}
            <fieldset disabled={busy} className="flex flex-wrap gap-2 justify-end">
              {form ? <>
                {editing && <button className={secondary} onClick={() => { setEditing(null); setBase(undefined); setError(''); }}>{tr('取消', 'Cancel')}</button>}
                <button className={primary} disabled={!valid || !!missingStages.length || !validLink(form.extension, profile?.checks, profile) || (!!form.extension && (demo || sameReviewer || incompatible.length > 0))}
                  onClick={() => act({ action: base ? 'edit' : 'create', spec: { ...confirmedSpec(form), criteria, ...serialSettings(form, members, serialProviders) } })}>
                  {base ? tr('保存新版本', 'Save revision') : tr('创建任务', 'Create task')}
                </button>
              </> : task && (closed(task) ? (group || active) && <button className={primary} onClick={() => { setHistoryId(''); if (!active) edit(); }}>
                {active ? tr('当前任务', 'Active task') : tr('新建任务', 'New task')}
              </button> : dropping ? <>
                <button className={secondary} onClick={() => setDropping(false)}>{tr('取消', 'Cancel')}</button>
                <button className={button + ' bg-rose-700'} onClick={() => act({ action: 'drop' })}>{tr('确认终止，保留记录', 'Confirm stop and archive')}</button>
              </> : running ? <button className={secondary + ' flex items-center gap-2'} onClick={() => act({ action: 'pause' })}>
                <Pause size={14} />{tr('暂停任务', 'Pause')}
              </button> : <>
                <button className={secondary} onClick={() => edit(task)}>{tr('修改需求与分工', 'Edit task')}</button>
                {awaiting ? <>
                  <button className={secondary} disabled={room.is_paused || !reason.trim() || followUp?.valid === false}
                    onClick={() => act({ action: 'respond', approved: false, note: reason })}>{tr('要求修改', 'Request changes')}</button>
                  <button className={primary} disabled={!linked || !!missingStages.length || !!task.extension_state?.pending || room.is_paused || followUp?.valid === false}
                    onClick={() => act({ action: 'respond', approved: true, note: reason })}>{followUp ? tr('补充并继续验收', 'Submit and resume testing') : tr('确认并继续执行', 'Confirm and continue')}</button>
                </> : pending ? <button className={primary} disabled={!linked || !!records || !task.evidence.every(e => e.trim())} onClick={() => act({ action: 'accept' })}>
                  {isMixed ? tr('完成任务（含演示）', 'Finish with simulated steps') : task.demo ? tr('完成演示', 'Finish demo') : tr('确认验收', 'Accept')}
                </button> : task.status !== 'changes' && <button className={primary} disabled={!linked || !!missingStages.length || room.is_paused}
                  onClick={() => act({ action: task.status === 'confirm' ? 'confirm' : 'start' })}>
                  {task.status === 'confirm' ? tr('确认方案并继续', 'Approve & continue')
                    : task.status === 'ready' ? tr('开始执行', 'Start') : tr('重试当前阶段', 'Retry stage')}
                </button>}
              </>)}
            </fieldset>
          </footer>
        </section>
      </div>, document.body)}
  </>;
}
