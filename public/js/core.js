// Shared state, constants, and DOM handles for Forkline scripts.
const $ = (selector) => document.querySelector(selector);
const recentRepoStorageKey = "forkline-recent-repos";
const recoveryPolicyStorageKey = "forkline-recovery-policy";
const localeStorageKey = "forkline-locale";

const state = {
  data: null,
  filtered: [],
  selectedSha: "",
  editingCommitSha: "",
  selectedCommitShas: new Set(),
  commitSelectionAnchor: "",
  commitSelectionContext: "",
  expandedCommitShas: new Set(),
  commitSelectionLimit: 80,
  selectedTab: "details",
  inspectorContext: "commit",
  selectedRef: "",
  theme: "dark",
  locale: "zh-CN",
  desktopZoom: null,
  appUpdate: {
    status: "loading",
    currentVersion: "",
    latestVersion: "",
    url: "",
    installSupported: false,
    installMode: "",
    installing: false,
    installError: "",
    installState: "",
    installMessage: "",
    installStep: 0,
    installTotal: 6,
    downloadPercent: 0,
    lastResult: null,
  },
  selectedFile: "",
  workDiffScope: "unstaged",
  selectedCommitFile: "",
  selectedCommitFileSha: "",
  selectedSyncSha: "",
  selectedSyncFile: "",
  selectedCompareFile: "",
  compare: { base: "", head: "", data: null, loading: false, error: "" },
  fileHistory: { file: "", ref: "", data: null, loading: false, error: "" },
  fileBlame: { file: "", ref: "", data: null, loading: false, error: "" },
  activeDiff: null,
  workDiffFeedback: null,
  historyLimit: 120,
  historyHasMore: false,
  historyLoading: false,
  diffModalRenderLimit: 0,
  fileEditor: null,
  commitFileCompareMode: "connect",
  openDiffOnInit: false,
  branchStartSha: "",
  branchModalMode: "create",
  branchRenameOld: "",
  tagTargetSha: "",
  mainlineAction: "",
  mainlineCommitSha: "",
  contextCommitSha: "",
  contextBranch: null,
  contextFile: null,
  contextTag: null,
  contextRemote: null,
  contextReflogEntry: null,
  diffRequestId: 0,
  refRequestId: 0,
  historyRequestId: 0,
  compareRequestId: 0,
  fileHistoryRequestId: 0,
  fileBlameRequestId: 0,
  syncRequestId: 0,
  refreshingWorktree: false,
  worktreeSignature: "",
  commitDetails: new Map(),
  loadingCommitDetails: new Set(),
  stashDetails: new Map(),
  selectedStash: "",
  selectedTag: "",
  selectedRecoveryRef: "",
  recoveryUndo: null,
  recoveryRedo: null,
  selectedReflogSelector: "",
  recoveryFilter: { query: "", branch: "", action: "" },
  recoveryPolicy: { keepDays: "90", maxPerBranch: "50", autoPrune: false },
  recoveryPolicyRepoPath: "",
  reflog: { key: "", entries: null, loading: false, error: "", inline: false },
  reflogRequestId: 0,
  remoteCheck: null,
  authDiagnostics: { repoPath: "", remoteKey: "", data: null, loading: false, error: "", inline: false },
  authDiagnosticsRequestId: 0,
  historyPlan: null,
  historyQueue: { items: [], loading: false, preview: null, error: "" },
  historyQueuePreviewTimer: 0,
  selectedChanges: new Set(),
  selectedDiffLines: new Set(),
  lastChangeSelection: null,
  lastDiffLineKey: "",
  branchFilter: "",
  worktreeFilter: "",
  worktreeRenderLimits: { unstaged: 800, staged: 800 },
  commitSearchRenderTimer: 0,
  cloneTargetAuto: false,
  cloneOperationPending: false,
  commandPaletteIndex: 0,
  folderBrowse: null,
  folderBrowseRequestId: 0,
  openRepoRequestId: 0,
  stateRequestId: 0,
  repoHydrating: false,
  repoDetailRequestId: 0,
  repoDetailLoads: {},
  activeCheckoutCancel: null,
  loadingSkeletonTimers: {},
};

function blockingModalElements() {
  return [
    els.commandPalette,
    els.folderModal,
    els.checkoutModal,
    els.cloneModal,
    els.initModal,
    els.patchModal,
    els.branchModal,
    els.tagModal,
    els.mainlineModal,
    els.diffModal,
  ].filter(Boolean);
}

