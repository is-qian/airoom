import React, { useState } from 'react';
import { Plus, Trash2, X } from 'lucide-react';
import type {
  Agent,
  CreateRoomInput,
  GlobalConfig,
  ProviderConfig,
  Room,
  RoutingMode,
  UpsertAgentInput,
} from '../types';

const AVATAR_PRESETS: { emoji: string; defaultColor: string }[] = [
  { emoji: '🤖', defaultColor: '#3b82f6' },
  { emoji: '🧠', defaultColor: '#8b5cf6' },
  { emoji: '🔌', defaultColor: '#10b981' },
  { emoji: '📋', defaultColor: '#f59e0b' },
  { emoji: '⚡', defaultColor: '#eab308' },
  { emoji: '🛸', defaultColor: '#6366f1' },
  { emoji: '🛠️', defaultColor: '#f97316' },
  { emoji: '🦊', defaultColor: '#ef4444' },
  { emoji: '🐙', defaultColor: '#ec4899' },
  { emoji: '🦉', defaultColor: '#06b6d4' },
  { emoji: '🦁', defaultColor: '#f59e0b' },
  { emoji: '🐼', defaultColor: '#14b8a6' },
  { emoji: '🐸', defaultColor: '#84cc16' },
  { emoji: '🦋', defaultColor: '#38bdf8' },
  { emoji: '🐝', defaultColor: '#eab308' },
  { emoji: '🚀', defaultColor: '#3b82f6' },
  { emoji: '🎯', defaultColor: '#f43f5e' },
  { emoji: '🔬', defaultColor: '#06b6d4' },
  { emoji: '🛡️', defaultColor: '#10b981' },
  { emoji: '💎', defaultColor: '#a855f7' },
  { emoji: '🔥', defaultColor: '#f97316' },
  { emoji: '🌿', defaultColor: '#22c55e' },
  { emoji: '🎨', defaultColor: '#ec4899' },
  { emoji: '🧩', defaultColor: '#6366f1' },
];

const COLOR_PRESETS = [
  '#3b82f6',
  '#06b6d4',
  '#10b981',
  '#22c55e',
  '#84cc16',
  '#eab308',
  '#f59e0b',
  '#f97316',
  '#ef4444',
  '#ec4899',
  '#8b5cf6',
  '#6366f1',
];

