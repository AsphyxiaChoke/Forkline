// Inspector shell, commit details, files, file history, and blame panels.
function renderInspector() {
  renderInspectorTabs();
  if (state.selectedTab === "stashes") {
    renderInspectorPanelLazy("stashes");
    return;
  }
  if (state.selectedTab === "tags") {
    renderInspectorPanelLazy("tags");
    return;
  }
  if (state.selectedTab === "recovery") {
    renderInspectorPanelLazy("recovery");
    return;
  }
  if (state.selectedTab === "logs") {
    renderInspectorPanelLazy("logs");
    return;
  }
  if (state.selectedTab === "settings") {
    renderInspectorPanelLazy("settings");
    return;
  }
  if (state.selectedTab === "sync") {
    renderInspectorPanelLazy("sync");
    return;
  }
  if (state.selectedTab === "compare") {
    renderInspectorPanelLazy("compare");
    return;
  }
  if (["fileHistory", "fileBlame"].includes(state.selectedTab)) {
    renderInspectorPanelLazy("fileInsights");
    return;
  }
  if (["branches", "worktrees", "submodules"].includes(state.selectedTab)) {
    renderInspectorPanelLazy("workspaces");
    return;
  }
  if (typeof selectedCommitRecords === "function" && selectedCommitRecords().length > 1) {
    renderMultipleCommits();
    return;
  }
  const commit = commitRecordForSha(state.selectedSha);
  if (!commit) {
    els.detailTitle.textContent = t("没有提交");
    els.detailSub.textContent = t("当前列表为空");
    els.detailBody.innerHTML = "";
    return;
  }
  const detail = state.commitDetails.get(commit.sha) || { files: commit.files || [], diff: commit.diff || [] };
  const layoutCommit = typeof commitLayoutCache !== "undefined" && Array.isArray(commitLayoutCache) ? commitLayoutCache.find((item) => item.sha === commit.sha) : null;
  els.detailNode.style.borderColor = layoutCommit?.color || (typeof laneColor === "function" ? laneColor(commit.lane || 0) : "var(--teal)");
  els.detailTitle.textContent = commit.message;
  els.detailSub.textContent = `${commit.short} · ${commit.author} · ${commit.time}`;
  if (state.selectedTab === "files") renderFilesTab(commit, detail);
  else renderDetailsTab(commit, detail);
}

function commitRecordForSha(sha) {
  if (!sha) return null;
  const graphCommit = state.data?.commits.find((item) => item.sha === sha);
  if (graphCommit) return graphCommit;
  const loadedDetail = state.commitDetails.get(sha) || {};
  const historyCommit = state.fileHistory?.data?.commits?.find((item) => item.sha === sha);
  if (historyCommit) {
    return {
      ...historyCommit,
      ...loadedDetail,
      sha: historyCommit.sha,
      short: historyCommit.short || loadedDetail.short || String(historyCommit.sha || "").slice(0, 7),
      author: loadedDetail.author || historyCommit.author,
      time: loadedDetail.time || historyCommit.time,
      message: historyCommit.message || loadedDetail.summary || loadedDetail.message,
      parents: loadedDetail.parents || historyCommit.parents || [],
      refs: historyCommit.refs || t("文件历史"),
      color: historyCommit.color || (typeof laneColor === "function" ? laneColor(0) : "var(--teal)"),
    };
  }
  const blameLine = state.fileBlame?.data?.lines?.find((item) => item.sha === sha);
  if (!blameLine) return null;
  return {
    ...loadedDetail,
    sha: blameLine.sha,
    short: blameLine.short || loadedDetail.short || String(blameLine.sha || "").slice(0, 7),
    author: loadedDetail.author || blameLine.author || "unknown",
    time: loadedDetail.time || blameLine.time || "",
    message: blameLine.summary || loadedDetail.summary || loadedDetail.message || t("(无提交信息)"),
    refs: t("逐行追踪"),
    parents: loadedDetail.parents || [],
    files: [],
    diff: [],
    color: typeof laneColor === "function" ? laneColor(3) : "var(--blue)",
  };
}