function closeOpenContextMenus() {
  const closers = [
    typeof hideCommitContextMenu === "function" ? hideCommitContextMenu : null,
    typeof hideBranchContextMenu === "function" ? hideBranchContextMenu : null,
    typeof hideFileContextMenu === "function" ? hideFileContextMenu : null,
    typeof hideFileEditorContextMenu === "function" ? hideFileEditorContextMenu : null,
    typeof hideTagContextMenu === "function" ? hideTagContextMenu : null,
    typeof hideRemoteContextMenu === "function" ? hideRemoteContextMenu : null,
    typeof hideReflogContextMenu === "function" ? hideReflogContextMenu : null,
  ];
  closers.forEach((close) => {
    if (close) close();
  });
  for (const menu of [
    els.commitContextMenu,
    els.branchContextMenu,
    els.fileContextMenu,
    els.fileEditorContextMenu,
    els.tagContextMenu,
    els.remoteContextMenu,
    els.reflogContextMenu,
  ]) {
    if (!menu) continue;
    menu.classList?.remove?.("show");
    menu.setAttribute?.("aria-hidden", "true");
  }
}

function syncModalBodyState() {
  if (typeof document === "undefined" || !document.body?.classList) return;
  const hasBlockingOpen = blockingModalElements().some((modal) => modal.classList?.contains?.("show"));
  document.body.classList.toggle("modal-open", hasBlockingOpen);
}

function closeBlockingModals(exceptModal = null) {
  if (typeof closeRepoSwitcher === "function") closeRepoSwitcher();
  closeOpenContextMenus();
  if (
    state.cloneOperationPending
    && els.cloneModal?.classList?.contains?.("show")
    && exceptModal !== els.cloneModal
  ) {
    if (typeof toast === "function") toast(t("克隆操作仍在进行，请先等待完成或取消克隆。"));
    return false;
  }
  const modalClosers = [
    [els.commandPalette, () => {
      if (typeof closeCommandPaletteLazy === "function") closeCommandPaletteLazy();
      else if (typeof closeCommandPalette === "function") closeCommandPalette();
    }],
    [els.folderModal, () => {
      if (typeof closeFolderModalLazy === "function") closeFolderModalLazy();
      else if (typeof closeFolderModal === "function") closeFolderModal();
    }],
    [els.checkoutModal, () => {
      if (typeof state.activeCheckoutCancel === "function") state.activeCheckoutCancel();
    }],
    [els.cloneModal, () => {
      if (typeof closeCloneModal === "function") closeCloneModal();
    }],
    [els.initModal, () => {
      if (typeof closeInitModal === "function") closeInitModal();
    }],
    [els.patchModal, () => {
      if (typeof closePatchModal === "function") closePatchModal();
    }],
    [els.branchModal, () => {
      if (typeof closeBranchModal === "function") closeBranchModal();
    }],
    [els.tagModal, () => {
      if (typeof closeTagModal === "function") closeTagModal();
    }],
    [els.mainlineModal, () => {
      if (typeof closeMainlineModal === "function") closeMainlineModal();
    }],
    [els.diffModal, () => {
      if (typeof closeDiffModal === "function") closeDiffModal();
    }],
  ];
  for (const [modal, closer] of modalClosers) {
    if (!modal || modal === exceptModal || !modal.classList?.contains?.("show")) continue;
    closer();
    if (modal.classList?.contains?.("show")) {
      modal.classList.remove("show");
      modal.setAttribute?.("aria-hidden", "true");
    }
  }
  syncModalBodyState();
  return true;
}

function prepareExclusiveModal(targetModal = null) {
  return closeBlockingModals(targetModal);
}

