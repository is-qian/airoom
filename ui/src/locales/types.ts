export interface TranslationMessages {
  appTitle: string;
  toggleLangTooltip: string;
  desktopOnlyTitle: string;
  desktopOnlyPrefix: string;
  desktopOnlyMid: string;
  desktopOnlySuffix: string;
  you: string;
  cancel: string;
  save: string;
  saving: string;
  send: string;
  submit: string;
  copy: string;
  copied: string;
  delete: string;

  // WorkspaceRail
  cycleColor: string;
  removeWorkspace: string;
  addWorkspace: string;
  openSettings: string;

  // Sidebar
  noWorkspace: string;
  searchPlaceholder: string;
  searchAllProjects: string;
  searching: string;
  hitsCount: (n: number) => string;
  noSearchResults: string;
  groupChannels: (n: number) => string;
  createGroup: string;
  pendingApprovalsTitle: (n: number) => string;
  aiAgentsDm: (n: number) => string;
  addAgent: string;
  statusThinking: string;
  statusWaitingApproval: string;
  configureAgent: string;

  // ChatArea
  selectOrCreateRoom: string;
  aiCount: (n: number) => string;
  dmTag: string;
  pausedBadge: string;
  routingPolicyTitle: string;
  routingAuto: (n: number) => string;
  routingMentions: string;
  routingRoundRobin: string;
  resumeAi: string;
  pauseSupervision: string;
  manageMembersTitle: string;
  membersBtn: string;
  deleteGroupTitle: string;
  pendingBanner: (n: number) => string;
  emptyMessagesPrefix: string;
  emptyMessagesMention: string;
  emptyMessagesSuffix: string;
  clickToDm: (name: string) => string;
  thinkingPlaceholder: string;
  mentionPickerTitle: string;
  groupPlaceholder: string;
  dmPlaceholder: (name: string) => string;
  customChoicePlaceholder: string;
  approvalTitle: string;
  approveBtn: string;
  rejectBtn: string;
  toolArgsLabel: string;
  toolCallsSummaryTitle: (count: number) => string;
  attachImageTooltip: string;
  removeImage: string;
  closePreview: string;
  dropImagesHint: string;
  imageTooLarge: (name: string) => string;

  // Usage & Inspector
  clickToInspectDm: (name: string) => string;
  inspectorTitle: (name: string) => string;
  inspectorTabTrace: string;
  inspectorTabContext: string;
  inspectorContextUsed: string;
  inspectorTokensConsumed: string;
  inspectorDuration: string;
  inspectorTurnsTitle: string;
  inspectorNoTraces: string;
  inspectorExactBadge: string;
  inspectorEstimatedBadge: string;
  inspectorCachedLabel: (tokens: string) => string;
  inspectorInputLabel: string;
  inspectorOutputLabel: string;
  inspectorCliCommandLabel: string;
  inspectorStderrLabel: string;
  inspectorRefresh: string;
  inspectorEstimatedHint: string;

  // Remote Web Access
  remoteAccessTitle: string;
  remoteAccessEnable: string;
  remoteBindLabel: string;
  remoteTokenLabel: string;
  remoteRegenerate: string;
  remoteCopy: string;
  remoteUrlsLabel: string;
  remoteSecurityNote: string;
  remoteLoginTitle: string;
  remoteLoginDesc: string;
  remoteLoginPlaceholder: string;
  remoteLoginSubmit: string;
  remoteLoginInvalid: string;
  remoteDirTitle: string;
  remoteDirPathLabel: string;
  remoteDirOpenBtn: string;
  remoteDirParent: string;
  remoteSignOut: string;

  // RightPanel & Resizable Layout
  serialWorkbench: string;
  serialTool: string;
  projectDirectory: string;
  projectLoading: string;
  projectEmpty: string;
  refreshProjectTree: string;
  rescanPorts: string;
  collapseRightPanel: string;
  expandRightPanel: string;
  resizeSidebar: string;
  resizeRightPanel: string;
  resizeComposer: string;
  selectPort: string;
  disconnectPort: (port: string) => string;
  connectPort: string;
  rstTitle: string;
  serialMonitor: string;
  serialReady: string;
  serialDisconnected: string;
  serialEmptyHint: string;
  serialSendPlaceholder: string;
  memberPermissionsTitle: string;
  permFs: string;
  permShell: string;
  permSerial: string;
  permApproval: string;

  // Modals
  defaultAgentRole: string;
  defaultAgentPrompt: string;
  editAgentTitle: (name: string) => string;
  addAgentTitle: string;
  nameLabel: string;
  namePlaceholder: string;
  avatarCustomLabel: string;
  colorCustomLabel: string;
  avatarPickerTitle: string;
  avatarPickerHint: string;
  colorPickerTitle: string;
  roleLabel: string;
  rolePlaceholder: string;
  modelProviderLabel: string;
  modelNameLabel: string;
  modelPlaceholderDefault: string;
  modelPlaceholderClaude: string;
  modelPlaceholderOther: string;
  cliParamsTitle: (cli: string, dir: string) => string;
  presetFullAccess: string;
  presetWorkspaceWrite: string;
  presetReadOnly: string;
  cliArgsPlaceholderAgy: string;
  cliArgsPlaceholderClaude: string;
  cliArgsPlaceholderCodex: string;
  protocolLabel: string;
  agyDirFlag: string;
  systemPromptLabel: string;
  permissionsLabel: string;
  permissionsCliNote: string;
  permReadWriteFs: string;
  permExecShell: string;
  permOperateSerial: string;
  permRequireWriteApproval: string;
  deleteMember: string;
  defaultGroupTopic: string;
  editGroupTitle: (name: string) => string;
  createGroupTitle: string;
  groupNameLabel: string;
  groupNamePlaceholder: string;
  groupTopicLabel: string;
  groupTopicPlaceholder: string;
  turnStrategyLabel: string;
  optAutoRespond: string;
  optMentionsOnly: string;
  optRoundRobin: string;
  maxTurnsLabel: string;
  selectMembersLabel: string;
  saveGroupBtn: string;
  createGroupBtn: string;
  settingsTitle: string;
  interfaceLangLabel: string;
  interfaceLangDesc: string;
  providerMock: string;
  providerCodex: string;
  providerClaude: string;
  providerAgy: string;
  providerOpenAi: string;
  providerCmdLabel: string;
  providerDefaultModel: string;
  providerDefaultArgs: (dir: string) => string;
  addProviderBtn: string;
  customProviderDefaultName: string;
  saveSettingsBtn: string;
}

export interface LocaleDefinition {
  /** Canonical BCP-47 code saved into GlobalConfig.language, e.g. "en", "zh-CN". */
  code: string;
  /** Display name rendered in the Settings language selector. */
  label: string;
  /** Compact 2-char badge shown on the left workspace rail button. */
  shortLabel: string;
  /** Case-insensitive prefixes matched when normalizing user config values. */
  prefixes: string[];
  messages: TranslationMessages;
}
