import { useCallback, useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { Check, ChevronRight, Circle, ClipboardList, LoaderCircle, Pause, X } from 'lucide-react';
import { assignment, BmadFields, bmadLabels, button, field, initialSpec, stages } from './BmadFields';
import { api } from '../api';
import { parseTaskBrief } from '../taskBrief';
import type { Agent, BmadAction, BmadSpec, BmadTask, Room } from '../types';

export function formatBmadReport(content: string, lang: string) {
  const zh = lang.startsWith('zh');
  return content.replace(/\n\s*\[BMAD_(OK|FIX|BLOCKED)\]\s*$/, (_, result) => {
    const label = result === 'FIX' ? (zh ? '需返工' : 'Changes requested')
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
  update?: number;
  draft: string;
  toolbar: HTMLDivElement | null;
  seed: { text?: string } | null;
  clearSeed: () => void;
  waiting: boolean;
}

export function BmadPanel({ lang, workspaceId, room, members, update, draft, toolbar, seed, clearSeed, waiting }: Props) {
  const { tr, flows, labels } = bmadLabels(lang);
  const statuses = {
    ready: tr('待开始', 'Ready'), running: tr('执行中', 'Running'), confirm: tr('待确认方案', 'Confirm plan'),
    paused: tr('已暂停', 'Paused'), blocked: tr('已阻塞', 'Blocked'), changes: tr('需返工', 'Changes needed'),
    acceptance: tr('待人工验收', 'Awaiting acceptance'), done: tr('已验收', 'Accepted'), dropped: tr('已终止', 'Stopped'),
  };
  const [tasks, setTasks] = useState<BmadTask[]>([]);
  const [open, setOpen] = useState(false);
  const [historyId, setHistoryId] = useState('');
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
  const task = tasks.find(t => t.id === historyId) ?? active ?? (group ? undefined : tasks[0]);
  const running = task?.status === 'running';
  const list = task ? stages[task.spec.flow] : [];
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
    if (!running) return;
    const timer = window.setInterval(load, 5000);
    return () => window.clearInterval(timer);
  }, [running, load]);
  useEffect(() => {
    setRecords(null);
    setReasonDraft(null);
    setDropping(false);
  }, [task?.id, task?.version]);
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
    setEditing(current?.spec ?? (brief
      ? { ...initialSpec(members, brief.spec.flow, brief.spec.goal), criteria: brief.spec.criteria }
      : initialSpec(members, 'feature', brief === null ? '' : text)));
    setError(brief === null
      ? tr('任务卡格式或长度不符合要求，请手动填写或让架构师重新生成。', 'Invalid or oversized task card. Fill in the form manually or request a new card.')
      : '');
    setDropping(false);
  }
  useEffect(() => {
    if (!seed || !group) return;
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
  const { demo, mixed, criteria, sameReviewer, valid, tooLong } = assignment(selected, members);
  const done = task?.status === 'done';
  const pending = task?.status === 'acceptance';
  const canRework = task && task.spec.flow !== 'review' && (stage === 'review' || stage === 'build')
    && ['acceptance', 'changes', 'blocked'].includes(task.status);
  const reason = reasonDraft ?? (task?.status === 'changes'
    ? tr('按照审查意见全部修复', 'Address all review comments')
    : '');
  const isDemo = form || task?.status === 'ready' ? demo : task?.demo;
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
      className="flex w-full min-w-0 items-center gap-2 text-xs cursor-pointer text-slate-400 hover:text-sky-200 mb-1.5 py-1">
      <span className="inline-flex gap-1.5 items-center font-semibold text-sky-300">
        <ClipboardList size={15} /> BMAD
      </span>
        <span className="truncate">{active.spec.goal}</span>
        <span className="ml-auto max-w-[55%] truncate shrink-0 text-amber-200">{active.status === 'running'
          ? labels[stages[active.spec.flow][active.step]] + ' · ' + name(active.spec.members[active.step])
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
            {!editing && tasks.some(closed) && <select className={field} value={historyId || (!group && !active ? task?.id : '')} onChange={e => { setHistoryId(e.target.value); setError(''); }}>
              {(group || active) && <option value="">{active ? tr('当前任务', 'Active task') : newTask}</option>}
              {tasks.filter(closed).map(t => <option key={t.id} value={t.id}>{t.demo && t.status === 'done' ? tr('演示已完成', 'Demo complete') : statuses[t.status]} · {t.spec.goal.slice(0, 44)}</option>)}
            </select>}
            {waiting && running && <button className={secondary + ' w-full text-amber-200'} onClick={() => setOpen(false)}>
              {tr('等待操作审批，返回聊天处理', 'Return to chat for approval')} →
            </button>}
            {form ? <>
              <BmadFields lang={lang} members={members} form={form} setEditing={setEditing} />
              {base && <p className="text-amber-300">{tr('保存后从第一阶段重新开始，返工次数归零，验收记录清空，旧报告保留。', 'Saving restarts the workflow and resets the rework count and evidence. Previous reports remain available.')}</p>}
            </> : task && <>
              <div className="flex items-center gap-2 text-sky-300">
                <span>{flows[task.spec.flow]} · V{task.revision}</span>
                <span className="ml-auto rounded-full bg-sky-400/10 px-3 py-1">{task.demo && done ? tr('演示已完成', 'Demo complete') : statuses[task.status]}</span>
              </div>
              <h3 className="text-sm whitespace-pre-wrap leading-6 text-white">{task.spec.goal}</h3>
              <ol className="bg-slate-950/60 rounded-xl p-3 space-y-3">
                {list.map((s, i) => <li key={s} className="flex items-center gap-2">
                  {i < task.step || done || pending ? <Check size={15} className="text-emerald-400" />
                    : i === task.step && running ? <LoaderCircle size={15} className="animate-spin text-sky-300" />
                    : <Circle size={14} className="text-slate-500" />}
                  <span>{labels[s]}</span><span className="ml-auto text-slate-400">{name(task.spec.members[i])}</span>
                </li>)}
              </ol>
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
                  <details key={task.reports.length - i} open={i === 0 && !running} className="border border-slate-700 rounded-lg p-3">
                    <summary className="cursor-pointer text-sky-200">V{r.revision} · {labels[r.stage]} · {r.author}</summary>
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
            {sameReviewer && <p className="leading-5 text-slate-400">{tr('开发和审查由同一成员执行。需要独立审查时，请在群聊中选择另一位成员。', 'The developer also reviews this task. Select another group member for independent review.')}</p>}
            {mixed ? <p className="text-amber-300">{tr('演示与真实模型不能混用，请调整分工。', 'Choose either all real models or all mock models.')}</p>
              : isDemo ? <p className="text-amber-300">{tr('Mock 演示仅模拟交接，不会修改文件或执行测试。要实际执行，请为参与成员配置真实模型。', 'Mock demo only. No files, tests or real verification.')}</p>
              : <p className="text-slate-400 leading-5">{tr('沿用成员权限与 CLI 配置。CLI 可能直接执行命令，请核对权限。任务使用目标与交接记录，发送聊天消息会中断任务。', 'Uses existing member and CLI permissions. Only task data and handoffs are passed. Chat interrupts the run.')}</p>}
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
                <button className={primary} disabled={!valid}
                  onClick={() => act({ action: base ? 'edit' : 'create', spec: { ...form, criteria } })}>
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
                {pending ? <button className={primary} disabled={!!records || !task.evidence.every(e => e.trim())} onClick={() => act({ action: 'accept' })}>
                  {task.demo ? tr('完成演示', 'Finish demo') : tr('确认验收', 'Accept')}
                </button> : task.status !== 'changes' && <button className={primary} disabled={room.is_paused || mixed}
                  onClick={() => act({ action: task.status === 'confirm' ? 'confirm' : 'start' })}>
                  {task.status === 'confirm' ? tr('确认方案并开发', 'Approve & build')
                    : task.status === 'ready' ? tr('开始执行', 'Start') : tr('重试当前阶段', 'Retry stage')}
                </button>}
              </>)}
            </fieldset>
          </footer>
        </section>
      </div>, document.body)}
  </>;
}