function renderHistorySkeletonMarkup(rowCount = 12) {
  const count = Math.max(4, Math.min(24, Number(rowCount) || 12));
  const subjectWidths = [54, 68, 46, 62, 38, 72, 50, 64, 44, 58, 42, 66];
  const authorWidths = [48, 56, 44, 62, 52, 46, 58, 50, 60, 46, 54, 48];
  const timeWidths = [52, 46, 56, 44, 50, 48, 42, 54, 46, 52, 44, 48];
  const rows = [];
  for (let index = 0; index < count; index += 1) {
    const alt = index % 2 === 1 ? " row-alt" : "";
    const subjectW = subjectWidths[index % subjectWidths.length];
    const authorW = authorWidths[index % authorWidths.length];
    const timeW = timeWidths[index % timeWidths.length];
    const hasTag = index === 0 || index === 2 || index === 6;
    const tagW = index === 0 ? 74 : index === 2 ? 58 : 48;
    const railClass = index === 0 ? " is-first" : index === count - 1 ? " is-last" : "";
    rows.push(`
      <div class="commit-row skeleton-row${alt}" aria-hidden="true">
        <div class="graph-cell skeleton-graph-cell${railClass}">
          <span class="skeleton-graph-rail"></span>
          <span class="skeleton-graph-dot"></span>
        </div>
        <div class="message skeleton-cell">
          ${hasTag ? `<span class="skeleton-block skeleton-ref-tag" style="width:${tagW}px"></span>` : ""}
          <span class="skeleton-block skeleton-line" style="width:${subjectW}%"></span>
        </div>
        <div class="author skeleton-cell">
          <span class="skeleton-block skeleton-line" style="width:${authorW}px"></span>
        </div>
        <div class="time skeleton-cell">
          <span class="skeleton-block skeleton-line" style="width:${timeW}px"></span>
        </div>
        <div class="sha skeleton-cell skeleton-cell-end">
          <span class="skeleton-block skeleton-line" style="width:52px"></span>
        </div>
      </div>
    `);
  }
  return `<div class="commit-skeleton-list" role="status" aria-busy="true">${rows.join("")}</div>`;
}

function renderWorktreeSkeletonMarkup(scope = "unstaged", title = "", srMessage = "") {
  const heading = title || (scope === "staged" ? t("已暂存") : t("未暂存"));
  const srHtml = srMessage ? `<span class="sr-only">${escapeHtml(srMessage)}</span>` : "";
  const isUnstaged = scope !== "staged";
  const rowsHtml = isUnstaged
    ? `
      <div class="tree-group">
        <div class="tree-head skeleton-tree-head">
          <span class="skeleton-block skeleton-caret-box"></span>
          <div class="tree-folder-label">
            <span class="skeleton-block skeleton-folder-box"></span>
            <span class="skeleton-block skeleton-line" style="width:42%"></span>
            <span class="skeleton-block skeleton-count-box"></span>
          </div>
        </div>
        <div class="tree-children">
          <div class="file-row skeleton-row"><span class="skeleton-block skeleton-badge-box"></span><span class="skeleton-block skeleton-line" style="width:68%"></span><span></span></div>
          <div class="file-row skeleton-row"><span class="skeleton-block skeleton-badge-box"></span><span class="skeleton-block skeleton-line" style="width:54%"></span><span></span></div>
          <div class="file-row skeleton-row"><span class="skeleton-block skeleton-badge-box"></span><span class="skeleton-block skeleton-line" style="width:76%"></span><span></span></div>
        </div>
      </div>
      <div class="tree-group">
        <div class="tree-head skeleton-tree-head">
          <span class="skeleton-block skeleton-caret-box"></span>
          <div class="tree-folder-label">
            <span class="skeleton-block skeleton-folder-box"></span>
            <span class="skeleton-block skeleton-line" style="width:34%"></span>
            <span class="skeleton-block skeleton-count-box"></span>
          </div>
        </div>
        <div class="tree-children">
          <div class="file-row skeleton-row"><span class="skeleton-block skeleton-badge-box"></span><span class="skeleton-block skeleton-line" style="width:60%"></span><span></span></div>
        </div>
      </div>
    `
    : `
      <div class="file-row skeleton-row"><span class="skeleton-block skeleton-badge-box"></span><span class="skeleton-block skeleton-line" style="width:62%"></span><span></span></div>
      <div class="file-row skeleton-row"><span class="skeleton-block skeleton-badge-box"></span><span class="skeleton-block skeleton-line" style="width:48%"></span><span></span></div>
      <div class="file-row skeleton-row"><span class="skeleton-block skeleton-badge-box"></span><span class="skeleton-block skeleton-line" style="width:56%"></span><span></span></div>
    `;
  return `
    <section class="change-section change-section-skeleton" data-change-scope="${escapeAttr(scope)}" aria-busy="true">
      ${srHtml}
      <div class="change-section-title">
        <div class="change-section-label">
          <span>${escapeHtml(heading)}</span>
          <span class="skeleton-block skeleton-count-pill" aria-hidden="true"></span>
        </div>
      </div>
      <div class="file-tree skeleton-file-tree" aria-hidden="true">${rowsHtml}</div>
    </section>
  `;
}