function isGraphCommitLoaded(sha) {
  return Boolean(sha && state.data?.commits?.some((item) => item.sha === sha));
}

function renderDetailsTab(commit, detail) {
  const message = commitMessageParts(commit, detail);
  const isMergeCommit = (commit.parents || []).length > 1;
  const canFold = !isMergeCommit && (commit.parents || []).length === 1;
  const canDrop = !isMergeCommit;
  const remoteUrl = commitRemoteUrl(commit.sha);
  const isEditingMessage = !isMergeCommit && state.editingCommitSha === commit.sha;
  const historyPlanOpen = state.historyPlan?.sha === commit.sha;
  const historyQueueOpen = Boolean(
    state.historyQueue.items?.length || state.historyQueue.loading || state.historyQueue.preview || state.historyQueue.error
  );
  const messageSectionHtml = isEditingMessage
    ? tt`
      <form class="reword-form" data-reword-form data-sha="${escapeAttr(commit.sha)}">
        <label class="edit-field">
          <span>摘要</span>
          <input name="summary" autocomplete="off" value="${escapeAttr(message.summary)}" />
        </label>
        <label class="edit-field">
          <span>正文</span>
          <textarea name="body">${escapeHtml(message.body)}</textarea>
        </label>
        <div class="reword-actions">
          <span class="rewrite-note">${t("保存会重写此提交之后的历史 SHA")}</span>
          <div class="reword-action-buttons">
            <button class="mini-btn ghost-btn" type="button" data-reword-toggle="${escapeAttr(commit.sha)}">${t("取消")}</button>
            <button class="mini-btn" type="submit">${t("保存信息")}</button>
          </div>
        </div>
      </form>
    `
    : `
      <div class="commit-message-card ${message.body ? "has-body" : "summary-only"}">
        <div class="commit-message-summary">${escapeHtml(message.summary)}</div>
        ${message.body ? `<pre class="commit-message-body">${escapeHtml(message.body)}</pre>` : ""}
      </div>
    `;
  els.detailBody.innerHTML = tt`
    <div class="meta-grid detail-meta">
      <span>提交</span>
      <div class="meta-value meta-sha-cell">
        <code class="meta-sha-text" data-copy-sha="${escapeAttr(commit.sha)}" title="${escapeAttr(t("点击复制完整 SHA：{sha}", { sha: commit.sha }))}">${escapeHtml(commit.short)}</code>
        <button class="sha-copy-btn" type="button" data-copy-sha="${escapeAttr(commit.sha)}" title="${escapeAttr(t("复制完整 SHA"))}" aria-label="${escapeAttr(t("复制完整 SHA"))}">
          <span class="sha-copy-glyphs" aria-hidden="true">
            <svg class="ui-icon ui-icon-xs" data-copy-glyph="idle" data-current="true" focusable="false"><use href="#ic-copy"></use></svg>
            <svg class="ui-icon ui-icon-xs" data-copy-glyph="done" data-current="false" focusable="false"><use href="#ic-check"></use></svg>
          </span>
          <span class="sha-copy-feedback" role="status" aria-live="polite"></span>
        </button>
      </div>
      <span>作者</span><div class="meta-value">${escapeHtml(commit.author)}</div>
      <span>父提交</span><div class="meta-value">${escapeHtml(commit.parents?.length ? commit.parents.map((p) => p.slice(0, 7)).join(", ") : t("根提交"))}</div>
      <span>引用</span><div class="meta-value">${escapeHtml(commit.refs || t("无"))}</div>
    </div>
    <div class="detail-section-head">
      <div class="detail-section-title">提交信息</div>
      ${isMergeCommit ? "" : `<button class="mini-btn ghost-btn" type="button" data-reword-toggle="${escapeAttr(commit.sha)}"><svg class="ui-icon ui-icon-xs" aria-hidden="true" focusable="false"><use href="#ic-edit"></use></svg><span>${escapeHtml(t(isEditingMessage ? "收起编辑" : "编辑信息"))}</span></button>`}
    </div>
    ${messageSectionHtml}
    <div class="detail-section-title commit-action-section-title">提交操作</div>
    <div class="commit-tools commit-action-tools">
      <div class="commit-action-group-label">${t("分支与补丁")}</div>
      <button class="mini-btn" data-commit-tool="branch" data-sha="${escapeAttr(commit.sha)}" type="button" title="git branch：从此提交创建本地分支"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-branch"></use></svg><span>新建分支</span><span class="command-hint">git branch</span></button>
      <button class="mini-btn" data-commit-tool="openRemote" data-sha="${escapeAttr(commit.sha)}" type="button" ${remoteUrl ? "" : "disabled"} title="${escapeAttr(remoteUrl ? t("打开远端提交：{url}", { url: remoteUrl }) : t("当前仓库没有可识别的网页远端 URL"))}"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-external"></use></svg><span>远端查看</span><span class="command-hint">web</span></button>
      <button class="mini-btn" data-commit-tool="copyPatch" data-sha="${escapeAttr(commit.sha)}" type="button" title="git format-patch -1：复制此提交补丁"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-copy"></use></svg><span>复制补丁</span><span class="command-hint">format-patch</span></button>
      <button class="mini-btn" data-commit-tool="downloadPatch" data-sha="${escapeAttr(commit.sha)}" type="button" title="下载此提交的 .patch 文件"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-download"></use></svg><span>下载补丁</span><span class="command-hint">.patch</span></button>
      <div class="commit-action-group-label">${t("应用与重置")}</div>
      <button class="mini-btn" data-commit-tool="cherryPick" data-sha="${escapeAttr(commit.sha)}" type="button" title="${t(isMergeCommit ? "git cherry-pick -m：挑选 merge 提交前选择主线" : "git cherry-pick：把此提交复制到当前分支")}"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-cherry-pick"></use></svg><span>挑选</span><span class="command-hint">${isMergeCommit ? "git cherry-pick -m" : "git cherry-pick"}</span></button>
      <button class="mini-btn" data-commit-tool="revert" data-sha="${escapeAttr(commit.sha)}" type="button" title="${t(isMergeCommit ? "git revert -m：还原 merge 提交前选择主线" : "git revert：创建一个反向提交来抵消此提交")}"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-revert"></use></svg><span>还原</span><span class="command-hint">${isMergeCommit ? "git revert -m" : "git revert"}</span></button>
      <button class="mini-btn" data-commit-tool="resetSoft" data-sha="${escapeAttr(commit.sha)}" type="button" title="git reset --soft：移动当前分支，改动保留在已暂存区"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-reset-soft"></use></svg><span>软重置</span><span class="command-hint">git reset --soft</span></button>
      <button class="mini-btn" data-commit-tool="resetMixed" data-sha="${escapeAttr(commit.sha)}" type="button" title="git reset --mixed：移动当前分支，改动保留在工作区"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-reset-mixed"></use></svg><span>混合重置</span><span class="command-hint">git reset --mixed</span></button>
      <div class="commit-action-danger-row">
        <button class="mini-btn danger" data-commit-tool="resetHard" data-sha="${escapeAttr(commit.sha)}" type="button" title="git reset --hard：移动当前分支，并丢弃工作区改动"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-reset-hard"></use></svg><span>硬重置</span><span class="command-hint">git reset --hard</span></button>
      </div>
    </div>
    <details class="commit-action-disclosure" ${historyPlanOpen ? "open" : ""}>
      <summary class="detail-section-title commit-action-section-title"><span class="disclosure-label"><svg class="ui-icon ui-icon-sm" aria-hidden="true" focusable="false"><use href="#ic-history-edit"></use></svg><span>历史编辑</span></span><svg class="ui-icon ui-icon-sm disclosure-chevron" aria-hidden="true" focusable="false"><use href="#ic-chevron-right"></use></svg></summary>
      <div class="commit-tools commit-action-tools">
        <button class="mini-btn" data-commit-tool="squash" data-sha="${escapeAttr(commit.sha)}" type="button" ${canFold ? "" : "disabled"} title="${t(isMergeCommit ? "merge 提交暂不支持自动压缩" : canFold ? "git rebase -i squash：把此提交和信息压缩进父提交" : "根提交没有父提交，不能压缩")}"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-squash"></use></svg><span>压缩进父提交</span><span class="command-hint">git rebase -i squash</span></button>
        <button class="mini-btn" data-commit-tool="fixup" data-sha="${escapeAttr(commit.sha)}" type="button" ${canFold ? "" : "disabled"} title="${t(isMergeCommit ? "merge 提交暂不支持自动修补" : canFold ? "git rebase -i fixup：把此提交改动修补进父提交，并丢弃此提交信息" : "根提交没有父提交，不能修补")}"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-fixup"></use></svg><span>修补进父提交</span><span class="command-hint">git rebase -i fixup</span></button>
        <button class="mini-btn danger" data-commit-tool="drop" data-sha="${escapeAttr(commit.sha)}" type="button" ${canDrop ? "" : "disabled"} title="${t(isMergeCommit ? "merge 提交暂不支持自动丢弃" : "git rebase -i drop：从当前分支历史中删除此提交")}"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-trash"></use></svg><span>丢弃此提交</span><span class="command-hint">git rebase -i drop</span></button>
      </div>
      ${renderHistoryRewritePlan(commit)}
    </details>
    <details class="commit-action-disclosure" ${historyQueueOpen ? "open" : ""}>
      <summary class="detail-section-title commit-action-section-title"><span class="disclosure-label"><svg class="ui-icon ui-icon-sm" aria-hidden="true" focusable="false"><use href="#ic-queue"></use></svg><span>历史编辑队列</span></span><svg class="ui-icon ui-icon-sm disclosure-chevron" aria-hidden="true" focusable="false"><use href="#ic-chevron-right"></use></svg></summary>
      <div class="commit-tools commit-action-tools">
        <button class="mini-btn" data-commit-tool="queueSquash" data-sha="${escapeAttr(commit.sha)}" type="button" ${canFold ? "" : "disabled"} title="${t(canFold ? "加入历史编辑队列，执行时压缩进前一条提交" : "此提交不能加入压缩队列")}"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-squash"></use></svg><span>加入队列：压缩</span><span class="command-hint">queue squash</span></button>
        <button class="mini-btn" data-commit-tool="queueFixup" data-sha="${escapeAttr(commit.sha)}" type="button" ${canFold ? "" : "disabled"} title="${t(canFold ? "加入历史编辑队列，执行时修补进前一条提交" : "此提交不能加入修补队列")}"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-fixup"></use></svg><span>加入队列：修补</span><span class="command-hint">queue fixup</span></button>
        <button class="mini-btn" data-commit-tool="queueReword" data-sha="${escapeAttr(commit.sha)}" type="button" ${canDrop ? "" : "disabled"} title="${t(canDrop ? "加入历史编辑队列，执行时修改提交信息" : "此提交不能加入改信息队列")}"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-edit"></use></svg><span>加入队列：改信息</span><span class="command-hint">queue reword</span></button>
        <button class="mini-btn danger" data-commit-tool="queueDrop" data-sha="${escapeAttr(commit.sha)}" type="button" ${canDrop ? "" : "disabled"} title="${t(canDrop ? "加入历史编辑队列，执行时丢弃此提交" : "此提交不能加入丢弃队列")}"><svg class="ui-icon" aria-hidden="true" focusable="false"><use href="#ic-trash"></use></svg><span>加入队列：丢弃</span><span class="command-hint">queue drop</span></button>
      </div>
      ${renderHistoryRewriteQueue()}
    </details>
  `;
}