export const AgentModal: React.FC<{
  initialAgent: Agent | null;
  providers: ProviderConfig[];
  onClose: () => void;
  onSave: (input: UpsertAgentInput) => Promise<void>;
  onDelete?: (agentId: string) => Promise<void>;
}> = ({ initialAgent, providers, onClose, onSave, onDelete }) => {
  const defaultProvider = providers[0]?.id ?? 'mock';
  const [name, setName] = useState(initialAgent?.name ?? '');
  const [role, setRole] = useState(initialAgent?.role ?? '研发助手');
  const [avatar, setAvatar] = useState(initialAgent?.avatar ?? '🤖');
  const [color, setColor] = useState(initialAgent?.color ?? '#3b82f6');
  const [providerId, setProviderId] = useState(initialAgent?.provider_id ?? defaultProvider);
  const [model, setModel] = useState(
    initialAgent?.model ??
      providers.find((p) => p.id === (initialAgent?.provider_id ?? defaultProvider))?.default_model ??
      'mock-collab-v1',
  );
  const [extraCliArgs, setExtraCliArgs] = useState(
    initialAgent?.extra_cli_args ??
      providers.find((p) => p.id === (initialAgent?.provider_id ?? defaultProvider))?.cli_args ??
      '',
  );
  const [systemPrompt, setSystemPrompt] = useState(
    initialAgent?.system_prompt ?? '你是一名专业工程师，负责协同解决项目问题。无需发言时请只回复 [PASS]。',
  );
  const [canFs, setCanFs] = useState(initialAgent?.can_use_fs ?? true);
  const [canShell, setCanShell] = useState(initialAgent?.can_use_shell ?? false);
  const [canSerial, setCanSerial] = useState(initialAgent?.can_use_serial ?? false);
  const [requireApproval, setRequireApproval] = useState(
    initialAgent?.require_approval_for_write ?? true,
  );
  const [saving, setSaving] = useState(false);

  const selectedProvider = providers.find((p) => p.id === providerId);
  const isLocalCli =
    selectedProvider?.kind === 'codex_cli' ||
    selectedProvider?.kind === 'claude_cli' ||
    selectedProvider?.kind === 'agy_cli';
  const isClaudeCli = selectedProvider?.kind === 'claude_cli';
  const isAgyCli = selectedProvider?.kind === 'agy_cli';
  const cliName = isClaudeCli ? 'Claude' : isAgyCli ? 'Agy' : 'Codex';

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim()) return;
    setSaving(true);
    try {
      await onSave({
        id: initialAgent?.id ?? null,
        name: name.trim(),
        role: role.trim(),
        avatar: avatar.trim() || '🤖',
        color,
        system_prompt: systemPrompt,
        provider_id: providerId,
        model: model.trim(),
        extra_cli_args: extraCliArgs.trim(),
        can_use_fs: canFs,
        can_use_shell: canShell,
        can_use_serial: canSerial,
        require_approval_for_write: requireApproval,
      });
      onClose();
    } finally {
      setSaving(false);
    }
  };

  return (
    <ModalShell
      title={initialAgent ? `编辑 AI 员工：${initialAgent.name}` : '添加新的 AI 员工'}
      onClose={onClose}
    >
      <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3 text-xs">
        <div className="grid grid-cols-4 gap-2 items-end">
          <div className="col-span-2">
            <label className="block text-slate-300 mb-1">名字（用于 @ 呼叫）</label>
            <input
              required
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="例如: FirmwareBot"
              className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
            />
          </div>
          <div>
            <label className="block text-slate-300 mb-1">自定义头像</label>
            <div className="flex items-center gap-1.5">
              <span
                className="w-8 h-8 rounded-lg flex items-center justify-center text-base shrink-0"
                style={{ backgroundColor: `${color}28`, border: `1.5px solid ${color}` }}
              >
                {avatar || '🤖'}
              </span>
              <input
                value={avatar}
                onChange={(e) => setAvatar(e.target.value)}
                className="w-full min-w-0 bg-slate-950 border border-slate-700 rounded-lg px-1.5 py-1.5 text-slate-100 outline-none text-center"
              />
            </div>
          </div>
          <div>
            <label className="block text-slate-300 mb-1">自定义颜色</label>
            <input
              type="color"
              value={color}
              onChange={(e) => setColor(e.target.value)}
              className="w-full h-8 bg-slate-950 border border-slate-700 rounded-lg p-0.5 cursor-pointer"
            />
          </div>
        </div>

        {/* Preset Avatar Emoji Grid (24 options) + Multi-color Palette (12 colors) */}
        <div className="p-2.5 rounded-xl bg-slate-950/80 border border-slate-800 space-y-2">
          <div className="flex items-center justify-between">
            <span className="text-[11px] text-slate-300 font-medium">选择头像 Emoji（24 款）</span>
            <span className="text-[10px] text-slate-400">点击即选中</span>
          </div>
          <div className="grid grid-cols-12 gap-1">
            {AVATAR_PRESETS.map((item) => {
              const selected = avatar === item.emoji;
              return (
                <button
                  key={item.emoji}
                  type="button"
                  onClick={() => {
                    setAvatar(item.emoji);
                    if (!initialAgent) {
                      setColor(item.defaultColor);
                    }
                  }}
                  style={
                    selected
                      ? {
                          backgroundColor: `${color}33`,
                          borderColor: color,
                        }
                      : undefined
                  }
                  className={`h-7 rounded-lg text-sm flex items-center justify-center border transition-all cursor-pointer ${
                    selected
                      ? 'scale-110 shadow'
                      : 'border-slate-800 bg-slate-900/80 hover:bg-slate-800 hover:border-slate-600'
                  }`}
                >
                  {item.emoji}
                </button>
              );
            })}
          </div>

          <div className="flex items-center justify-between pt-1">
            <span className="text-[11px] text-slate-300 font-medium">标识色板</span>
            <div className="flex items-center gap-1.5 flex-wrap">
              {COLOR_PRESETS.map((c) => {
                const selected = color.toLowerCase() === c.toLowerCase();
                return (
                  <button
                    key={c}
                    type="button"
                    onClick={() => setColor(c)}
                    title={c}
                    style={{ backgroundColor: c }}
                    className={`w-4 h-4 rounded-full transition-transform cursor-pointer ${
                      selected
                        ? 'ring-2 ring-white ring-offset-2 ring-offset-slate-950 scale-115'
                        : 'opacity-80 hover:opacity-100 hover:scale-110'
                    }`}
                  />
                );
              })}
            </div>
          </div>
        </div>

        <div>
          <label className="block text-slate-300 mb-1">岗位角色</label>
          <input
            value={role}
            onChange={(e) => setRole(e.target.value)}
            placeholder="例如: 嵌入式驱动 / 自动化测试"
            className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
          />
        </div>

        <div className="grid grid-cols-2 gap-2">
          <div>
            <label className="block text-slate-300 mb-1">模型提供方</label>
            <select
              value={providerId}
              onChange={(e) => {
                const pid = e.target.value;
                setProviderId(pid);
                const found = providers.find((p) => p.id === pid);
                if (found) {
                  setModel(found.default_model);
                  setExtraCliArgs(found.cli_args || '');
                }
              }}
              className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
            >
              {providers.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label className="block text-slate-300 mb-1">Model 名称</label>
            <input
              value={model}
              onChange={(e) => setModel(e.target.value)}
              placeholder={
                isAgyCli
                  ? '留空用默认，或填指定模型名'
                  : isClaudeCli
                    ? '例如: glm-5.4'
                    : '例如: kimi-k3.1-pro'
              }
              className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
            />
          </div>
        </div>

        {isLocalCli && (
          <div className="p-2.5 rounded-lg bg-blue-950/30 border border-blue-500/30 space-y-2">
            <div className="flex items-center justify-between gap-2">
              <label className="block text-blue-200 font-medium">
                {cliName} 双向协议参数（继承本地{' '}
                {isAgyCli
                  ? '~/.gemini/antigravity-cli/'
                  : isClaudeCli
                    ? '~/.claude/'
                    : '~/.codex/'}{' '}
                配置）
              </label>
            </div>
            <div className="flex flex-wrap gap-1.5">
              <button
                type="button"
                onClick={() =>
                  setExtraCliArgs(
                    isAgyCli
                      ? '--dangerously-skip-permissions'
                      : isClaudeCli
                        ? '--dangerously-skip-permissions'
                        : '--dangerously-bypass-approvals-and-sandbox',
                  )
                }
                className="px-2 py-0.5 rounded bg-slate-900 hover:bg-slate-800 border border-slate-700 text-[10px] text-amber-300 cursor-pointer"
              >
                全权限自动执行
              </button>
              <button
                type="button"
                onClick={() =>
                  setExtraCliArgs(
                    isAgyCli
                      ? '--sandbox'
                      : isClaudeCli
                        ? '--permission-mode default'
                        : '--sandbox workspace-write',
                  )
                }
                className="px-2 py-0.5 rounded bg-slate-900 hover:bg-slate-800 border border-slate-700 text-[10px] text-emerald-300 cursor-pointer"
              >
                沙箱 + 聊天框弹窗审批
              </button>
              <button
                type="button"
                onClick={() =>
                  setExtraCliArgs(
                    isAgyCli
                      ? '--sandbox'
                      : isClaudeCli
                        ? '--permission-mode plan'
                        : '--sandbox read-only',
                  )
                }
                className="px-2 py-0.5 rounded bg-slate-900 hover:bg-slate-800 border border-slate-700 text-[10px] text-blue-300 cursor-pointer"
              >
                只读安全模式
              </button>
            </div>
            <input
              value={extraCliArgs}
              onChange={(e) => setExtraCliArgs(e.target.value)}
              placeholder={
                isAgyCli
                  ? '留空或 --sandbox / --dangerously-skip-permissions'
                  : isClaudeCli
                    ? '--permission-mode default 或 --dangerously-skip-permissions'
                    : '--sandbox workspace-write 或 --dangerously-bypass-approvals-and-sandbox'
              }
              className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 font-mono text-slate-100 outline-none"
            />
            <p className="text-[11px] text-slate-300">
              双向协议：
              <code className="text-blue-300">
                {isAgyCli
                  ? 'agy acp --stdio --add-dir <项目目录>'
                  : isClaudeCli
                    ? 'claude --print --input-format stream-json --output-format stream-json'
                    : 'codex app-server'}{' '}
                {model.trim() ? `(model=${model.trim()}) ` : ''}
                {extraCliArgs}
              </code>
            </p>
          </div>
        )}

        <div>
          <label className="block text-slate-300 mb-1">系统人设（System Prompt）</label>
          <textarea
            rows={4}
            value={systemPrompt}
            onChange={(e) => setSystemPrompt(e.target.value)}
            className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
          />
        </div>

        <div className={`p-2.5 rounded-lg bg-slate-950/70 border border-slate-800 space-y-2 ${isLocalCli ? 'opacity-60' : ''}`}>
          <div className="flex items-center justify-between gap-2">
            <span className="text-slate-300 font-medium">主机与硬件权限（内置 API 工具）</span>
            {isLocalCli && (
              <span className="text-[10px] text-amber-300">仅对 API / Mock 生效，CLI 由上方参数控制</span>
            )}
          </div>
          <div className="grid grid-cols-2 gap-2">
            <label className="flex items-center gap-2 cursor-pointer">
              <input type="checkbox" checked={canFs} onChange={(e) => setCanFs(e.target.checked)} />
              <span>读写当前项目目录</span>
            </label>
            <label className="flex items-center gap-2 cursor-pointer">
              <input
                type="checkbox"
                checked={canShell}
                onChange={(e) => setCanShell(e.target.checked)}
              />
              <span>执行终端命令</span>
            </label>
            <label className="flex items-center gap-2 cursor-pointer">
              <input
                type="checkbox"
                checked={canSerial}
                onChange={(e) => setCanSerial(e.target.checked)}
              />
              <span>操作主机串口设备</span>
            </label>
            <label className="flex items-center gap-2 cursor-pointer text-rose-300">
              <input
                type="checkbox"
                checked={requireApproval}
                onChange={(e) => setRequireApproval(e.target.checked)}
              />
              <span>写/发串口/跑命令需审批</span>
            </label>
          </div>
        </div>

        <div className="flex items-center justify-between pt-2">
          {initialAgent && onDelete ? (
            <button
              type="button"
              onClick={() => void onDelete(initialAgent.id).then(onClose)}
              className="inline-flex items-center gap-1 px-3 py-1.5 rounded-lg bg-rose-600/20 hover:bg-rose-600/40 text-rose-300 cursor-pointer"
            >
              <Trash2 className="w-3.5 h-3.5" />
              <span>删除成员</span>
            </button>
          ) : (
            <div />
          )}
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onClose}
              className="px-3 py-1.5 rounded-lg bg-slate-800 text-slate-300 hover:text-white cursor-pointer"
            >
              取消
            </button>
            <button
              type="submit"
              disabled={saving}
              className="px-4 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white font-medium cursor-pointer"
            >
              {saving ? '保存中...' : '保存'}
            </button>
          </div>
        </div>
      </form>
    </ModalShell>
  );
};