function renderInspectorSkeletonMarkup(mode = "details") {
  if (mode === "list") {
    return `
      <div class="inspector-skeleton inspector-skeleton-list" aria-busy="true" aria-hidden="true">
        <div class="skeleton-card"><span class="skeleton-block skeleton-line" style="width:58%"></span><span class="skeleton-block skeleton-line" style="width:82%"></span></div>
        <div class="skeleton-card"><span class="skeleton-block skeleton-line" style="width:46%"></span><span class="skeleton-block skeleton-line" style="width:74%"></span></div>
        <div class="skeleton-card"><span class="skeleton-block skeleton-line" style="width:64%"></span><span class="skeleton-block skeleton-line" style="width:68%"></span></div>
      </div>
    `;
  }
  return `
    <div class="inspector-skeleton" aria-busy="true" aria-hidden="true">
      <div class="meta-grid detail-meta">
        <span class="skeleton-block skeleton-meta-label"></span><div class="meta-value"><span class="skeleton-block skeleton-line" style="width:72px"></span></div>
        <span class="skeleton-block skeleton-meta-label"></span><div class="meta-value"><span class="skeleton-block skeleton-line" style="width:92px"></span></div>
        <span class="skeleton-block skeleton-meta-label"></span><div class="meta-value"><span class="skeleton-block skeleton-line" style="width:64px"></span></div>
        <span class="skeleton-block skeleton-meta-label"></span><div class="meta-value"><span class="skeleton-block skeleton-line" style="width:128px"></span></div>
      </div>
      <div class="detail-section-head">
        <span class="skeleton-block skeleton-section-label"></span>
      </div>
      <div class="commit-message-card summary-only skeleton-message-card">
        <span class="skeleton-block skeleton-line" style="width:86%"></span>
        <span class="skeleton-block skeleton-line" style="width:62%"></span>
      </div>
      <div class="detail-section-head">
        <span class="skeleton-block skeleton-section-label"></span>
      </div>
      <div class="commit-tools commit-action-tools">
        <span class="skeleton-block skeleton-btn-box"></span>
        <span class="skeleton-block skeleton-btn-box"></span>
        <span class="skeleton-block skeleton-btn-box"></span>
        <span class="skeleton-block skeleton-btn-box"></span>
        <span class="skeleton-block skeleton-btn-box"></span>
        <span class="skeleton-block skeleton-btn-box"></span>
      </div>
    </div>
  `;
}

function showWorkspaceLoadingSkeleton(options = {}) {
  const showHistory = options.history !== false;
  const showWorktree = options.worktree !== false;
  const showInspector = options.inspector !== false;
  if (showHistory && els.commitGraph) {
    const visibleRows = Math.max(8, Math.floor((els.historyScroll?.clientHeight || rowH * 12) / rowH));
    els.commitGraph.classList.remove("virtualized");
    els.commitGraph.style.minHeight = `${visibleRows * rowH}px`;
    els.commitGraph.innerHTML = renderHistorySkeletonMarkup(visibleRows);
  }
  if (showWorktree && els.changeList && els.stagedChangeList) {
    const message = options.worktreeMessage || "";
    els.changeList.innerHTML = renderWorktreeSkeletonMarkup("unstaged", t("未暂存"), message);
    els.stagedChangeList.innerHTML = renderWorktreeSkeletonMarkup("staged", t("已暂存"), "");
  }
  if (showInspector && els.detailBody) {
    if (options.inspectorTitle && els.detailTitle) els.detailTitle.textContent = options.inspectorTitle;
    if (options.inspectorSub && els.detailSub) els.detailSub.textContent = options.inspectorSub;
    els.detailBody.innerHTML = renderInspectorSkeletonMarkup(options.inspectorMode || "details");
  }
}

function cancelWorkspaceLoadingSkeleton(key = "") {
  if (!state.loadingSkeletonTimers) return;
  if (key) {
    if (state.loadingSkeletonTimers[key]) {
      clearTimeout(state.loadingSkeletonTimers[key]);
      delete state.loadingSkeletonTimers[key];
    }
    return;
  }
  Object.keys(state.loadingSkeletonTimers).forEach((timerKey) => {
    clearTimeout(state.loadingSkeletonTimers[timerKey]);
    delete state.loadingSkeletonTimers[timerKey];
  });
}

function scheduleWorkspaceLoadingSkeleton(key, isStillPending, renderFn, delayMs = 120) {
  cancelWorkspaceLoadingSkeleton(key);
  if (typeof setTimeout !== "function") return;
  state.loadingSkeletonTimers[key] = setTimeout(() => {
    delete state.loadingSkeletonTimers[key];
    if (typeof isStillPending === "function" && !isStillPending()) return;
    renderFn();
  }, delayMs);
}

function repoPathSnapshot() {
  return state.data?.repo?.path || "";
}

