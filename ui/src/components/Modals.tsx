import React, { useEffect, useState } from 'react';
import {
  ArrowUpCircle,
  BookOpen,
  ChevronRight,
  Check,
  Copy,
  Download,
  ExternalLink,
  Folder,
  Globe,
  MessageSquare,
  Plus,
  RefreshCw,
  Trash2,
  X,
} from 'lucide-react';
import { api, setRemoteToken } from '../api';
import { client, hostCapabilities, useHostCapabilities } from '../capabilities';
import { transport } from '../transport';
import { hardwareRole, suggestedHardwareRole } from '../engineeringRoles';
import { useExtensions } from '../extensions';
import { SkillManager } from './SkillManager';
import { ExtensionSkills } from './ExtensionSkills';
import { getDemoScene } from '../demoData';
import { ModelInput } from './ModelInput';
import { FeishuBindings } from './FeishuBindings';
import { getT, normalizeLang, SUPPORTED_LOCALES, type Lang } from '../i18n';
import type {
  Agent,
  AgentGroup,
  AgentTemplate,
  AppUpdateInfo,
  ApplyUpdateResult,
  CreateRoomInput,
  FeishuConfig,
  FeishuStatus,
  GlobalConfig,
  ProviderConfig,
  ProviderKind,
  ReasoningEffort,
  RemoteServerStatus,
  Room,
  RoutingMode,
  SkillDefinition,
  UpdateCheckResult,
  UpsertAgentInput,
  WorkspaceInfo,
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

const OPENAI_EFFORTS: ReasoningEffort[] = ['none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'];
const REASONING_EFFORTS: Record<ProviderKind, ReasoningEffort[]> = {
  codex_cli: OPENAI_EFFORTS,
  open_ai_compatible: OPENAI_EFFORTS,
  claude_cli: ['low', 'medium', 'high', 'xhigh', 'max'],
  agy_cli: ['low', 'medium', 'high', 'xhigh'],
  mock: [],
};

type RoleDraft = Partial<Pick<AgentTemplate,
  | 'role'
  | 'avatar'
  | 'color'
  | 'system_prompt'
  | 'skill_ids'
  | 'can_use_fs'
  | 'can_use_shell'
  | 'can_use_serial'
  | 'require_approval_for_write'
>> & { promptName?: string };

function personalizePrompt(template: AgentTemplate, draft: RoleDraft, name: string) {
  const prompt = draft.system_prompt ?? template.system_prompt;
  const [prefix, suffix] = template.system_prompt.split(template.name);
  const original = prefix + (draft.promptName || template.name);
  // Only update the template's opening identity if the user kept it intact.
  if (!suffix || !prompt.startsWith(original + suffix[0])) return prompt;
  return prefix + (name.trim() || template.name) + prompt.slice(original.length);
}

function suggestName(base: string, existingNames: string[]) {
  const taken = new Set(existingNames.map((name) => name.trim().toLowerCase()));
  let name = base;
  for (let i = 2; taken.has(name.toLowerCase()); i++) name = `${base}${i}`;
  return name;
}

export const AgentModal: React.FC<{
  lang: Lang;
  initialAgent: Agent | null;
  targetGroup?: AgentGroup;
  existingNames: string[];
  providers: ProviderConfig[];
  availableSkills: SkillDefinition[];
  onClose: () => void;
  onSave: (input: UpsertAgentInput) => Promise<void>;
  onDelete?: (agentId: string) => Promise<void>;
}> = ({ lang, initialAgent, targetGroup, existingNames, providers, availableSkills, onClose, onSave, onDelete }) => {
  const t = getT(lang);
  const defaultProvider = providers[0]?.id ?? 'mock';
  const [templates, setTemplates] = useState<AgentTemplate[] | null>(null);
  const [templateId, setTemplateId] = useState('');
  const [skillSearch, setSkillSearch] = useState('');
  const [boundOnly, setBoundOnly] = useState(false);
  const [typedName, setTypedName] = useState(initialAgent?.name);
  const [drafts, setDrafts] = useState<Record<string, RoleDraft>>({});
  const showTemplates = !initialAgent && !getDemoScene();
  useEffect(() => {
    if (getDemoScene()) return;
    let active = true;
    api.getAgentTemplates(lang).then(
      (items) => {
        if (!active) return;
        setTemplates(items);
        setTemplateId(id => items.some(item => item.id === id) ? id : '');
      },
      () => {
        if (!active) return;
        setTemplates([]);
        setTemplateId('');
      },
    );
    return () => { active = false; };
  }, [showTemplates, lang]);

  const template = templates?.find((item) => item.id === templateId);
  const name = typedName ?? (template ? suggestName(template.name, existingNames) : '');
  const draft = drafts[templateId] ?? {};
  const patchDraft = (patch: RoleDraft) =>
    setDrafts((prev) => ({ ...prev, [templateId]: { ...prev[templateId], ...patch } }));
  const {
    role = t.defaultAgentRole,
    avatar = '🤖',
    color = '#3b82f6',
    skill_ids: skillIds = [],
    can_use_fs: canFs = true,
    can_use_shell: canShell = false,
    can_use_serial: canSerial = false,
    require_approval_for_write: requireApproval = true,
  } = { ...(initialAgent ?? template), ...draft };
  const [upgrade, selectUpgrade] = useState<string>();
  const suggested = suggestedHardwareRole(templates ?? [], role, initialAgent?.skill_ids ?? []);
  const upgradeId = upgrade ?? suggested?.id ?? '';
  const additions = templates?.find(item => item.id === upgradeId)?.skill_ids.filter(id =>
    !skillIds.includes(id) && availableSkills.some(skill => skill.id === id && !skill.error)) ?? [];
  const query = skillSearch.trim().toLowerCase();
  const visibleSkills = availableSkills.filter(skill =>
    (!boundOnly || skillIds.includes(skill.id)) &&
    [skill.id, skill.description].some(value => value.toLowerCase().includes(query)));
  const systemPrompt = template
    ? personalizePrompt(template, draft, name)
    : draft.system_prompt ?? initialAgent?.system_prompt ?? t.defaultAgentPrompt;
  const promptChanges = Object.entries(useExtensions()).flatMap(([id, mod]) => {
    const change = mod?.workspaceExtension?.(lang).promptContribution?.(upgradeId, systemPrompt);
    return change && change.text !== systemPrompt ? [{ ...change, id }] : [];
  });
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
  const [effortByProvider, setEffortByProvider] = useState<Record<string, ReasoningEffort | ''>>({
    [providerId]: initialAgent?.reasoning_effort ?? '',
  });
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);

  const selectedProvider = providers.find((p) => p.id === providerId);
  const isLocalCli =
    selectedProvider?.kind === 'codex_cli' ||
    selectedProvider?.kind === 'claude_cli' ||
    selectedProvider?.kind === 'agy_cli';
  const efforts = selectedProvider ? REASONING_EFFORTS[selectedProvider.kind] : [];
  const selectedEffort = effortByProvider[providerId];
  const reasoningEffort = selectedEffort && efforts.includes(selectedEffort) ? selectedEffort : '';
  const isClaudeCli = selectedProvider?.kind === 'claude_cli';
  const isAgyCli = selectedProvider?.kind === 'agy_cli';
  const cliName = isClaudeCli ? 'Claude' : isAgyCli ? 'Agy' : 'Codex';

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim() || (templateId && !template)) return;
    setSaving(true);
    setSaveError(null);
    try {
      await onSave({
        id: initialAgent?.id ?? null,
        group_id: targetGroup?.id,
        name: name.trim(),
        role: role.trim(),
        avatar: avatar.trim() || '🤖',
        color,
        system_prompt: systemPrompt,
        skill_ids: skillIds,
        provider_id: providerId,
        model: model.trim(),
        extra_cli_args: extraCliArgs.trim(),
        reasoning_effort: reasoningEffort,
        can_use_fs: canFs,
        can_use_shell: canShell,
        can_use_serial: canSerial,
        require_approval_for_write: requireApproval,
      });
      onClose();
    } catch (err) {
      setSaveError(String(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <ModalShell
      title={initialAgent ? t.editAgentTitle(initialAgent.name)
        : targetGroup ? `${t.addAgentTitle} · ${targetGroup.name}` : t.addAgentTitle}
      onClose={onClose}
    >
      <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3 text-xs">
        {showTemplates && (
          <div>
            <label htmlFor="agent-template" className="block text-slate-300 mb-1">
              {t.roleTemplateLabel}
            </label>
            <select
              id="agent-template"
              value={templateId}
              disabled={!templates?.length}
              onChange={(e) => {
                setTemplateId(e.target.value);
                setSkillSearch('');
                setBoundOnly(false);
              }}
              className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none focus:border-blue-500"
            >
              <option value="">{t.customRole}</option>
              {[false, true].map(hardware => {
                const roles = templates?.filter(item => hardwareRole(item) === hardware);
                const label = hardware ? t.hardwareRoles : t.generalTemplates;
                return roles?.length ? (
                  <optgroup label={label} key={label}>
                    {roles.map(item => (
                      <option key={item.id} value={item.id}>{item.avatar} {item.role} · {item.name}</option>
                    ))}
                  </optgroup>
                ) : null;
              })}
            </select>
            {templates?.length === 0 ? (
              <p className="mt-1 text-[11px] text-amber-300">{t.roleTemplateError}</p>
            ) : (
              <p className="mt-1 text-[11px] text-slate-400">{t.roleTemplateHint}</p>
            )}
          </div>
        )}
        <div className="grid grid-cols-4 gap-2 items-end">
          <div className="col-span-2">
            <label className="block text-slate-300 mb-1">{t.nameLabel}</label>
            <input
              required
              value={name}
              onChange={(e) => setTypedName(e.target.value)}
              placeholder={t.namePlaceholder}
              className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
            />
          </div>
          <div>
            <label className="block text-slate-300 mb-1">{t.avatarCustomLabel}</label>
            <div className="flex items-center gap-1.5">
              <span
                className="w-8 h-8 rounded-lg flex items-center justify-center text-base shrink-0"
                style={{ backgroundColor: `${color}28`, border: `1.5px solid ${color}` }}
              >
                {avatar || '🤖'}
              </span>
              <input
                value={avatar}
                onChange={(e) => patchDraft({ avatar: e.target.value })}
                className="w-full min-w-0 bg-slate-950 border border-slate-700 rounded-lg px-1.5 py-1.5 text-slate-100 outline-none text-center"
              />
            </div>
          </div>
          <div>
            <label className="block text-slate-300 mb-1">{t.colorCustomLabel}</label>
            <input
              type="color"
              value={color}
              onChange={(e) => patchDraft({ color: e.target.value })}
              className="w-full h-8 bg-slate-950 border border-slate-700 rounded-lg p-0.5 cursor-pointer"
            />
          </div>
        </div>

        {/* Preset Avatar Emoji Grid (24 options) + Multi-color Palette (12 colors) */}
        <div className="p-2.5 rounded-xl bg-slate-950/80 border border-slate-800 space-y-2">
          <div className="flex items-center justify-between">
            <span className="text-[11px] text-slate-300 font-medium">{t.avatarPickerTitle}</span>
            <span className="text-[10px] text-slate-400">{t.avatarPickerHint}</span>
          </div>
          <div className="grid grid-cols-12 gap-1">
            {AVATAR_PRESETS.map((item) => {
              const selected = avatar === item.emoji;
              return (
                <button
                  key={item.emoji}
                  type="button"
                  onClick={() => patchDraft({ avatar: item.emoji, color: initialAgent ? color : item.defaultColor })}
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
            <span className="text-[11px] text-slate-300 font-medium">{t.colorPickerTitle}</span>
            <div className="flex items-center gap-1.5 flex-wrap">
              {COLOR_PRESETS.map((c) => {
                const selected = color.toLowerCase() === c.toLowerCase();
                return (
                  <button
                    key={c}
                    type="button"
                    onClick={() => patchDraft({ color: c })}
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
          <label className="block text-slate-300 mb-1">{t.roleLabel}</label>
          <input
            value={role}
            onChange={(e) => patchDraft({ role: e.target.value })}
            placeholder={t.rolePlaceholder}
            className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
          />
        </div>

        <div className="grid grid-cols-2 gap-2">
          <div>
            <label className="block text-slate-300 mb-1">{t.modelProviderLabel}</label>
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
          <ModelInput
            key={providerId}
            t={t}
            label={t.modelNameLabel}
            provider={selectedProvider}
            savedProvider={selectedProvider}
            value={model}
            onChange={setModel}
            placeholder={isAgyCli ? t.modelPlaceholderDefault : t.modelManual}
            className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
          />
          {efforts.length > 0 && (
            <div className="col-span-2 grid grid-cols-2 gap-x-2 items-center">
              <div>
                <label htmlFor="agent-reasoning-effort" className="block text-slate-300 mb-1">
                  {t.reasoningEffortLabel}
                </label>
                <select
                  id="agent-reasoning-effort"
                  value={reasoningEffort}
                  aria-describedby="agent-effort-hint"
                  onChange={(e) => {
                    const value = e.target.value as ReasoningEffort | '';
                    setEffortByProvider((prev) => ({ ...prev, [providerId]: value }));
                  }}
                  className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
                >
                  <option value="">{t.reasoningEffortDefault}</option>
                  {efforts.map((effort) => (
                    <option key={effort} value={effort}>
                      {t.reasoningEffortLevels[effort]} ({effort})
                    </option>
                  ))}
                </select>
              </div>
              <p id="agent-effort-hint" className="text-[11px] text-slate-400 pt-4">
                {isLocalCli ? t.reasoningEffortHint : t.reasoningEffortApiHint}
              </p>
            </div>
          )}
        </div>

        {isLocalCli && (
          <div className="p-2.5 rounded-lg bg-blue-950/30 border border-blue-500/30 space-y-2">
            <div className="flex items-center justify-between gap-2">
              <label className="block text-blue-200 font-medium">
                {t.cliParamsTitle(
                  cliName,
                  isAgyCli
                    ? '~/.gemini/antigravity-cli/'
                    : isClaudeCli
                      ? '~/.claude/'
                      : '~/.codex/',
                )}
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
                {t.presetFullAccess}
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
                {t.presetWorkspaceWrite}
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
                {t.presetReadOnly}
              </button>
            </div>
            <input
              value={extraCliArgs}
              onChange={(e) => setExtraCliArgs(e.target.value)}
              placeholder={
                isAgyCli
                  ? t.cliArgsPlaceholderAgy
                  : isClaudeCli
                    ? t.cliArgsPlaceholderClaude
                    : t.cliArgsPlaceholderCodex
              }
              className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 font-mono text-slate-100 outline-none"
            />
            <p className="text-[11px] text-slate-300">
              {t.protocolLabel}
              <code className="text-blue-300">
                {isAgyCli
                  ? t.agyDirFlag
                  : isClaudeCli
                    ? 'claude --print --input-format stream-json --output-format stream-json'
                    : 'codex app-server'}{' '}
                {model.trim() ? `(model=${model.trim()}) ` : ''}
                {reasoningEffort ? `(effort=${reasoningEffort}) ` : ''}
                {extraCliArgs}
              </code>
            </p>
          </div>
        )}

        <div>
          <label className="block text-slate-300 mb-1">{t.systemPromptLabel}</label>
          <textarea
            rows={4}
            value={systemPrompt}
            onChange={(e) => patchDraft({ system_prompt: e.target.value, promptName: name.trim() })}
            className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
          />
        </div>

        <div className="p-2.5 rounded-lg bg-slate-950/70 border border-slate-800 space-y-2">
          <div className="flex justify-between items-center text-slate-300 font-medium">
            <span>{t.skillsLabel} ({skillIds.filter(id => !id.includes(':')).length})</span>
            <label className="flex items-center gap-1.5 cursor-pointer">
              <input type="checkbox" checked={boundOnly} onChange={e => setBoundOnly(e.target.checked)} />
              {t.boundSkills}
            </label>
          </div>
          {initialAgent && templates?.some(hardwareRole) && <details open={!!suggested} className="text-xs">
            <summary className="cursor-pointer text-teal-300">{t.hwAddSkills}</summary>
            <div className="flex gap-2 mt-2">
              <select className="min-w-0 flex-1 p-1.5 bg-slate-900 rounded" aria-label={t.hardwareRoles} value={upgradeId}
                onChange={e => selectUpgrade(e.target.value)}>
                <option value="">{t.hardwareRoles}</option>
                {templates.filter(hardwareRole).map(item => <option key={item.id} value={item.id}>{item.role}</option>)}
              </select>
              <button type="button" disabled={!additions.length} className="rounded px-2 bg-teal-800 enabled:cursor-pointer disabled:opacity-50"
                onClick={() => { patchDraft({ skill_ids: [...skillIds, ...additions] }); setBoundOnly(true); setSkillSearch(''); }}>
                {t.hwAddSkills} +{additions.length}
              </button>
            </div>
            <p className="mt-1 break-words text-slate-400">{additions.join(' · ') || t.hwSkillHint}</p>
          </details>}
          {initialAgent && promptChanges.map(({ id, text, label }) =>
            <button type="button" key={id} className="text-amber-300 cursor-pointer mt-2 text-left text-xs"
              onClick={() => patchDraft({ system_prompt: text })}>{label}</button>)}
          <input type="search" value={skillSearch} placeholder={t.findSkill} aria-label={t.findSkill}
            onChange={e => setSkillSearch(e.target.value)}
            className="w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1.5 text-slate-200" />
          {availableSkills.length === 0 ? (
            <p className="text-[11px] text-slate-500">{t.noSkillsAvailable}</p>
          ) : (
            <div className="max-h-44 overflow-y-auto space-y-1.5 pr-1">
              {!visibleSkills.length && <p className="text-slate-400">{t.noMatchingSkills}</p>}
              {visibleSkills.map((skill) => {
                const checked = skillIds.includes(skill.id);
                return (
                  <label
                    key={skill.id}
                    className={`flex items-start gap-2 rounded border px-2 py-1.5 ${
                      checked ? 'border-blue-500/50 bg-blue-950/20' : 'border-slate-800'
                    }`}
                  >
                    <input
                      type="checkbox"
                      checked={checked}
                      disabled={Boolean(skill.error) && !checked}
                      onChange={() =>
                        patchDraft({
                          skill_ids: checked
                            ? skillIds.filter((id) => id !== skill.id)
                            : [...skillIds, skill.id],
                        })
                      }
                      className="mt-0.5 accent-blue-500"
                    />
                    <span className="min-w-0">
                      <span className="flex flex-wrap items-center gap-1.5 text-slate-200">
                        <code>{skill.id}</code>
                        <span className="text-[10px] text-slate-500">
                          {skill.source === 'built_in' ? t.skillSourceBuiltIn : skill.source === 'external' ? t.skillSourceExternal : t.skillSourceGlobal}
                        </span>
                      </span>
                      {skill.error ? (
                        <span className="block text-[11px] text-amber-300">
                          {t.skillLoadError} {skill.error}
                        </span>
                      ) : (
                        <span className="block text-[11px] text-slate-400">{skill.description}</span>
                      )}
                    </span>
                  </label>
                );
              })}
            </div>
          )}
          <ExtensionSkills lang={lang} ids={skillIds} query={query} boundOnly={boundOnly}
            onChange={ids => patchDraft({ skill_ids: ids })} />
          {skillIds
            .filter((id) => !id.includes(':') && !availableSkills.some((skill) => skill.id === id))
            .map((id) => (
              <label key={id} className="flex items-center gap-2 text-[11px] text-amber-300">
                <input
                  type="checkbox"
                  checked
                  onChange={() => patchDraft({ skill_ids: skillIds.filter((item) => item !== id) })}
                  className="accent-blue-500"
                />
                <span>{t.skillMissing} <code>{id}</code></span>
              </label>
            ))}
        </div>

        <div className={`p-2.5 rounded-lg bg-slate-950/70 border border-slate-800 space-y-2 ${isLocalCli ? 'opacity-60' : ''}`}>
          <div className="flex items-center justify-between gap-2">
            <span className="text-slate-300 font-medium">{t.permissionsLabel}</span>
            {isLocalCli && (
              <span className="text-[10px] text-amber-300">{t.permissionsCliNote}</span>
            )}
          </div>
          <div className="grid grid-cols-2 gap-2">
            <label className="flex items-center gap-2 cursor-pointer">
              <input type="checkbox" checked={canFs} onChange={(e) => patchDraft({ can_use_fs: e.target.checked })} />
              <span>{t.permReadWriteFs}</span>
            </label>
            <label className="flex items-center gap-2 cursor-pointer">
              <input
                type="checkbox"
                checked={canShell}
                onChange={(e) => patchDraft({ can_use_shell: e.target.checked })}
              />
              <span>{t.permExecShell}</span>
            </label>
            <label className="flex items-center gap-2 cursor-pointer">
              <input
                type="checkbox"
                checked={canSerial}
                onChange={(e) => patchDraft({ can_use_serial: e.target.checked })}
              />
              <span>{t.permOperateSerial}</span>
            </label>
            <label className="flex items-center gap-2 cursor-pointer text-rose-300">
              <input
                type="checkbox"
                checked={requireApproval}
                onChange={(e) => patchDraft({ require_approval_for_write: e.target.checked })}
              />
              <span>{t.permRequireWriteApproval}</span>
            </label>
          </div>
        </div>

        {saveError && <div role="alert" className="text-rose-300 break-words">{saveError}</div>}
        <div className="flex items-center justify-between pt-2">
          {initialAgent && onDelete ? (
            <button
              type="button"
              onClick={() => void onDelete(initialAgent.id).then(onClose)}
              className="inline-flex items-center gap-1 px-3 py-1.5 rounded-lg bg-rose-600/20 hover:bg-rose-600/40 text-rose-300 cursor-pointer"
            >
              <Trash2 className="w-3.5 h-3.5" />
              <span>{t.deleteMember}</span>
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
              {t.cancel}
            </button>
            <button
              type="submit"
              disabled={saving || Boolean(templateId && !template)}
              className="px-4 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white font-medium cursor-pointer"
            >
              {saving ? t.saving : t.save}
            </button>
          </div>
        </div>
      </form>
    </ModalShell>
  );
};

export const GroupModal: React.FC<{
  lang: Lang;
  workspaceId: string | null;
  initialRoom?: Room | null;
  agents: Agent[];
  onClose: () => void;
  onSave: (input: CreateRoomInput, existingRoom?: Room | null) => Promise<void>;
}> = ({ lang, workspaceId, initialRoom, agents, onClose, onSave }) => {
  const t = getT(lang);
  const [name, setName] = useState(initialRoom?.name ?? '');
  const [topic, setTopic] = useState(initialRoom?.topic ?? '');
  const [selectedIds, setSelectedIds] = useState<string[]>(
    initialRoom?.member_ids ?? agents.map((a) => a.id),
  );
  const selected = new Set(selectedIds);
  const selectedCount = agents.filter((a) => selected.has(a.id)).length;
  const allSelected = agents.length > 0 && selectedCount === agents.length;
  const [routingMode, setRoutingMode] = useState<RoutingMode>(
    initialRoom?.routing_mode ?? 'auto_respond',
  );
  const [maxTurns, setMaxTurns] = useState(initialRoom?.max_auto_turns ?? 4);
  const [createWorktree, setCreateWorktree] = useState(false);
  const [worktreeBranch, setWorktreeBranch] = useState('');
  const [isGitRepo, setIsGitRepo] = useState<boolean | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (initialRoom || !workspaceId || getDemoScene()) {
      setIsGitRepo(null);
      return;
    }
    let cancelled = false;
    void api
      .getGitStatus(workspaceId, null)
      .then((res) => {
        if (!cancelled) {
          setIsGitRepo(res.repo.is_git_repo);
          if (!res.repo.is_git_repo) setCreateWorktree(false);
        }
      })
      .catch(() => {
        if (!cancelled) setIsGitRepo(null);
      });
    return () => {
      cancelled = true;
    };
  }, [initialRoom, workspaceId]);

  const toggleId = (id: string) => {
    setSelectedIds((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id],
    );
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim() || selectedIds.length === 0) return;
    setSaving(true);
    setErrorMsg(null);
    try {
      await onSave(
        {
          name: name.trim(),
          topic: topic.trim() || t.defaultGroupTopic,
          member_ids: selectedIds,
          routing_mode: routingMode,
          max_auto_turns: maxTurns,
          create_worktree: !initialRoom ? createWorktree : false,
          worktree_branch:
            !initialRoom && createWorktree && worktreeBranch.trim()
              ? worktreeBranch.trim()
              : null,
        },
        initialRoom,
      );
      onClose();
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <ModalShell
      title={initialRoom ? t.editGroupTitle(initialRoom.name) : t.createGroupTitle}
      onClose={onClose}
    >
      <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3 text-xs">
        <div>
          <label className="block text-slate-300 mb-1">{t.groupNameLabel}</label>
          <input
            required
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder={t.groupNamePlaceholder}
            className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
          />
        </div>
        <div>
          <label className="block text-slate-300 mb-1">{t.groupTopicLabel}</label>
          <input
            value={topic}
            onChange={(e) => setTopic(e.target.value)}
            placeholder={t.groupTopicPlaceholder}
            className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
          />
        </div>
        <div className="grid grid-cols-2 gap-2">
          <div>
            <label className="block text-slate-300 mb-1">{t.turnStrategyLabel}</label>
            <select
              value={routingMode}
              onChange={(e) => setRoutingMode(e.target.value as RoutingMode)}
              className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
            >
              <option value="auto_respond">{t.optAutoRespond}</option>
              <option value="mentions_only">{t.optMentionsOnly}</option>
              <option value="round_robin">{t.optRoundRobin}</option>
            </select>
          </div>
          <div>
            <div className="flex items-center justify-between mb-1">
              <label className="text-slate-300">{t.maxTurnsLabel}</label>
              <div className="flex items-center gap-1">
                {[4, 8, 16].map((n) => (
                  <button
                    key={n}
                    type="button"
                    onClick={() => setMaxTurns(n)}
                    className={`px-1.5 py-0.5 rounded text-[10px] border cursor-pointer ${
                      maxTurns === n
                        ? 'bg-blue-600/30 border-blue-500 text-blue-200'
                        : 'bg-slate-900 border-slate-700 text-slate-300 hover:text-white'
                    }`}
                  >
                    {n}
                  </button>
                ))}
              </div>
            </div>
            <input
              type="number"
              min={1}
              max={32}
              value={maxTurns}
              onChange={(e) => setMaxTurns(Number(e.target.value))}
              className="w-full bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
            />
          </div>
        </div>
        <div>
          <div className="flex items-center justify-between gap-2 text-slate-300 mb-1.5">
            <span>{t.selectMembersLabel}</span>
            <label className="flex shrink-0 items-center gap-1.5 cursor-pointer has-disabled:cursor-not-allowed has-disabled:opacity-50">
              <input
                type="checkbox"
                checked={allSelected}
                disabled={!agents.length}
                ref={(el) => { if (el) el.indeterminate = selectedCount > 0 && !allSelected; }}
                onChange={(e) => setSelectedIds(e.target.checked ? agents.map((a) => a.id) : [])}
              />
              {t.allMembers}
              <span className="text-slate-400 tabular-nums">{selectedCount}/{agents.length}</span>
            </label>
          </div>
          <div className="space-y-1.5 max-h-40 overflow-y-auto p-2 rounded-lg bg-slate-950 border border-slate-800">
            {agents.map((a) => (
              <label key={a.id} className="flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={selected.has(a.id)}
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
        {!initialRoom ? (
          <div className="p-2.5 rounded-lg bg-slate-950/80 border border-slate-800 space-y-2">
            <label
              className={`flex items-center gap-2 ${
                isGitRepo === false ? 'cursor-not-allowed text-slate-500' : 'cursor-pointer text-slate-200'
              }`}
            >
              <input
                type="checkbox"
                checked={createWorktree}
                disabled={isGitRepo === false}
                onChange={(e) => setCreateWorktree(e.target.checked)}
              />
              <span>{t.worktreeCreateOnNewGroup}</span>
            </label>
            {isGitRepo === false && (
              <div className="text-[11px] text-amber-300/90">{t.worktreeNotGitRepo}</div>
            )}
            {createWorktree && isGitRepo !== false && (
              <div>
                <label className="block text-slate-400 mb-1 text-[11px]">
                  {t.worktreeBranchLabel}
                </label>
                <input
                  value={worktreeBranch}
                  onChange={(e) => setWorktreeBranch(e.target.value)}
                  placeholder={t.worktreeBranchPlaceholder}
                  className="w-full bg-slate-900 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 outline-none"
                />
              </div>
            )}
          </div>
        ) : initialRoom.worktree_branch ? (
          <div className="px-2.5 py-1.5 rounded-lg bg-violet-950/40 border border-violet-500/30 text-[11px] text-violet-200 font-mono">
            Worktree: {initialRoom.worktree_branch}
          </div>
        ) : null}
        {errorMsg && (
          <div className="px-2.5 py-2 rounded-lg bg-rose-950/60 border border-rose-500/40 text-rose-200 text-xs break-all">
            {errorMsg}
          </div>
        )}
        <div className="flex justify-end gap-2 pt-2">
          <button
            type="button"
            onClick={onClose}
            className="px-3 py-1.5 rounded-lg bg-slate-800 text-slate-300 cursor-pointer"
          >
            {t.cancel}
          </button>
          <button
            type="submit"
            disabled={saving || selectedIds.length === 0}
            className="px-4 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white font-medium cursor-pointer"
          >
            {saving ? t.saving : initialRoom ? t.saveGroupBtn : t.createGroupBtn}
          </button>
        </div>
      </form>
    </ModalShell>
  );
};

const emptyFeishuBot = (): FeishuConfig => ({
  enabled: false,
  domain: 'https://open.feishu.cn',
  mode: 'websocket',
  app_id: '',
  app_secret: '',
  verification_token: '',
  encrypt_key: '',
  default_workspace_id: null,
  default_room_id: null,
  bindings: [],
  subscriptions: [],
  forward_user_messages: false,
  forward_agent_replies: true,
  forward_errors: true,
  forward_progress: false,
  forward_approvals: true,
  auto_reply_group_mentions_only: true,
});

export const SettingsModal: React.FC<{
  lang: Lang;
  config: GlobalConfig;
  workspaces?: WorkspaceInfo[];
  activeWorkspaceId?: string | null;
  activeRooms?: Room[];
  onSkillsChange: (skills: SkillDefinition[], deletedId?: string) => void;
  onClose: () => void;
  onSave: (config: GlobalConfig) => Promise<void>;
}> = ({
  lang,
  config,
  workspaces = [],
  activeWorkspaceId = null,
  activeRooms = [],
  onSkillsChange,
  onClose,
  onSave,
}) => {
  const [manageSkills, setManageSkills] = useState(false);
  const [language, setLanguage] = useState<Lang>(normalizeLang(config.language ?? lang));
  const t = getT(language);
  const [providers, setProviders] = useState<ProviderConfig[]>(config.providers);
  const [bots, setBots] = useState<FeishuConfig[]>(() => [
    { ...emptyFeishuBot(), ...config.feishu },
    ...(config.additional_feishu_bots ?? []).map((bot) => ({ ...emptyFeishuBot(), ...bot })),
  ]);
  const [botIndex, setBotIndex] = useState(0);
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [statuses, setStatuses] = useState<FeishuStatus[]>([]);
  const [test, setTest] = useState<{
    bot: FeishuConfig;
    pending?: boolean;
    message?: string;
    error?: string;
  } | null>(null);
  const feishu = bots[botIndex];
  const setFeishu = (edit: (prev: FeishuConfig) => FeishuConfig) => {
    const next = edit(feishu);
    setBots(bots.map((bot, i) => (i === botIndex ? next : bot)));
  };
  const selectBot = (index: number) => {
    setBotIndex(index);
    setConfirmRemove(false);
    setTest(null);
  };
  const removeBot = () => {
    const remaining = bots.filter((_, i) => i !== botIndex);
    setBots(remaining.length ? remaining : [emptyFeishuBot()]);
    selectBot(Math.max(0, botIndex - 1));
  };
  const savedBots = [config.feishu, ...(config.additional_feishu_bots ?? [])];
  const statusFor = (bot: FeishuConfig) => {
    const saved = savedBots.find((item) => item?.app_id.trim() === bot.app_id.trim());
    if (
      !saved ||
      saved.enabled !== bot.enabled ||
      saved.mode !== bot.mode ||
      saved.domain !== bot.domain ||
      saved.app_secret !== bot.app_secret ||
      saved.verification_token !== bot.verification_token
    ) return;
    return statuses.find((st) => st.app_id === bot.app_id.trim());
  };
  const botState = (bot: FeishuConfig, status?: FeishuStatus) => {
    if (!bot.enabled) return t.feishuDisabled;
    return status?.connected ? t.feishuStatusConnected : t.feishuStatusDisconnected;
  };
  const feishuStatus = statusFor(feishu);
  const savedBot = savedBots.find((bot) => bot?.app_id.trim() === feishu.app_id.trim());
  const hasRoutes = feishu.bindings.length > 0 || !!feishu.subscriptions?.length;
  const defaultChanged = savedBot?.default_workspace_id !== feishu.default_workspace_id
    || savedBot?.default_room_id !== feishu.default_room_id;
  const routesChanged = statuses.some((status) => {
    const saved = savedBots.find((b) => b?.app_id.trim() === status.app_id);
    const live = status.fixed_bindings;
    return saved && live && (live.length !== saved.bindings.length || live.some((b, i) => {
      const original = saved.bindings[i];
      return b.chat_id !== original.chat_id || b.workspace_id !== original.workspace_id
        || b.room_id !== original.room_id;
    }));
  });
  const feishuTesting = test?.bot === feishu && test.pending;
  const feishuTestMsg = test?.bot === feishu && test.message;
  const feishuError = test?.bot === feishu && test.error;
  const ids = bots.map((bot) => bot.app_id.trim());
  const tokens = bots.filter((bot) => bot.enabled && bot.mode === 'webhook')
    .map((bot) => bot.verification_token.trim());
  const botError = bots.some((bot) => (bot.enabled || bots.length > 1) && !bot.app_id.trim())
    ? t.feishuMissingId
    : new Set(ids).size !== ids.length
      ? t.feishuDuplicateId
      : tokens.length > 1 && (tokens.includes('') || new Set(tokens).size !== tokens.length)
        ? t.feishuTokenConflict
        : routesChanged ? t.feishuRoutesChanged : null;
  const [feishuRoomsByWs, setFeishuRoomsByWs] = useState<Record<string, Room[]>>(() =>
    activeWorkspaceId ? { [activeWorkspaceId]: activeRooms } : {},
  );
  const [remoteEnabled, setRemoteEnabled] = useState<boolean>(
    config.remote_access?.enabled ?? false,
  );
  const [remoteBind, setRemoteBind] = useState<string>(
    config.remote_access?.bind_addr || '127.0.0.1:8765',
  );
  const [remoteTokenInput, setRemoteTokenInput] = useState<string>(
    config.remote_access?.token || '',
  );
  const [remoteStatus, setRemoteStatus] = useState<RemoteServerStatus | null>(null);
  const [remoteBusy, setRemoteBusy] = useState(false);
  const [remoteError, setRemoteError] = useState<string | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const [updateRepo, setUpdateRepo] = useState<string>(
    config.update?.repository || 'is-qian/airoom',
  );
  const [updateMirror, setUpdateMirror] = useState<string>(
    config.update?.mirror_prefix || '',
  );
  const [includePrereleases, setIncludePrereleases] = useState<boolean>(
    config.update?.include_prereleases ?? false,
  );
  const [updateInfo, setUpdateInfo] = useState<AppUpdateInfo | null>(null);
  const [updateCheck, setUpdateCheck] = useState<UpdateCheckResult | null>(null);
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [applyingUpdate, setApplyingUpdate] = useState(false);
  const [appliedUpdate, setAppliedUpdate] = useState<ApplyUpdateResult | null>(null);
  const [restarting, setRestarting] = useState(false);
  const [updateError, setUpdateError] = useState<string | null>(null);

  const host = useHostCapabilities();
  const selfUpdate = host?.features.selfUpdate ?? false;
  const remoteAccessAdmin = host?.features.remoteAccessAdmin ?? false;

  useEffect(() => {
    void hostCapabilities().then((caps) => {
      if (caps.features.selfUpdate && !getDemoScene()) void api
        .getUpdateInfo()
        .then((info) => {
          setUpdateInfo(info);
          if (!config.update?.repository && info.repository) {
            setUpdateRepo(info.repository);
          }
        })
        .catch(() => {});
      if (caps.features.remoteAccessAdmin) void api
        .getRemoteStatus()
        .then((st) => {
          setRemoteStatus(st);
          setRemoteEnabled(st.enabled);
          if (st.bind_addr) setRemoteBind(st.bind_addr);
          if (st.token) setRemoteTokenInput(st.token);
        })
        .catch(() => {});
    }, () => {});
  }, []);

  useEffect(() => {
    if (getDemoScene()) return;
    let active = true;
    const refresh = async () => {
      const result = await api.getFeishuStatuses().catch(() => []);
      if (active) setStatuses(result);
    };
    void refresh();
    const timer = window.setInterval(refresh, 5000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, []);

  useEffect(() => {
    const wsId = feishu.default_workspace_id;
    if (!wsId || feishuRoomsByWs[wsId] || getDemoScene()) return;
    let cancelled = false;
    void api
      .listRooms(wsId)
      .then((rooms) => {
        if (!cancelled) {
          setFeishuRoomsByWs((prev) => ({ ...prev, [wsId]: rooms }));
        }
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [feishu.default_workspace_id, feishuRoomsByWs]);

  const handleTestFeishu = async () => {
    setTest({ bot: feishu, pending: true });
    try {
      const st = await api.testFeishuConnection(feishu);
      const message = t.feishuTestOk(st.bot_name || st.bot_open_id || feishu.app_id);
      setTest((prev) => prev?.bot === feishu ? { bot: feishu, message } : prev);
    } catch (err) {
      setTest((prev) => prev?.bot === feishu ? { bot: feishu, error: String(err) } : prev);
    }
  };

  const handleCheckUpdates = async () => {
    setCheckingUpdates(true);
    setUpdateError(null);
    setAppliedUpdate(null);
    try {
      const res = await api.checkForUpdates({
        repository: updateRepo.trim() || 'is-qian/airoom',
        mirror_prefix: updateMirror.trim(),
        include_prereleases: includePrereleases,
      });
      setUpdateCheck(res);
      setUpdateRepo(res.repository);
    } catch (err) {
      setUpdateError(String(err));
    } finally {
      setCheckingUpdates(false);
    }
  };

  const handleApplyUpdate = async () => {
    setApplyingUpdate(true);
    setUpdateError(null);
    try {
      const res = await api.applyUpdate({
        repository: updateRepo.trim() || 'is-qian/airoom',
        mirror_prefix: updateMirror.trim(),
        include_prereleases: includePrereleases,
      });
      setAppliedUpdate(res);
    } catch (err) {
      setUpdateError(String(err));
    } finally {
      setApplyingUpdate(false);
    }
  };

  const handleRestartNow = async () => {
    setRestarting(true);
    setUpdateError(null);
    try {
      await api.restartApp();
      // Embedded desktop restarts the whole process; browsers and desktop
      // windows attached to a background daemon wait for the backend to come
      // back and reload.
      if (transport.kind === 'http') {
        for (let i = 0; i < 40; i++) {
          await new Promise((r) => setTimeout(r, 600));
          try {
            const resp = await fetch('/api/health', { cache: 'no-store' });
            if (resp.ok) {
              window.location.reload();
              return;
            }
          } catch {
            // Wait until restarted server comes back up
          }
        }
        window.location.reload();
      } else if (transport.kind === 'local') {
        // Wait past the backend's 180ms restart delay before polling; an
        // embedded desktop exits during this pause, while an attached window
        // reloads once the restarted daemon answers again.
        await new Promise((r) => setTimeout(r, 800));
        for (let i = 0; i < 40; i++) {
          try {
            await hostCapabilities(true);
            window.location.reload();
            return;
          } catch {
            await new Promise((r) => setTimeout(r, 600));
          }
        }
        setRestarting(false);
      }
    } catch (err) {
      setRestarting(false);
      setUpdateError(String(err));
    }
  };

  const copyText = (key: string, val: string) => {
    void navigator.clipboard?.writeText(val);
    setCopiedKey(key);
    setTimeout(() => setCopiedKey(null), 1500);
  };

  const applyRemoteConfig = async (
    nextEnabled: boolean,
    nextBind: string,
    nextToken: string,
    regenerate: boolean,
  ) => {
    setRemoteBusy(true);
    setRemoteError(null);
    try {
      const st = await api.configureRemoteAccess(
        nextEnabled,
        nextBind,
        nextToken || null,
        regenerate,
      );
      setRemoteStatus(st);
      setRemoteEnabled(st.enabled);
      setRemoteBind(st.bind_addr);
      setRemoteTokenInput(st.token);
    } catch (err) {
      setRemoteError(String(err));
    } finally {
      setRemoteBusy(false);
    }
  };

  const updateProvider = (idx: number, patch: Partial<ProviderConfig>) => {
    setProviders((prev) => prev.map((p, i) => (i === idx ? { ...p, ...patch } : p)));
  };

  const addCustomProvider = () => {
    setProviders((prev) => [
      ...prev,
      {
        id: `custom-${Date.now()}`,
        name: t.customProviderDefaultName,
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
    if (botError) return;
    setSaving(true);
    setRemoteError(null);
    try {
      let nextRemote = {
        enabled: remoteEnabled,
        bind_addr: remoteBind.trim() || '127.0.0.1:8765',
        token: remoteTokenInput.trim(),
      };
      if (remoteAccessAdmin) {
        const st = await api.configureRemoteAccess(
          nextRemote.enabled,
          nextRemote.bind_addr,
          nextRemote.token || null,
          false,
        );
        nextRemote = {
          enabled: st.enabled,
          bind_addr: st.bind_addr,
          token: st.token,
        };
      }
      await onSave({
        ...config,
        language,
        remote_access: nextRemote,
        update: {
          repository: updateRepo.trim() || 'is-qian/airoom',
          mirror_prefix: updateMirror.trim(),
          include_prereleases: includePrereleases,
        },
        feishu: bots[0],
        additional_feishu_bots: bots.slice(1),
        providers,
      });
      onClose();
    } catch (err) {
      const message = String(err);
      setRemoteError(message.includes('Feishu settings changed') ? t.feishuRoutesChanged : message);
    } finally {
      setSaving(false);
    }
  };

  if (manageSkills) {
    return <SkillManager lang={language} onClose={() => setManageSkills(false)}
      onChange={onSkillsChange} DirectoryPicker={RemoteDirModal} />;
  }

  return (
    <ModalShell title={t.settingsTitle} onClose={onClose}>
      <form onSubmit={(e) => void handleSave(e)} className="space-y-3 text-xs">
        <div className="p-3 rounded-xl bg-slate-950 border border-slate-800 space-y-1.5">
          <div className="flex items-center justify-between gap-3">
            <label className="font-semibold text-slate-200">{t.interfaceLangLabel}</label>
            <select
              value={language}
              onChange={(e) => setLanguage(normalizeLang(e.target.value))}
              className="bg-slate-900 border border-slate-700 rounded-lg px-2.5 py-1 text-slate-100 outline-none"
            >
              {SUPPORTED_LOCALES.map((loc) => (
                <option key={loc.code} value={loc.code}>
                  {loc.label}
                </option>
              ))}
            </select>
          </div>
          <p className="text-[11px] text-slate-400">{t.interfaceLangDesc}</p>
        </div>

        <button type="button" onClick={() => setManageSkills(true)}
          className="w-full flex items-center gap-2 p-3 rounded-xl bg-slate-950 border border-slate-800 hover:border-blue-500 text-slate-200 font-semibold cursor-pointer">
          <BookOpen className="size-4 text-blue-400" />
          {t.skillManager}
          <ChevronRight className="size-4 ml-auto text-slate-400" />
        </button>

        {remoteAccessAdmin ? (
          <div className="p-3 rounded-xl bg-slate-950 border border-slate-800 space-y-2.5">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-1.5 font-semibold text-slate-200">
                <Globe className="w-3.5 h-3.5 text-blue-400" />
                <span>{t.remoteAccessTitle}</span>
              </div>
              <label className="inline-flex items-center gap-1.5 cursor-pointer text-slate-200">
                <input
                  type="checkbox"
                  checked={remoteEnabled}
                  disabled={remoteBusy}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    setRemoteEnabled(checked);
                    void applyRemoteConfig(checked, remoteBind, remoteTokenInput, false);
                  }}
                />
                <span>{t.remoteAccessEnable}</span>
              </label>
            </div>

            <div className="grid grid-cols-2 gap-2">
              <div>
                <div className="flex items-center justify-between mb-1">
                  <label className="text-slate-300">{t.remoteBindLabel}</label>
                  <div className="flex items-center gap-1">
                    <button
                      type="button"
                      disabled={remoteBusy}
                      onClick={() => {
                        const port = remoteBind.includes(':')
                          ? remoteBind.split(':').pop() || '8765'
                          : '8765';
                        const nextBind = `127.0.0.1:${port}`;
                        setRemoteBind(nextBind);
                        if (remoteEnabled) {
                          void applyRemoteConfig(true, nextBind, remoteTokenInput, false);
                        }
                      }}
                      className={`px-1.5 py-0.5 rounded border text-[10px] cursor-pointer ${
                        remoteBind.startsWith('127.0.0.1:')
                          ? 'bg-blue-600/30 border-blue-500 text-blue-200'
                          : 'bg-slate-900 border-slate-700 text-slate-300 hover:text-white'
                      }`}
                    >
                      Local
                    </button>
                    <button
                      type="button"
                      disabled={remoteBusy}
                      onClick={() => {
                        const port = remoteBind.includes(':')
                          ? remoteBind.split(':').pop() || '8765'
                          : '8765';
                        const nextBind = `0.0.0.0:${port}`;
                        setRemoteBind(nextBind);
                        if (remoteEnabled) {
                          void applyRemoteConfig(true, nextBind, remoteTokenInput, false);
                        }
                      }}
                      className={`px-1.5 py-0.5 rounded border text-[10px] cursor-pointer ${
                        remoteBind.startsWith('0.0.0.0:')
                          ? 'bg-amber-500/25 border-amber-400 text-amber-200'
                          : 'bg-slate-900 border-slate-700 text-amber-300 hover:text-white'
                      }`}
                    >
                      LAN 0.0.0.0
                    </button>
                  </div>
                </div>
                <div className="flex items-center gap-1">
                  <input
                    value={remoteBind}
                    onChange={(e) => setRemoteBind(e.target.value)}
                    className="flex-1 min-w-0 bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 font-mono outline-none"
                  />
                  {remoteEnabled && remoteStatus?.bind_addr !== remoteBind.trim() && (
                    <button
                      type="button"
                      disabled={remoteBusy}
                      onClick={() =>
                        void applyRemoteConfig(true, remoteBind, remoteTokenInput, false)
                      }
                      className="px-2 py-1 rounded bg-blue-600 hover:bg-blue-500 text-white text-[10px] font-medium cursor-pointer shrink-0"
                    >
                      {t.submit}
                    </button>
                  )}
                </div>
              </div>

              <div>
                <div className="flex items-center justify-between mb-1">
                  <label className="text-slate-300">{t.remoteTokenLabel}</label>
                  <div className="flex items-center gap-1">
                    <button
                      type="button"
                      disabled={remoteBusy}
                      onClick={() => copyText('token', remoteTokenInput)}
                      className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-slate-900 border border-slate-700 text-[10px] text-slate-300 hover:text-white cursor-pointer"
                    >
                      {copiedKey === 'token' ? (
                        <Check className="w-2.5 h-2.5 text-emerald-400" />
                      ) : (
                        <Copy className="w-2.5 h-2.5" />
                      )}
                      <span>{t.remoteCopy}</span>
                    </button>
                    <button
                      type="button"
                      disabled={remoteBusy}
                      onClick={() =>
                        void applyRemoteConfig(remoteEnabled, remoteBind, '', true)
                      }
                      className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-slate-900 border border-slate-700 text-[10px] text-blue-300 hover:text-white cursor-pointer"
                    >
                      <RefreshCw className="w-2.5 h-2.5" />
                      <span>{t.remoteRegenerate}</span>
                    </button>
                  </div>
                </div>
                <input
                  value={remoteTokenInput}
                  onChange={(e) => setRemoteTokenInput(e.target.value)}
                  placeholder="Auto-generated when enabled"
                  className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 font-mono outline-none"
                />
              </div>
            </div>

            {remoteStatus?.running && remoteStatus.urls.length > 0 && (
              <div className="p-2 rounded-lg bg-emerald-950/30 border border-emerald-500/30 space-y-1">
                <div className="text-[11px] font-medium text-emerald-300">{t.remoteUrlsLabel}</div>
                <div className="flex flex-wrap gap-1.5">
                  {remoteStatus.urls.map((u) => (
                    <button
                      key={u}
                      type="button"
                      onClick={() => copyText(`url-${u}`, u)}
                      className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-slate-900 border border-slate-700 text-[11px] font-mono text-blue-300 hover:text-white cursor-pointer"
                    >
                      <span>{u}</span>
                      {copiedKey === `url-${u}` ? (
                        <Check className="w-3 h-3 text-emerald-400" />
                      ) : (
                        <Copy className="w-3 h-3" />
                      )}
                    </button>
                  ))}
                </div>
              </div>
            )}

            {remoteError && (
              <div className="text-[11px] text-rose-300 bg-rose-950/50 border border-rose-500/30 rounded px-2 py-1">
                {remoteError}
              </div>
            )}

            <p className="text-[11px] text-slate-400">{t.remoteSecurityNote}</p>
          </div>
        ) : client.accessToken ? (
          <div className="p-3 rounded-xl bg-slate-950 border border-slate-800 flex items-center justify-between">
            <span className="text-slate-300 flex items-center gap-1.5">
              <Globe className="w-3.5 h-3.5 text-blue-400" />
              {t.remoteAccessTitle}
            </span>
            <button
              type="button"
              onClick={() => {
                setRemoteToken('');
                window.location.reload();
              }}
              className="px-2.5 py-1 rounded-lg bg-slate-800 hover:bg-rose-600/70 text-slate-200 cursor-pointer"
            >
              {t.remoteSignOut}
            </button>
          </div>
        ) : null}

        {selfUpdate && <div className="p-3 rounded-xl bg-slate-950 border border-slate-800 space-y-2.5">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 font-semibold text-slate-200">
              <ArrowUpCircle className="w-3.5 h-3.5 text-emerald-400" />
              <span>{t.updateSectionTitle}</span>
            </div>
            <div className="flex items-center gap-1.5 font-mono text-[11px]">
              <span className="text-slate-400">{t.updateCurrentVersion}:</span>
              <span className="px-2 py-0.5 rounded bg-slate-900 border border-slate-700 text-emerald-300 font-semibold">
                v{updateInfo?.current_version ?? '1.0.0'}
              </span>
              {updateInfo && (
                <span className="px-1.5 py-0.5 rounded bg-slate-900 border border-slate-800 text-slate-400 text-[10px]">
                  {updateInfo.binary_kind} · {updateInfo.target_platform}
                </span>
              )}
            </div>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
            <div>
              <label className="block text-slate-300 mb-1">{t.updateRepoLabel}</label>
              <input
                value={updateRepo}
                onChange={(e) => setUpdateRepo(e.target.value)}
                placeholder={t.updateRepoPlaceholder}
                className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 font-mono outline-none"
              />
            </div>
            <div>
              <label className="block text-slate-300 mb-1">{t.updateMirrorLabel}</label>
              <input
                value={updateMirror}
                onChange={(e) => setUpdateMirror(e.target.value)}
                placeholder={t.updateMirrorPlaceholder}
                className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 font-mono outline-none"
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-2 pt-0.5">
            <label className="inline-flex items-center gap-1.5 text-slate-300 cursor-pointer">
              <input
                type="checkbox"
                checked={includePrereleases}
                onChange={(e) => setIncludePrereleases(e.target.checked)}
              />
              <span>{t.updateIncludePrereleases}</span>
            </label>
            <button
              type="button"
              disabled={checkingUpdates || applyingUpdate || restarting}
              onClick={() => void handleCheckUpdates()}
              className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg bg-slate-900 hover:bg-slate-800 border border-slate-700 text-slate-200 disabled:opacity-50 cursor-pointer"
            >
              <RefreshCw className={`w-3 h-3 ${checkingUpdates ? 'animate-spin' : ''}`} />
              <span>{checkingUpdates ? t.updateCheckingBtn : t.updateCheckBtn}</span>
            </button>
          </div>

          {updateError && (
            <div className="text-[11px] text-rose-300 bg-rose-950/50 border border-rose-500/30 rounded px-2.5 py-1.5 break-words">
              {updateError}
            </div>
          )}

          {updateCheck && !appliedUpdate && (
            <div className="p-2.5 rounded-lg bg-slate-900/90 border border-slate-800 space-y-2">
              {!updateCheck.latest_tag ? (
                <div className="text-[11px] text-slate-300">{t.updateNoReleases}</div>
              ) : !updateCheck.has_update ? (
                <>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[11px] text-emerald-300 flex items-center gap-1.5">
                      <Check className="w-3.5 h-3.5" />
                      {t.updateUpToDate(updateCheck.current_version)}
                    </span>
                    {updateCheck.release_url && (
                      <a
                        href={updateCheck.release_url}
                        target="_blank"
                        rel="noreferrer"
                        className="inline-flex items-center gap-1 text-[11px] text-blue-300 hover:underline"
                      >
                        <span>{t.updateOpenReleaseBtn}</span>
                        <ExternalLink className="w-3 h-3" />
                      </a>
                    )}
                  </div>
                  {updateCheck.release_notes && (
                    <div className="space-y-1">
                      <div className="text-[10px] font-semibold uppercase tracking-wide text-slate-400">
                        {t.updateReleaseNotesTitle} ({updateCheck.latest_tag})
                      </div>
                      <pre className="max-h-44 overflow-y-auto whitespace-pre-wrap text-[11px] leading-relaxed text-slate-300 bg-slate-950/80 border border-slate-800 rounded p-2.5 font-sans">
                        {updateCheck.release_notes}
                      </pre>
                    </div>
                  )}
                </>
              ) : (
                <>
                  <div className="flex items-center justify-between gap-2 flex-wrap">
                    <div className="text-[11px] font-semibold text-amber-300">
                      {t.updateAvailable(updateCheck.latest_tag)}
                      {updateCheck.asset_size
                        ? ` · ${(updateCheck.asset_size / (1024 * 1024)).toFixed(1)} MB`
                        : ''}
                    </div>
                    {updateCheck.sha256 && (
                      <span className="text-[10px] px-1.5 py-0.5 rounded bg-emerald-950/60 border border-emerald-500/30 text-emerald-300 font-mono">
                        SHA256
                      </span>
                    )}
                  </div>
                  {updateCheck.release_notes && (
                    <div className="space-y-1">
                      <div className="text-[10px] font-semibold uppercase tracking-wide text-slate-400">
                        {t.updateReleaseNotesTitle}
                      </div>
                      <pre className="max-h-48 overflow-y-auto whitespace-pre-wrap text-[11px] leading-relaxed text-slate-200 bg-slate-950/80 border border-slate-800 rounded p-2.5 font-sans">
                        {updateCheck.release_notes}
                      </pre>
                    </div>
                  )}
                  {!updateCheck.can_self_replace && (
                    <div className="text-[11px] text-amber-300">{t.updateReadOnlyHint}</div>
                  )}
                  <div className="flex items-center justify-end gap-2">
                    {updateCheck.release_url && (
                      <a
                        href={updateCheck.release_url}
                        target="_blank"
                        rel="noreferrer"
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg bg-slate-800 hover:bg-slate-700 text-slate-200 text-[11px]"
                      >
                        <span>{t.updateOpenReleaseBtn}</span>
                        <ExternalLink className="w-3 h-3" />
                      </a>
                    )}
                    {updateCheck.download_url && updateCheck.can_self_replace && (
                      <button
                        type="button"
                        disabled={applyingUpdate}
                        onClick={() => void handleApplyUpdate()}
                        className="inline-flex items-center gap-1.5 px-3 py-1 rounded-lg bg-emerald-600 hover:bg-emerald-500 text-white font-medium disabled:opacity-50 cursor-pointer"
                      >
                        <Download className="w-3.5 h-3.5" />
                        <span>{applyingUpdate ? t.updatingBtn : t.updateNowBtn}</span>
                      </button>
                    )}
                  </div>
                </>
              )}
            </div>
          )}

          {appliedUpdate && appliedUpdate.updated && (
            <div className="p-2.5 rounded-lg bg-emerald-950/40 border border-emerald-500/40 space-y-2">
              <div className="flex items-center justify-between gap-2 flex-wrap">
                <span className="text-[11px] text-emerald-200 font-medium">
                  {restarting
                    ? t.updateRestartingNote
                    : t.updateInstalledRestart(appliedUpdate.installed_version)}
                </span>
                {appliedUpdate.sha256_verified && (
                  <span className="text-[10px] px-1.5 py-0.5 rounded bg-emerald-900/70 text-emerald-200">
                    {t.updateVerifiedSha256}
                  </span>
                )}
              </div>
              {appliedUpdate.needs_restart && (
                <div className="flex justify-end">
                  <button
                    type="button"
                    disabled={restarting}
                    onClick={() => void handleRestartNow()}
                    className="inline-flex items-center gap-1.5 px-3 py-1 rounded-lg bg-emerald-600 hover:bg-emerald-500 text-white font-medium disabled:opacity-50 cursor-pointer"
                  >
                    <RefreshCw className={`w-3.5 h-3.5 ${restarting ? 'animate-spin' : ''}`} />
                    <span>{t.updateRestartNowBtn}</span>
                  </button>
                </div>
              )}
            </div>
          )}
        </div>}

        <details className="group/feishu px-3 rounded-xl bg-slate-950 border border-slate-800 hover:border-blue-500 open:pb-3 open:space-y-2.5">
          <summary className="flex items-center gap-2 -mx-3 p-3 group-open/feishu:pb-0 font-semibold text-slate-200 cursor-pointer [&::-webkit-details-marker]:hidden">
            <MessageSquare className="size-4 text-sky-400" />
            <span>{t.feishuSectionTitle}</span>
            <ChevronRight className="size-4 ml-auto text-slate-400 group-open/feishu:rotate-90" />
          </summary>
          <div className="flex flex-wrap items-center gap-2">
            <select
              aria-label={t.feishuSectionTitle}
              value={botIndex}
              onChange={(e) => selectBot(Number(e.target.value))}
              className="flex-1 basis-40 min-w-0 bg-slate-900 border border-slate-700 rounded-lg px-2 py-1.5 text-slate-100"
            >
              {bots.map((bot, i) => {
                const st = statusFor(bot);
                return (
                  <option key={i} value={i}>
                    {i + 1}. {st?.bot_name ? st.bot_name + ' · ' : ''}{bot.app_id || t.feishuNewBot} · {botState(bot, st)}
                  </option>
                );
              })}
            </select>
            <button
              type="button"
              disabled={ids.includes('')}
              onClick={() => {
                setBots([...bots, emptyFeishuBot()]);
                selectBot(bots.length);
              }}
              className="inline-flex items-center gap-1 rounded-lg bg-sky-600 px-2.5 py-1 text-white hover:bg-sky-500 disabled:opacity-40 cursor-pointer"
            >
              <Plus className="w-3.5 h-3.5" /> {t.feishuAddBot}
            </button>
            {confirmRemove ? (
              <>
                <button type="button" className="text-rose-300 cursor-pointer" onClick={removeBot}>
                  {t.deleteBtn}
                </button>
                <button type="button" onClick={() => setConfirmRemove(false)} className="text-slate-300 cursor-pointer">
                  {t.cancel}
                </button>
              </>
            ) : (
              <button
                type="button"
                onClick={() => setConfirmRemove(true)}
                className="inline-flex items-center gap-1 text-slate-400 hover:text-rose-300 cursor-pointer"
              >
                <Trash2 className="w-3.5 h-3.5" /> {t.feishuRemoveBot}
              </button>
            )}
          </div>
          {botError && <div role="alert" className="text-rose-300">{botError}</div>}
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 font-semibold text-slate-200">
              <span
                className={`ml-1 px-1.5 py-0.5 rounded text-[10px] border ${
                  feishuStatus?.connected
                    ? 'bg-emerald-500/15 text-emerald-300 border-emerald-500/30'
                    : 'bg-slate-800 text-slate-400 border-slate-700'
                }`}
              >
                {botState(feishu, feishuStatus)}
                {feishuStatus?.bot_name ? ` · ${feishuStatus.bot_name}` : ''}
              </span>
            </div>
            <label className="inline-flex items-center gap-1.5 cursor-pointer text-slate-200">
              <input
                type="checkbox"
                checked={feishu.enabled}
                onChange={(e) => setFeishu((prev) => ({ ...prev, enabled: e.target.checked }))}
              />
              <span>{t.feishuEnableToggle}</span>
            </label>
          </div>

          <div className="text-[11px] text-slate-400 leading-relaxed">{t.feishuQuickGuide}</div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
            <div>
              <label className="block text-slate-300 mb-1">{t.feishuModeLabel}</label>
              <select
                value={feishu.mode}
                onChange={(e) =>
                  setFeishu((prev) => ({
                    ...prev,
                    mode: e.target.value as 'websocket' | 'webhook',
                  }))
                }
                className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none"
              >
                <option value="websocket">{t.feishuModeWs}</option>
                <option value="webhook">{t.feishuModeWebhook}</option>
              </select>
            </div>
            <div>
              <label className="block text-slate-300 mb-1">{t.feishuDomainLabel}</label>
              <select
                value={feishu.domain}
                onChange={(e) => setFeishu((prev) => ({ ...prev, domain: e.target.value }))}
                className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none"
              >
                <option value="https://open.feishu.cn">飞书国内 (open.feishu.cn)</option>
                <option value="https://open.larksuite.com">Lark 国际 (open.larksuite.com)</option>
              </select>
            </div>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
            <div>
              <label className="block text-slate-300 mb-1">{t.feishuAppIdLabel}</label>
              <input
                value={feishu.app_id}
                readOnly={hasRoutes && !!savedBot?.app_id}
                onChange={(e) => setFeishu((prev) => ({ ...prev, app_id: e.target.value }))}
                placeholder="cli_xxxxxxxxxxxx"
                className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 font-mono outline-none read-only:text-slate-400"
              />
              {hasRoutes && (
                <p className="mt-1 text-[11px] text-slate-400">{t.feishuBoundIdHint}</p>
              )}
            </div>
            <div>
              <label className="block text-slate-300 mb-1">{t.feishuAppSecretLabel}</label>
              <input
                type="password"
                value={feishu.app_secret}
                onChange={(e) => setFeishu((prev) => ({ ...prev, app_secret: e.target.value }))}
                placeholder="••••••••••••"
                className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 font-mono outline-none"
              />
            </div>
          </div>

          {feishu.mode === 'webhook' && (
            <div className="space-y-1.5">
              <div>
                <label className="block text-slate-300 mb-1">
                  {t.feishuVerificationTokenLabel}
                </label>
                <input
                  type="password"
                  value={feishu.verification_token}
                  onChange={(e) =>
                    setFeishu((prev) => ({ ...prev, verification_token: e.target.value }))
                  }
                  className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 font-mono outline-none"
                />
              </div>
              <div className="text-[11px] font-mono text-slate-400">{t.feishuWebhookPathHint}</div>
            </div>
          )}

          <div>
            <label className="block text-slate-300 mb-1">{t.feishuDefaultRoomLabel}</label>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
              <select
                value={feishu.default_workspace_id ?? ''}
                onChange={(e) => {
                  const wsId = e.target.value || null;
                  setFeishu((prev) => ({
                    ...prev,
                    default_workspace_id: wsId,
                    default_room_id: null,
                  }));
                }}
                className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none"
              >
                <option value="">{t.feishuDefaultRoomAuto}</option>
                {workspaces.map((ws) => (
                  <option key={ws.id} value={ws.id}>
                    {ws.name}
                  </option>
                ))}
              </select>
              <select
                disabled={!feishu.default_workspace_id}
                value={feishu.default_room_id ?? ''}
                onChange={(e) =>
                  setFeishu((prev) => ({
                    ...prev,
                    default_room_id: e.target.value || null,
                  }))
                }
                className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none disabled:opacity-50"
              >
                <option value="">{t.feishuDefaultRoomAuto}</option>
                {(feishu.default_workspace_id
                  ? (feishuRoomsByWs[feishu.default_workspace_id] ?? [])
                  : []
                ).map((rm) => (
                  <option key={rm.id} value={rm.id}>
                    {rm.name}
                    {rm.worktree_branch ? ` [${rm.worktree_branch}]` : ''}
                  </option>
                ))}
              </select>
            </div>
          </div>

          {defaultChanged && !!feishuStatus?.temporary_bindings?.length && (
            <p className="text-amber-300">{t.feishuDefaultChange}</p>
          )}
          <fieldset className="space-y-1.5 text-slate-300">
            <legend className="font-semibold mb-1">{t.feishuSyncTypes}</legend>
            {([
              ['forward_user_messages', t.feishuForwardUsers],
              ['forward_agent_replies', t.feishuForwardReplies],
              ['forward_progress', t.feishuForwardProgress],
              ['forward_errors', t.feishuForwardErrors],
              ['forward_approvals', t.feishuForwardApprovals],
            ] as const).map(([field, label]) => (
              <label key={field} className="flex items-center gap-1.5 cursor-pointer">
                <input
                  type="checkbox"
                  checked={feishu[field]}
                  onChange={(e) => setFeishu((prev) => ({ ...prev, [field]: e.target.checked }))}
                />
                {label}
              </label>
            ))}
          </fieldset>
          <label className="flex items-center gap-1.5 cursor-pointer text-slate-300">
            <input
              type="checkbox"
              checked={feishu.auto_reply_group_mentions_only}
              onChange={(e) => setFeishu((prev) => ({
                ...prev, auto_reply_group_mentions_only: e.target.checked,
              }))}
            />
            {t.feishuMentionsOnly}
          </label>

          <FeishuBindings
            key={feishu.app_id}
            t={t}
            bot={routesChanged && feishuStatus?.fixed_bindings
              ? { ...feishu, bindings: feishuStatus.fixed_bindings } : feishu}
            readOnly={routesChanged}
            temporary={feishuStatus?.temporary_bindings ?? []}
            workspaces={workspaces}
            knownRooms={feishuRoomsByWs}
            onChange={(changes) => setFeishu((prev) => ({ ...prev, ...changes }))}
          />

          <div className="flex items-center justify-between gap-2">
            <button
              type="button"
              disabled={feishuTesting || !feishu.app_id.trim() || !feishu.app_secret.trim()}
              onClick={() => void handleTestFeishu()}
              className="inline-flex items-center gap-1.5 px-3 py-1 rounded-lg bg-sky-600 hover:bg-sky-500 disabled:opacity-40 text-white font-medium cursor-pointer"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${feishuTesting ? 'animate-spin' : ''}`} />
              <span>{feishuTesting ? t.feishuTestingBtn : t.feishuTestBtn}</span>
            </button>
            {feishuStatus?.last_event_at && (
              <span className="text-[10px] text-slate-500 font-mono truncate">
                last event: {feishuStatus.last_event_at}
              </span>
            )}
          </div>

          {feishuTestMsg && (
            <div className="px-2.5 py-1.5 rounded bg-emerald-950/50 border border-emerald-500/35 text-emerald-200 text-[11px]">
              {feishuTestMsg}
            </div>
          )}
          {(feishuError || feishuStatus?.last_error) && (
            <div className="px-2.5 py-1.5 rounded bg-rose-950/50 border border-rose-500/35 text-rose-200 text-[11px] break-all">
              {feishuError || feishuStatus?.last_error}
            </div>
          )}
        </details>

        <div className="space-y-2.5 max-h-80 overflow-y-auto pr-1">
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
                    ? t.providerMock
                    : p.kind === 'codex_cli'
                      ? t.providerCodex
                      : p.kind === 'claude_cli'
                        ? t.providerClaude
                        : p.kind === 'agy_cli'
                          ? t.providerAgy
                          : t.providerOpenAi}
                </span>
              </div>
              {p.kind !== 'mock' && (
                <div className="grid grid-cols-2 gap-2">
                  <div>
                    <label className="block text-slate-300 mb-1">
                      {p.kind === 'open_ai_compatible' ? 'Base URL' : t.providerCmdLabel}
                    </label>
                    <input
                      value={p.base_url}
                      onChange={(e) => updateProvider(idx, { base_url: e.target.value })}
                      placeholder={p.kind === 'open_ai_compatible' ? undefined : p.kind.replace('_cli', '')}
                      className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none font-mono"
                    />
                  </div>
                  <ModelInput
                    t={t}
                    label={t.providerDefaultModel}
                    provider={p}
                    savedProvider={config.providers.find((saved) => saved.id === p.id)}
                    value={p.default_model}
                    onChange={(default_model) => updateProvider(idx, { default_model })}
                    className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none"
                  />
                </div>
              )}
              {(p.kind === 'codex_cli' || p.kind === 'claude_cli' || p.kind === 'agy_cli') && (
                <div>
                  <label className="block text-slate-300 mb-0.5">
                    {t.providerDefaultArgs(
                      p.kind === 'claude_cli'
                        ? '~/.claude/'
                        : p.kind === 'agy_cli'
                          ? '~/.gemini/antigravity-cli/'
                          : '~/.codex/',
                    )}
                  </label>
                  <input
                    value={p.cli_args}
                    onChange={(e) => updateProvider(idx, { cli_args: e.target.value })}
                    className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-slate-200 outline-none font-mono"
                  />
                </div>
              )}
              {p.kind === 'open_ai_compatible' && (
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
              )}
            </div>
          ))}
        </div>

        {(botError || remoteError) && (
          <div role="alert" className="text-rose-300 break-words">{botError || remoteError}</div>
        )}
        <div className="flex items-center justify-between pt-2">
          <button
            type="button"
            onClick={addCustomProvider}
            className="inline-flex items-center gap-1 px-3 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-slate-200 cursor-pointer"
          >
            <Plus className="w-3.5 h-3.5" />
            <span>{t.addProviderBtn}</span>
          </button>
          <div className="flex gap-2">
            <button
              type="button"
              onClick={onClose}
              className="px-3 py-1.5 rounded-lg bg-slate-800 text-slate-300 cursor-pointer"
            >
              {t.cancel}
            </button>
            <button
              type="submit"
              disabled={saving || !!botError}
              className="px-4 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white font-medium cursor-pointer disabled:opacity-40"
            >
              {saving ? t.saving : t.saveSettingsBtn}
            </button>
          </div>
        </div>
      </form>
    </ModalShell>
  );
};

export const ModalShell: React.FC<{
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

export const RemoteDirModal: React.FC<{
  lang: Lang;
  title?: string;
  selectLabel?: string;
  includeHidden?: boolean;
  onClose: () => void;
  onSelectPath: (path: string) => Promise<void>;
}> = ({ lang, title, selectLabel, includeHidden, onClose, onSelectPath }) => {
  const t = getT(lang);
  const [pathInput, setPathInput] = useState('');
  const [parentPath, setParentPath] = useState<string | null>(null);
  const [dirs, setDirs] = useState<string[]>([]);
  const [loading, setLoading] = useState(true);
  const [opening, setOpening] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const browse = async (target?: string) => {
    setLoading(true);
    setError(null);
    try {
      const res = await api.browseRemoteDirs(target, includeHidden);
      setPathInput(res.path);
      setParentPath(res.parent);
      setDirs(res.dirs);
    } catch (err) {
      setError(String(err));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void browse();
  }, []);

  const handleOpen = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!pathInput.trim()) return;
    setOpening(true);
    setError(null);
    try {
      await onSelectPath(pathInput.trim());
      onClose();
    } catch (err) {
      setError(String(err));
    } finally {
      setOpening(false);
    }
  };

  return (
    <ModalShell title={title ?? t.remoteDirTitle} onClose={onClose}>
      <form onSubmit={(e) => void handleOpen(e)} className="space-y-3 text-xs">
        <div>
          <label className="block text-slate-300 mb-1">{t.remoteDirPathLabel}</label>
          <div className="flex gap-1.5">
            <input
              value={pathInput}
              onChange={(e) => setPathInput(e.target.value)}
              className="flex-1 bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-slate-100 font-mono outline-none"
            />
            {parentPath && (
              <button
                type="button"
                onClick={() => void browse(parentPath)}
                className="px-2.5 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-slate-200 cursor-pointer"
              >
                {t.remoteDirParent}
              </button>
            )}
          </div>
        </div>

        <div className="h-52 overflow-y-auto rounded-xl bg-slate-950 border border-slate-800 p-1.5 space-y-0.5">
          {loading ? (
            <div className="text-slate-400 text-center py-8">{t.searching}</div>
          ) : (
            dirs.map((d) => {
              const joined = pathInput.endsWith('/') ? `${pathInput}${d}` : `${pathInput}/${d}`;
              return (
                <button
                  key={d}
                  type="button"
                  onClick={() => void browse(joined)}
                  className="w-full flex items-center gap-2 px-2.5 py-1.5 rounded-lg text-left text-slate-200 hover:bg-slate-800 cursor-pointer"
                >
                  <Folder className="w-3.5 h-3.5 text-blue-400 shrink-0" />
                  <span className="truncate font-mono">{d}</span>
                </button>
              );
            })
          )}
        </div>

        {error && (
          <div className="text-rose-300 bg-rose-950/50 border border-rose-500/30 rounded-lg px-2.5 py-1.5">
            {error}
          </div>
        )}

        <div className="flex justify-end gap-2 pt-1">
          <button
            type="button"
            onClick={onClose}
            className="px-3 py-1.5 rounded-lg bg-slate-800 text-slate-300 cursor-pointer"
          >
            {t.cancel}
          </button>
          <button
            type="submit"
            disabled={opening || !pathInput.trim()}
            className="px-4 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white font-medium cursor-pointer"
          >
            {opening ? t.saving : selectLabel ?? t.remoteDirOpenBtn}
          </button>
        </div>
      </form>
    </ModalShell>
  );
};