export const GroupModal: React.FC<{
  initialRoom?: Room | null;
  agents: Agent[];
  onClose: () => void;
  onSave: (input: CreateRoomInput, existingRoom?: Room | null) => Promise<void>;
}> = ({ initialRoom, agents, onClose, onSave }) => {
  const [name, setName] = useState(initialRoom?.name ?? '');
  const [topic, setTopic] = useState(initialRoom?.topic ?? '');
  const [selectedIds, setSelectedIds] = useState<string[]>(
    initialRoom?.member_ids ?? agents.map((a) => a.id),
  );
  const [routingMode, setRoutingMode] = useState<RoutingMode>(
    initialRoom?.routing_mode ?? 'auto_respond',
  );
  const [maxTurns, setMaxTurns] = useState(initialRoom?.max_auto_turns ?? 4);
  const [saving, setSaving] = useState(false);

  const toggleId = (id: string) => {
    setSelectedIds((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id],
    );
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim() || selectedIds.length === 0) return;
    setSaving(true);
    try {
      await onSave(
        {
          name: name.trim(),
          topic: topic.trim() || '专项协作群组',
          member_ids: selectedIds,
          routing_mode: routingMode,
          max_auto_turns: maxTurns,
        },
        initialRoom,
      );
      onClose();
    } finally {
      setSaving(false);
    }
  };

  return (
    <ModalShell title={initialRoom ? `编辑群组：${initialRoom.name}` : '创建 AI 协作群组'} onClose={onClose}>
      <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3 text-xs">
        <div>
          <label className="block text-slate-300 mb-1">群聊名称</label>
          <input
            required
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="例如: 串口协议联调小组"
            className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
          />
        </div>
        <div>
          <label className="block text-slate-300 mb-1">群目标 / 主题</label>
          <input
            value={topic}
            onChange={(e) => setTopic(e.target.value)}
            placeholder="例如: 调试设备 AT 指令握手与 CRC 校验"
            className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
          />
        </div>
        <div className="grid grid-cols-2 gap-2">
          <div>
            <label className="block text-slate-300 mb-1">发言调度模式</label>
            <select
              value={routingMode}
              onChange={(e) => setRoutingMode(e.target.value as RoutingMode)}
              className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
            >
              <option value="auto_respond">智能协作 (自动判断是否补充)</option>
              <option value="mentions_only">仅 @点名 回复</option>
              <option value="round_robin">轮流接龙发言</option>
            </select>
          </div>
          <div>
            <label className="block text-slate-300 mb-1">单次最大自动轮数</label>
            <input
              type="number"
              min={1}
              max={15}
              value={maxTurns}
              onChange={(e) => setMaxTurns(Number(e.target.value))}
              className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
            />
          </div>
        </div>
        <div>
          <label className="block text-slate-300 mb-1.5">选择拉入群的 AI 成员</label>
          <div className="space-y-1.5 max-h-40 overflow-y-auto p-2 rounded-lg bg-slate-950 border border-slate-800">
            {agents.map((a) => (
              <label key={a.id} className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={selectedIds.includes(a.id)}
                  onChange={() => toggleId(a.id)}
                />
                <span>
                  {a.avatar} <strong>{a.name}</strong>
                </span>
                <span className="text-slate-300">({a.role})</span>
              </label>
            ))}
          </div>
        </div>
        <div className="flex justify-end gap-2 pt-2">
          <button
            type="button"
            onClick={onClose}
            className="px-3 py-1.5 rounded-lg bg-slate-800 text-slate-300 cursor-pointer"
          >
            取消
          </button>
          <button
            type="submit"
            disabled={saving || selectedIds.length === 0}
            className="px-4 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white font-medium cursor-pointer"
          >
            {saving ? '保存中...' : initialRoom ? '保存群设置' : '创建群组'}
          </button>
        </div>
      </form>
    </ModalShell>
  );
};