function isCurrentRepoPath(repoPath) {
  return repoPathSnapshot() === repoPath;
}

function invalidateStateRefreshes() {
  state.stateRequestId = Number.isInteger(state.stateRequestId) ? state.stateRequestId + 1 : 1;
  return state.stateRequestId;
}

async function loadStateForRepoPath(repoPath, ref = state.selectedRef, historyLimit = 120) {
  const requestId = invalidateStateRefreshes();
  const data = await api(`/api/state?ref=${encodeURIComponent(ref)}&details=core${historyLimit > 120 ? `&limit=${historyLimit}` : ""}`);
  if (requestId !== state.stateRequestId || !isCurrentRepoPath(repoPath)) return null;
  state.repoDetailRequestId += 1;
  state.repoDetailLoads = {};
  return data;
}

async function renderSelectedCommitForRepoPath(repoPath) {
  if (!state.selectedSha || !isCurrentRepoPath(repoPath)) return;
  await loadCommit(state.selectedSha);
  if (!isCurrentRepoPath(repoPath)) return;
  renderInspector();
}

function mergeWorktreeState(data, options = {}) {
  if (!state.data || !data) return;
  state.data.workingFiles = data.workingFiles || [];
  state.data.worktreeSnapshot = data.worktreeSnapshot || "";
  state.data.repo = { ...(state.data.repo || {}), operation: data.operation || null };
  if (options.stashes) state.data.stashes = data.stashes || [];
}

function applyHistoryState(data = state.data) {
  const history = data?.history || {};
  const loaded = Array.isArray(data?.commits) ? data.commits.length : 0;
  state.historyLimit = Number.isInteger(history.limit) ? history.limit : Math.max(120, loaded);
  state.historyHasMore = Boolean(history.hasMore);
  state.historyLoading = false;
}

const graphWidth = 132;
const laneX = [18, 34, 50, 66, 82, 98, 114];
const rowH = 32;
const inspectorTabs = {
  commit: ["details", "files", "tags"],
  file: ["fileHistory", "fileBlame"],
  branch: ["branches", "sync", "compare"],
  more: ["worktrees", "submodules", "stashes", "recovery", "logs", "settings"],
};