function renderMultipleCommits() {
  const commits = selectedCommitRecords();
  const limit = state.commitSelectionLimit || 80;
  els.detailTitle.textContent = t("已选择 {count} 个提交", { count: commits.length });
  els.detailSub.textContent = t("Ctrl 点选 / Shift 连选；展开提交查看各自的更改");
  els.detailNode.style.borderColor = "var(--blue)";
  els.detailBody.innerHTML = commits.slice(0, limit).map((commit) => `
    <details class="multi-commit-group" data-commit-group="${escapeAttr(commit.sha)}" ${state.expandedCommitShas?.has(commit.sha) ? "open" : ""}>
      <summary><strong>${escapeHtml(commit.message)}</strong><span>${escapeHtml(commit.short)} · ${escapeHtml(commit.author)} · ${escapeHtml(commit.time)}</span></summary>
      <div class="multi-commit-content"></div>
    </details>`).join("") + (commits.length > limit ? `<button class="mini-btn" data-more-selected-commits type="button">${t("显示更多所选提交")}</button>` : "");
  els.detailBody.querySelector("[data-more-selected-commits]")?.addEventListener("click", () => {
    state.commitSelectionLimit = limit + 80;
    renderMultipleCommits();
  });
  els.detailBody.querySelectorAll("[data-commit-group]").forEach((group) => {
    const sha = group.dataset.commitGroup;
    const renderFiles = () => {
      const detail = state.commitDetails.get(sha);
      const content = group.querySelector(".multi-commit-content");
      content.innerHTML = detail
        ? (detail.files?.length ? fileTreeHtml(detail.files) : `<div class="empty-panel compact">${t("没有文件变化")}</div>`)
        : `<div class="empty-panel compact">${state.loadingCommitDetails.has(sha) ? t("正在加载提交文件") : t("展开查看此提交的文件")}</div>`;
      if (detail) bindFileTree(content, { mode: "commit", commitSha: sha });
    };
    renderFiles();
    group.addEventListener("toggle", async () => {
      if (!group.open) { state.expandedCommitShas.delete(sha); return; }
      state.expandedCommitShas.add(sha);
      if (state.commitDetails.has(sha)) return;
      const repoPath = repoPathSnapshot();
      const loading = loadCommit(sha);
      renderFiles();
      await loading;
      if (!isCurrentRepoPath(repoPath) || !group.isConnected) return;
      renderFiles();
    });
  });
}