export const SettingsModal: React.FC<{
  config: GlobalConfig;
  onClose: () => void;
  onSave: (config: GlobalConfig) => Promise<void>;
}> = ({ config, onClose, onSave }) => {
  const [providers, setProviders] = useState<ProviderConfig[]>(config.providers);
  const [saving, setSaving] = useState(false);

  const updateProvider = (idx: number, patch: Partial<ProviderConfig>) => {
    setProviders((prev) => prev.map((p, i) => (i === idx ? { ...p, ...patch } : p)));
  };

  const addCustomProvider = () => {
    setProviders((prev) => [
      ...prev,
      {
        id: `custom-${Date.now()}`,
        name: '自定义兼容接口',
        kind: 'open_ai_compatible',
        base_url: 'https://api.deepseek.com/v1',
        api_key: '',
        default_model: 'deepseek-chat',
        cli_args: '',
      },
    ]);
  };

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      await onSave({ ...config, providers });
      onClose();
    } finally {
      setSaving(false);
    }
  };

  return (
    <ModalShell title="全局模型与 API 设置（全项目共用）" onClose={onClose}>
      <form onSubmit={(e) => void handleSave(e)} className="space-y-3 text-xs">
        <div className="space-y-2.5 max-h-96 overflow-y-auto pr-1">
          {providers.map((p, idx) => (
            <div
              key={p.id}
              className="p-3 rounded-xl bg-slate-950 border border-slate-800 space-y-2"
            >
              <div className="flex items-center justify-between">
                <input
                  value={p.name}
                  onChange={(e) => updateProvider(idx, { name: e.target.value })}
                  className="bg-transparent font-semibold text-slate-100 outline-none border-b border-transparent focus:border-blue-500"
                />
                <span className="text-[10px] px-1.5 py-0.5 rounded bg-slate-800 text-slate-300">
                  {p.kind === 'mock'
                    ? '本地模拟'
                    : p.kind === 'codex_cli'
                      ? '本地 Codex CLI'
                      : p.kind === 'claude_cli'
                        ? '本地 Claude CLI'
                        : p.kind === 'agy_cli'
                          ? '本地 Agy CLI'
                          : 'OpenAI 兼容'}
                </span>
              </div>
              {(p.kind === 'codex_cli' || p.kind === 'claude_cli' || p.kind === 'agy_cli') && (
                <div className="space-y-2">
                  <div className="grid grid-cols-2 gap-2">
                    <div>
                      <label className="block text-slate-300 mb-0.5">CLI 命令名/路径</label>
                      <input
                        value={p.base_url}
                        onChange={(e) => updateProvider(idx, { base_url: e.target.value })}
                        placeholder={
                          p.kind === 'claude_cli'
                            ? 'claude'
                            : p.kind === 'agy_cli'
                              ? 'agy'
                              : 'codex'
                        }
                        className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none font-mono"
                      />
                    </div>
                    <div>
                      <label className="block text-slate-300 mb-0.5">默认模型</label>
                      <input
                        value={p.default_model}
                        onChange={(e) => updateProvider(idx, { default_model: e.target.value })}
                        placeholder={
                          p.kind === 'claude_cli'
                            ? 'glm-5.4'
                            : p.kind === 'agy_cli'
                              ? '留空用默认，或填指定模型'
                              : 'kimi-k3.1-pro'
                        }
                        className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none"
                      />
                    </div>
                  </div>
                  <div>
                    <label className="block text-slate-300 mb-0.5">
                      默认附加参数（自动使用本地{' '}
                      {p.kind === 'claude_cli'
                        ? '~/.claude/'
                        : p.kind === 'agy_cli'
                          ? '~/.gemini/antigravity-cli/'
                          : '~/.codex/'}{' '}
                      配置）
                    </label>
                    <input
                      value={p.cli_args}
                      onChange={(e) => updateProvider(idx, { cli_args: e.target.value })}
                      className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none font-mono"
                    />
                  </div>
                </div>
              )}
              {p.kind === 'open_ai_compatible' && (
                <>
                  <div className="grid grid-cols-2 gap-2">
                    <div>
                      <label className="block text-slate-300 mb-0.5">Base URL</label>
                      <input
                        value={p.base_url}
                        onChange={(e) => updateProvider(idx, { base_url: e.target.value })}
                        className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none"
                      />
                    </div>
                    <div>
                      <label className="block text-slate-300 mb-0.5">默认模型</label>
                      <input
                        value={p.default_model}
                        onChange={(e) => updateProvider(idx, { default_model: e.target.value })}
                        className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none"
                      />
                    </div>
                  </div>
                  <div>
                    <label className="block text-slate-300 mb-0.5">API Key</label>
                    <input
                      type="password"
                      value={p.api_key}
                      onChange={(e) => updateProvider(idx, { api_key: e.target.value })}
                      placeholder="sk-..."
                      className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none"
                    />
                  </div>
                </>
              )}
            </div>
          ))}
        </div>

        <div className="flex items-center justify-between pt-2">
          <button
            type="button"
            onClick={addCustomProvider}
            className="inline-flex items-center gap-1 px-3 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-slate-200 cursor-pointer"
          >
            <Plus className="w-3.5 h-3.5" />
            <span>新增 API 提供商</span>
          </button>
          <div className="flex gap-2">
            <button
              type="button"
              onClick={onClose}
              className="px-3 py-1.5 rounded-lg bg-slate-800 text-slate-300 cursor-pointer"
            >
              取消
            </button>
            <button
              type="submit"
              disabled={saving}
              className="px-4 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white font-medium cursor-pointer"
            >
              {saving ? '保存中...' : '保存设置'}
            </button>
          </div>
        </div>
      </form>
    </ModalShell>
  );
};

const ModalShell: React.FC<{
  title: string;
  onClose: () => void;
  children: React.ReactNode;
}> = ({ title, onClose, children }) => (
  <div className="fixed inset-0 z-50 bg-black/70 backdrop-blur-xs flex items-center justify-center p-4">
    <div className="w-full max-w-lg max-h-[90vh] flex flex-col rounded-2xl bg-slate-900 border border-slate-700 shadow-2xl overflow-hidden">
      <div className="px-4 py-3 border-b border-slate-800 flex items-center justify-between shrink-0">
        <h2 className="text-sm font-semibold text-white">{title}</h2>
        <button
          type="button"
          onClick={onClose}
          className="text-slate-300 hover:text-white p-1 rounded cursor-pointer"
        >
          <X className="w-4 h-4" />
        </button>
      </div>
      <div className="p-4 overflow-y-auto">{children}</div>
    </div>
  </div>
);