function repositoryRefOptions(extraRefs = []) {
  const seen = new Set();
  const items = [];
  const add = (ref, label) => {
    const value = String(ref || "").trim();
    if (!value || seen.has(value)) return;
    seen.add(value);
    items.push({ ref: value, label });
  };
  add("HEAD", t("当前 HEAD"));
  add(state.data?.repo?.branch, t("当前分支"));
  (state.data?.branches || []).forEach((branch) => add(branch, t("本地分支")));
  (state.data?.remotes || []).forEach((branch) => add(branch, t("远端分支")));
  (state.data?.tags || []).forEach((tag) => add(tag.name, "Tag"));
  extraRefs.forEach((ref) => add(ref, t("当前输入")));
  return items;
}
const els = {
  appUpdateIndicator: $("#appUpdateIndicator"),
  gitActionStatus: $("#gitActionStatus"),
  repoSwitcher: $("#repoSwitcher"),
  repoSwitcherToggle: $("#repoSwitcherToggle"),
  repoSwitcherPopover: $("#repoSwitcherPopover"),
  repoName: $("#repoName"),
  repoPath: $("#repoPath"),
  sideRepoName: $("#sideRepoName"),
  sideRepoBranch: $("#sideRepoBranch"),
  repoInput: $("#repoInput"),
  recentRepoSelect: $("#recentRepoSelect"),
  clearRecentRepos: $("#clearRecentRepos"),
  browseRepo: $("#browseRepo"),
  cloneRepo: $("#cloneRepo"),
  initRepo: $("#initRepo"),
  openRepo: $("#openRepo"),
  openCommandPalette: $("#openCommandPalette"),
  moreInspectorSelect: $("#moreInspectorSelect"),
  searchInput: $("#searchInput"),
  searchCount: $("#searchCount"),
  clearSearch: $("#clearSearch"),
  branchList: $("#branchList"),
  branchFilterInput: $("#branchFilterInput"),
  branchFilterCount: $("#branchFilterCount"),
  clearBranchFilter: $("#clearBranchFilter"),
  newBranch: $("#newBranch"),
  remoteList: $("#remoteList"),
  worktreeFilterInput: $("#worktreeFilterInput"),
  worktreeFilterCount: $("#worktreeFilterCount"),
  clearWorktreeFilter: $("#clearWorktreeFilter"),
  branchStrip: $("#branchStrip"),
  historyScroll: $("#historyScroll"),
  commitGraph: $("#commitGraph"),
  changeList: $("#changeList"),
  stagedChangeList: $("#stagedChangeList"),
  stageAll: $("#stageAll"),
  stashChanges: $("#stashChanges"),
  discardAll: $("#discardAll"),
  commitForm: $("#commitForm"),
  commitSummary: $("#commitSummary"),
  commitBody: $("#commitBody"),
  amendToggle: $("#amendToggle"),
  commitPushToggle: $("#commitPushToggle"),
  commitSubmit: $("#commitSubmit"),
  commitTarget: $("#commitTarget"),
  draftNote: $("#draftNote"),
  workDiffTitle: $("#workDiffTitle"),
  workDiffPath: $("#workDiffPath"),
  workDiffView: $("#workDiffView"),
  editWorktreeFile: $("#editWorktreeFile"),
  maximizeDiff: $("#maximizeDiff"),
  refreshChanges: $("#refreshChanges"),
  refreshRepository: $("#refreshRepository"),
  diffModal: $("#diffModal"),
  diffModalTitle: $("#diffModalTitle"),
  diffModalPath: $("#diffModalPath"),
  diffModalBody: $("#diffModalBody"),
  closeDiffModal: $("#closeDiffModal"),
  commitContextMenu: $("#commitContextMenu"),
  branchContextMenu: $("#branchContextMenu"),
  fileContextMenu: $("#fileContextMenu"),
  fileEditorContextMenu: $("#fileEditorContextMenu"),
  tagContextMenu: $("#tagContextMenu"),
  remoteContextMenu: $("#remoteContextMenu"),
  reflogContextMenu: $("#reflogContextMenu"),
  detailNode: $("#detailNode"),
  detailTitle: $("#detailTitle"),
  detailSub: $("#detailSub"),
  detailBody: $("#detailBody"),
  inspector: $(".inspector"),
  inspectorTabs: $(".tabs"),
  checkoutModal: $("#checkoutModal"),
  checkoutModalText: $("#checkoutModalText"),
  folderModal: $("#folderModal"),
  folderClose: $("#folderClose"),
  folderPathInput: $("#folderPathInput"),
  folderGo: $("#folderGo"),
  folderRoots: $("#folderRoots"),
  folderList: $("#folderList"),
  folderParent: $("#folderParent"),
  folderOpen: $("#folderOpen"),
  folderCurrentPath: $("#folderCurrentPath"),
  cloneModal: $("#cloneModal"),
  cloneForm: $("#cloneForm"),
  cloneUrlInput: $("#cloneUrlInput"),
  cloneTargetInput: $("#cloneTargetInput"),
  cloneOpenToggle: $("#cloneOpenToggle"),
  cloneSubmit: $("#cloneSubmit"),
  cloneCancel: $("#cloneCancel"),
  initModal: $("#initModal"),
  initForm: $("#initForm"),
  initPathInput: $("#initPathInput"),
  initOpenToggle: $("#initOpenToggle"),
  initSubmit: $("#initSubmit"),
  initCancel: $("#initCancel"),
  patchModal: $("#patchModal"),
  patchForm: $("#patchForm"),
  patchTextInput: $("#patchTextInput"),
  patchStageToggle: $("#patchStageToggle"),
  patchSubmit: $("#patchSubmit"),
  patchCancel: $("#patchCancel"),
  commandPalette: $("#commandPalette"),
  commandInput: $("#commandInput"),
  commandList: $("#commandList"),
  commandClose: $("#commandClose"),
  branchModal: $("#branchModal"),
  branchForm: $("#branchForm"),
  branchNameInput: $("#branchNameInput"),
  branchModalTitle: $("#branchModalTitle"),
  branchStartText: $("#branchStartText"),
  branchCheckoutLabel: $("#branchCheckoutLabel"),
  branchCheckoutToggle: $("#branchCheckoutToggle"),
  branchSubmit: $("#branchSubmit"),
  branchCancel: $("#branchCancel"),
  tagModal: $("#tagModal"),
  tagForm: $("#tagForm"),
  tagNameInput: $("#tagNameInput"),
  tagAnnotatedToggle: $("#tagAnnotatedToggle"),
  tagMessageInput: $("#tagMessageInput"),
  tagStartText: $("#tagStartText"),
  tagSubmit: $("#tagSubmit"),
  tagCancel: $("#tagCancel"),
  mainlineModal: $("#mainlineModal"),
  mainlineForm: $("#mainlineForm"),
  mainlineOptions: $("#mainlineOptions"),
  mainlineModalTitle: $("#mainlineModalTitle"),
  mainlineStartText: $("#mainlineStartText"),
  mainlineSubmit: $("#mainlineSubmit"),
  mainlineCancel: $("#mainlineCancel"),
  fileEditorModal: $("#fileEditorModal"),
  fileEditorForm: $("#fileEditorForm"),
  fileEditorTitle: $("#fileEditorTitle"),
  fileEditorPath: $("#fileEditorPath"),
  fileEditorCompareMode: $("#fileEditorCompareMode"),
  fileEditorToggleSearch: $("#fileEditorToggleSearch"),
  fileEditorSearch: $("#fileEditorSearch"),
  fileEditorSearchInput: $("#fileEditorSearchInput"),
  fileEditorReplaceInput: $("#fileEditorReplaceInput"),
  fileEditorCaseSensitive: $("#fileEditorCaseSensitive"),
  fileEditorFindPrevious: $("#fileEditorFindPrevious"),
  fileEditorFindNext: $("#fileEditorFindNext"),
  fileEditorReplaceOne: $("#fileEditorReplaceOne"),
  fileEditorReplaceAll: $("#fileEditorReplaceAll"),
  fileEditorMatchStatus: $("#fileEditorMatchStatus"),
  fileEditorOldLabel: $("#fileEditorOldLabel"),
  fileEditorResultLabel: $("#fileEditorResultLabel"),
  fileEditorNewLabel: $("#fileEditorNewLabel"),
  fileEditorMerge: $("#fileEditorMerge"),
  fileEditorFallback: $("#fileEditorFallback"),
  fileEditorOldText: $("#fileEditorOldText"),
  fileEditorText: $("#fileEditorText"),
  fileEditorStatus: $("#fileEditorStatus"),
  fileEditorSave: $("#fileEditorSave"),
  fileEditorCancel: $("#fileEditorCancel"),
  fileEditorClose: $("#fileEditorClose"),
  fileEditorResizeHandle: $("#fileEditorResizeHandle"),
  toast: $("#toast"),
  toastMessage: $("#toastMessage"),
  toastClose: $("#toastClose"),
  undoRecovery: $("#undoRecovery"),
  redoRecovery: $("#redoRecovery"),
  themeToggle: $("#themeToggle"),
  graphModeLabel: $("#graphModeLabel"),
};