function commitMessageParts(commit, detail) {
  const raw = String(detail.message || commit.message || "").replace(/\r\n/g, "\n").trimEnd();
  const lines = raw.split("\n");
  const summary = (lines.shift() || commit.message || "").trim();
  while (lines[0] === "") lines.shift();
  return { summary, body: lines.join("\n").trimEnd() };
}

function renderFilesTab(commit, detail) {
  const files = detail.files || [];
  if (files.length) {
    if (!files.some((file) => file.file === state.selectedCommitFile)) {
      state.selectedCommitFile = files[0].file;
    }
  } else {
    state.selectedCommitFile = "";
  }
  els.detailBody.innerHTML = tt`
    <div class="detail-section-title">变更文件</div>
    <div class="commit-file-tree commit-file-list-only">${files.length ? fileTreeHtml(files) : `<div class="file-row"><span></span><span class="file-name">${t("没有文件列表")}</span><span></span></div>`}</div>
  `;
  bindFileTree(els.detailBody, { mode: "commit", commitSha: commit.sha });
}

async function openFileHistory(filePath, ref = "") {
  return openFileInsightPanel("fileHistory", filePath, ref);
}

async function openFileBlame(filePath, ref = "") {
  return openFileInsightPanel("fileBlame", filePath, ref);
}

async function openFileInsightPanel(tab, filePath, ref = "") {
  if (!filePath) {
    toast(t("请选择文件"));
    return false;
  }
  const targetRef = ref || currentFileHistoryRef();
  const repoPath = repoPathSnapshot();
  const stateKey = tab === "fileBlame" ? "fileBlame" : "fileHistory";
  state[stateKey] = { file: filePath, ref: targetRef, repoPath, data: null, loading: true, error: "", pending: true };
  state.selectedTab = tab;
  renderInspector();
  await ensureInspectorPanelLoaded("fileInsights");
  if (!isCurrentRepoPath(repoPath)) return false;
  const loader = window[tab === "fileBlame" ? "loadFileBlamePanel" : "loadFileHistoryPanel"];
  if (typeof loader !== "function") throw new Error(inspectorPanelLoadError("fileInsights"));
  return loader(filePath, targetRef);
}

function currentFileHistoryRef() {
  return state.selectedRef || state.data?.repo?.selectedRef || state.data?.repo?.branch || "HEAD";
}