window.Forkline = {
  storageKeys: {
    recentRepo: recentRepoStorageKey,
    recoveryPolicy: recoveryPolicyStorageKey,
    locale: localeStorageKey,
  },
  constants: {
    graphWidth,
    laneX,
    rowH,
    inspectorTabs,
  },
  modals: {
    prepareExclusiveModal,
    closeBlockingModals,
    syncModalBodyState,
  },
  skeleton: {
    renderHistorySkeletonMarkup,
    renderWorktreeSkeletonMarkup,
    renderInspectorSkeletonMarkup,
    showWorkspaceLoadingSkeleton,
    scheduleWorkspaceLoadingSkeleton,
    cancelWorkspaceLoadingSkeleton,
  },
  state,
  els,
};

const DESKTOP_RECOVERY_DRAFT_SAVE_DELAY_MS = 600;
let lastDesktopRecoveryStateSignature = "";
let lastDesktopRecoveryDraftSignature = "";
let desktopRecoveryDraftReady = false;
let desktopRecoveryDraftSaveTimer = 0;
let pendingDesktopRecoveryFileDraft = null;

function desktopRecoveryCommitDraft() {
  const summary = String(els.commitSummary?.value || "");
  const body = String(els.commitBody?.value || "");
  const amend = Boolean(els.amendToggle?.checked);
  return summary.trim() || body.trim() || amend ? { summary, body, amend } : null;
}

function desktopRecoveryFileDraft() {
  const editor = state.fileEditor;
  const editorDirty = typeof fileEditorDirty === "function" && fileEditorDirty();
  const recoverySnapshotChanged = Boolean(editor?.recoverySnapshotChanged);
  if (
    editor
    && !editor.loading
    && editor.repoPath === repoPathSnapshot()
    && editor.file
    && (editorDirty || recoverySnapshotChanged)
  ) {
    const view = typeof captureFileEditorView === "function" ? captureFileEditorView(editor) : null;
    return {
      file: String(editor.file || ""),
      previousFile: String(editor.previousFile || ""),
      snapshot: String(editor.recoveryDraftSnapshot || editor.snapshot || ""),
      content: typeof fileEditorValue === "function" ? fileEditorValue() : String(els.fileEditorText?.value || ""),
      ...(view ? { view } : {}),
    };
  }
  return pendingDesktopRecoveryFileDraft;
}

function captureDesktopRecoveryDraft() {
  const repoPath = repoPathSnapshot();
  if (!repoPath || state.data?.repo?.isSample) return null;
  const commit = desktopRecoveryCommitDraft();
  const fileEditor = desktopRecoveryFileDraft();
  if (!commit && !fileEditor) return null;
  return {
    repoPath,
    ...(commit ? { commit } : {}),
    ...(fileEditor ? { fileEditor } : {}),
  };
}

async function saveDesktopRecoveryDraft() {
  const bridge = window.forklineDesktop;
  if (!desktopRecoveryDraftReady || typeof bridge?.saveRecoveryDraft !== "function") return;
  const draft = captureDesktopRecoveryDraft();
  const signature = JSON.stringify(draft);
  if (signature === lastDesktopRecoveryDraftSignature) return;
  try {
    const saved = await bridge.saveRecoveryDraft(draft);
    if (saved !== false) lastDesktopRecoveryDraftSignature = signature;
  } catch {}
}

function scheduleDesktopRecoveryDraftSave() {
  if (!desktopRecoveryDraftReady || desktopRecoveryDraftSaveTimer) return;
  if (typeof window.forklineDesktop?.saveRecoveryDraft !== "function") return;
  desktopRecoveryDraftSaveTimer = setTimeout(() => {
    desktopRecoveryDraftSaveTimer = 0;
    saveDesktopRecoveryDraft();
  }, DESKTOP_RECOVERY_DRAFT_SAVE_DELAY_MS);
}

async function restoreDesktopRecoveryDraft() {
  const bridge = window.forklineDesktop;
  if (typeof bridge?.readRecoveryDraft !== "function") {
    desktopRecoveryDraftReady = true;
    return false;
  }

  let draft = null;
  try {
    draft = await bridge.readRecoveryDraft();
  } catch {}
  if (!draft) {
    desktopRecoveryDraftReady = true;
    lastDesktopRecoveryDraftSignature = JSON.stringify(null);
    reportDesktopRecoveryState();
    return false;
  }
  if (String(draft.repoPath || "") !== repoPathSnapshot()) {
    toast(t("检测到其他仓库的页面恢复草稿，未自动应用到当前仓库。"));
    return false;
  }

  lastDesktopRecoveryDraftSignature = JSON.stringify(draft);
  let restored = false;
  if (draft.commit) {
    els.commitSummary.value = String(draft.commit.summary || "");
    els.commitBody.value = String(draft.commit.body || "");
    els.amendToggle.checked = Boolean(draft.commit.amend);
    updateAmendMode();
    restored = true;
  }

  pendingDesktopRecoveryFileDraft = draft.fileEditor || null;
  if (draft.fileEditor?.file) {
    try {
      const opened = await openFileEditorLazy(
        draft.fileEditor.file,
        draft.fileEditor.previousFile || "",
        { force: true, recoveryDraft: draft.fileEditor, restoreView: draft.fileEditor.view || null }
      );
      if (opened) {
        pendingDesktopRecoveryFileDraft = null;
        restored = true;
      }
    } catch (error) {
      toast(error.message);
    }
  }

  desktopRecoveryDraftReady = true;
  reportDesktopRecoveryState();
  if (restored) toast(t("已恢复页面停止前的未保存内容"));
  return restored;
}

function reportDesktopRecoveryState() {
  if (!desktopRecoveryDraftReady) return;
  scheduleDesktopRecoveryDraftSave();
  const bridge = window.forklineDesktop;
  if (typeof bridge?.reportRecoveryState !== "function") return;
  const editorDirty = Boolean(
    (typeof fileEditorDirty === "function" && fileEditorDirty())
    || state.fileEditor?.recoverySnapshotChanged
  );
  const value = {
    repoPath: repoPathSnapshot(),
    fileEditorDirty: editorDirty,
    fileEditorFile: editorDirty ? String(state.fileEditor?.file || pendingDesktopRecoveryFileDraft?.file || "") : "",
    commitDraftDirty: Boolean(desktopRecoveryCommitDraft()),
  };
  const signature = JSON.stringify(value);
  if (signature === lastDesktopRecoveryStateSignature) return;
  lastDesktopRecoveryStateSignature = signature;
  try {
    bridge.reportRecoveryState(value);
  } catch {}
}

