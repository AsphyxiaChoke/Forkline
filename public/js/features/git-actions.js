// Checkout, merge, rebase, repository operations, remotes, stash, file actions, and commits.
async function selectRef(ref) {
  if (!state.data) return;
  const repoPath = repoPathSnapshot();
  invalidateStateRefreshes();
  const requestId = ++state.refRequestId;
  const cancelledHistoryLoad = state.historyLoading;
  state.historyRequestId += 1;
  state.historyLoading = false;
  let refPending = true;
  if (typeof scheduleWorkspaceLoadingSkeleton === "function") {
    scheduleWorkspaceLoadingSkeleton(
      "selectRef",
      () => refPending && requestId === state.refRequestId && isCurrentRepoPath(repoPath),
      () => showWorkspaceLoadingSkeleton({ history: true, worktree: false, inspector: false }),
      120
    );
  }
  try {
    const data = await api(`/api/ref-state?ref=${encodeURIComponent(ref)}`);
    refPending = false;
    if (typeof cancelWorkspaceLoadingSkeleton === "function") cancelWorkspaceLoadingSkeleton("selectRef");
    if (requestId !== state.refRequestId || !isCurrentRepoPath(repoPath)) return;
    setInspectorContext(ref ? "branch" : "commit", ref ? "branches" : "details");
    state.selectedRef = ref;
    els.searchInput.value = "";
    state.commitDetails.clear();
    state.data.repo = { ...state.data.repo, ...(data.repo || {}), selectedRef: data.repo?.selectedRef || ref };
    state.data.commits = data.commits || [];
    state.selectedRef = state.data.repo.selectedRef || ref;
    state.selectedSha = state.data.commits[0]?.sha || "";
    renderAll();
    if (state.selectedSha) {
      await renderSelectedCommitForRepoPath(repoPath);
    }
    toast(ref ? t("已查看 {ref}", { ref }) : t("已显示全部分支"));
  } catch (error) {
    refPending = false;
    if (typeof cancelWorkspaceLoadingSkeleton === "function") cancelWorkspaceLoadingSkeleton("selectRef");
    if (requestId !== state.refRequestId || !isCurrentRepoPath(repoPath)) return;
    renderCommits({ inspector: "never" });
    toast(error.message);
  }
}

async function checkoutBranch(branch, button) {
  if (!state.data || !branch) return;
  if (branch === state.data.repo.branch) {
    toast(t("已经在这个分支上"));
    return;
  }
  const dirtyCount = (state.data.workingFiles || []).length;
  let mode = "keep";
  if (!state.data.repo.isSample && dirtyCount) {
    mode = await chooseCheckoutMode(branch, dirtyCount);
    if (!mode) return;
  } else if (!state.data.repo.isSample && !confirm(t("确认切换到分支：{branch}？", { branch }))) {
    return;
  }
  const repoPath = repoPathSnapshot();
  try {
    if (button) button.disabled = true;
    const result = await api("/api/action", { method: "POST", body: JSON.stringify({ action: "checkoutBranch", branch, mode, ...currentBranchSnapshotPayload(), ...targetRefSnapshotPayload(branch) }) });
    if (!isCurrentRepoPath(repoPath)) return;
    rememberCheckoutStash(result.stash);
    toast(result.output || t("已切换到 {branch}", { branch }));
    const data = await loadStateForRepoPath(repoPath, branch);
    if (!data) return;
    state.commitDetails.clear();
    state.selectedRef = branch;
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || branch;
    state.selectedSha = state.data.commits[0]?.sha || "";
    els.searchInput.value = "";
    renderAll();
    await renderSelectedCommitForRepoPath(repoPath);
    await maybeRestoreCheckoutStash(state.data.repo.branch);
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  } finally {
    if (button) button.disabled = false;
  }
}

async function checkoutRemoteBranch(remoteRef, button) {
  if (!state.data || !remoteRef) return;
  const localBranch = remoteCheckoutBranch(remoteRef);
  if (localBranch && localBranch === state.data.repo.branch) {
    toast(t("对应的本地分支已经是当前分支"));
    return;
  }
  const dirtyCount = (state.data.workingFiles || []).length;
  let mode = "keep";
  const targetText = localBranch ? `${remoteRef} -> ${localBranch}` : remoteRef;
  if (!state.data.repo.isSample && dirtyCount) {
    mode = await chooseCheckoutMode(targetText, dirtyCount);
    if (!mode) return;
  } else if (!state.data.repo.isSample && !confirm(t("确认将远端分支签出为本地分支：{target}？", { target: targetText }))) {
    return;
  }
  const repoPath = repoPathSnapshot();
  try {
    if (button) button.disabled = true;
    const result = await api("/api/action", {
      method: "POST",
      body: JSON.stringify({ action: "checkoutRemoteBranch", ref: remoteRef, mode, ...currentBranchSnapshotPayload(), ...targetRefSnapshotPayload(remoteRef), ...remoteBranchConfigSnapshotPayload(remoteRef) }),
    });
    if (!isCurrentRepoPath(repoPath)) return;
    const nextBranch = result.branch || localBranch || remoteRef;
    rememberCheckoutStash(result.stash);
    toast(result.output || t("已签出 {branch}", { branch: nextBranch }));
    const data = await loadStateForRepoPath(repoPath, nextBranch);
    if (!data) return;
    state.commitDetails.clear();
    state.selectedRef = nextBranch;
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || nextBranch;
    state.selectedSha = state.data.commits[0]?.sha || "";
    els.searchInput.value = "";
    renderAll();
    await renderSelectedCommitForRepoPath(repoPath);
    await maybeRestoreCheckoutStash(state.data.repo.branch);
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  } finally {
    if (button) button.disabled = false;
  }
}

async function mergeBranchRef(ref) {
  if (!state.data || !ref) return;
  const current = state.data.repo.branch || t("当前分支");
  if (ref === current) {
    toast(t("不能把当前分支合并到自己"));
    return;
  }
  const dirtyCount = (state.data.workingFiles || []).length;
  const dirtyNote = dirtyCount ? t("\n\n当前还有 {count} 个未提交改动，Git 可能会阻止合并。建议先提交或储藏。", { count: dirtyCount }) : "";
  if (!state.data.repo.isSample && !confirm(t("确认将 {ref} 合并到当前分支 {current}？{dirtyNote}", { ref, current, dirtyNote }))) return;
  const repoPath = repoPathSnapshot();
  try {
    const result = await api("/api/action", { method: "POST", body: JSON.stringify({ action: "mergeRef", ref, ...currentBranchSnapshotPayload(), ...targetRefSnapshotPayload(ref), ...remoteBranchConfigSnapshotPayload(ref) }) });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("已合并 {ref}", { ref }));
    const data = await loadStateForRepoPath(repoPath);
    if (!data) return;
    state.commitDetails.clear();
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || state.selectedRef;
    state.selectedSha = state.data.commits[0]?.sha || state.selectedSha;
    renderAll();
    await renderSelectedCommitForRepoPath(repoPath);
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
    await refreshWorktree(true);
  }
}

async function rebaseOntoRef(ref) {
  if (!state.data || !ref) return;
  const current = state.data.repo.branch || t("当前分支");
  if (ref === current) {
    toast(t("不能把当前分支变基到自己"));
    return;
  }
  const dirtyCount = (state.data.workingFiles || []).length;
  const dirtyNote = dirtyCount ? t("\n\n当前还有 {count} 个未提交改动，Git 会阻止变基。请先提交或储藏。", { count: dirtyCount }) : "";
  const message = t("确认把当前分支 {current} 变基到 {ref}？\n\n命令：git rebase {ref}\n这会重写当前分支尚未合入 {ref} 的提交 SHA。{dirtyNote}", { current, ref, dirtyNote });
  if (!state.data.repo.isSample && !confirm(message)) return;
  const repoPath = repoPathSnapshot();
  try {
    const result = await api("/api/action", { method: "POST", body: JSON.stringify({ action: "rebaseOntoRef", ref, ...currentBranchSnapshotPayload(), ...targetRefSnapshotPayload(ref), ...remoteBranchConfigSnapshotPayload(ref) }) });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("已变基到 {ref}", { ref }));
    const data = await loadStateForRepoPath(repoPath);
    if (!data) return;
    state.commitDetails.clear();
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || state.selectedRef;
    state.selectedSha = state.data.commits[0]?.sha || state.selectedSha;
    renderAll();
    await renderSelectedCommitForRepoPath(repoPath);
    if (typeof offerRecoveryUndo === "function") offerRecoveryUndo(result);
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
    await refreshWorktree(true);
  }
}

function chooseCheckoutMode(branch, count) {
  if (typeof prepareExclusiveModal === "function" && !prepareExclusiveModal(els.checkoutModal)) {
    return Promise.resolve("");
  }
  els.checkoutModalText.textContent = t("切换到 {branch} 前，当前工作区有 {count} 个未提交改动。", { branch, count });
  els.checkoutModal.classList.add("show");
  els.checkoutModal.setAttribute("aria-hidden", "false");
  if (typeof syncModalBodyState === "function") syncModalBodyState();
  else document.body.classList.add("modal-open");
  return new Promise((resolve) => {
    let settled = false;
    const cleanup = (mode) => {
      if (settled) return;
      settled = true;
      if (state.activeCheckoutCancel === cancel) state.activeCheckoutCancel = null;
      els.checkoutModal.classList.remove("show");
      els.checkoutModal.setAttribute("aria-hidden", "true");
      if (typeof syncModalBodyState === "function") syncModalBodyState();
      else document.body.classList.remove("modal-open");
      els.checkoutModal.removeEventListener("click", onClick);
      document.removeEventListener("keydown", onKeydown);
      resolve(mode);
    };
    const cancel = () => cleanup("");
    state.activeCheckoutCancel = cancel;
    const onClick = (event) => {
      if (event.target === els.checkoutModal) {
        cleanup("");
        return;
      }
      const button = event.target.closest("[data-checkout-mode]");
      if (!button) return;
      const mode = button.dataset.checkoutMode;
      cleanup(mode === "cancel" ? "" : mode);
    };
    const onKeydown = (event) => {
      if (event.key === "Escape") {
        event.preventDefault();
        cleanup("");
      }
    };
    els.checkoutModal.addEventListener("click", onClick);
    document.addEventListener("keydown", onKeydown);
  });
}

function rememberCheckoutStash(stash) {
  if (!stash?.message || !state.data?.repo?.path) return;
  const records = checkoutStashRecords().filter((item) => item.message !== stash.message);
  records.unshift({ ...stash, repoPath: state.data.repo.path });
  const storage = (typeof window === "object" && window.ForklinePreferenceStorage?.storage) || localStorage;
  storage.setItem("forkline-checkout-stashes", JSON.stringify(records.slice(0, 12)));
}

function checkoutStashRecords() {
  try {
    const storage = (typeof window === "object" && window.ForklinePreferenceStorage?.storage) || localStorage;
    const data = JSON.parse(storage.getItem("forkline-checkout-stashes") || "[]");
    return Array.isArray(data) ? data.filter((item) => item?.message && item?.branch) : [];
  } catch {
    return [];
  }
}

function forgetCheckoutStash(stash) {
  if (!stash?.message) return;
  const records = checkoutStashRecords().filter((item) => item.message !== stash.message);
  const storage = (typeof window === "object" && window.ForklinePreferenceStorage?.storage) || localStorage;
  storage.setItem("forkline-checkout-stashes", JSON.stringify(records));
}

async function maybeRestoreCheckoutStash(branch) {
  if (!branch || state.data?.repo?.isSample) return;
  const repoPath = repoPathSnapshot();
  if (!isCurrentCheckoutStashContext(repoPath, branch)) return;
  let stash = checkoutStashRecords().find((item) => item.repoPath === state.data.repo.path && item.branch === branch);
  if (stash && !stash.sha) {
    forgetCheckoutStash(stash);
    stash = null;
  }
  if (!stash) {
    const found = await api("/api/action", { method: "POST", body: JSON.stringify({ action: "findCheckoutStash", branch }) });
    if (!isCurrentCheckoutStashContext(repoPath, branch)) return;
    stash = found.stash;
  }
  if (!stash?.message) return;
  try {
    const result = await api("/api/action", {
      method: "POST",
      body: JSON.stringify({ action: "restoreCheckoutStash", branch, message: stash.message, sha: stash.sha || "", ...currentBranchSnapshotPayload() }),
    });
    if (!isCurrentRepoPath(repoPath)) return;
    forgetCheckoutStash(stash);
    toast(result.output || t("已恢复储藏的本地更改"));
    const data = await loadStateForRepoPath(repoPath);
    if (!data) return;
    state.commitDetails.clear();
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || state.selectedRef;
    renderAll();
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    if (isMissingCheckoutStashError(error)) {
      forgetCheckoutStash(stash);
    }
    toast(error.message);
  }
}

function isCurrentCheckoutStashContext(repoPath, branch) {
  if (!isCurrentRepoPath(repoPath) || state.data?.repo?.branch !== branch) return false;
  return !state.selectedRef || state.selectedRef === branch;
}

function isMissingCheckoutStashError(error) {
  const message = String(error?.message || error || "");
  return [
    "没有找到可恢复的 Forkline 储藏",
    "这条切换储藏已经不存在或已经变化",
    t("没有找到可恢复的 Forkline 储藏"),
    t("这条切换储藏已经不存在或已经变化"),
  ].some((text) => message.includes(text));
}

async function runAction(action, options = {}) {
  if (!state.data) return false;
  const preserveHistory = ["fetch", "pull", "pullRebase", "push", "forcePushLease"].includes(action);
  const createsCommit = action === "commit" || action === "amendCommit";
  const names = {
    fetch: "抓取",
    pull: "拉取",
    pullRebase: "变基拉取",
    push: "推送",
    forcePushLease: "安全强推",
    stageAll: "暂存全部",
    discardAll: "丢弃全部",
    commit: "创建提交",
    amendCommit: "追加提交",
  };
  const pushAfterCommit = action === "commit" && !options.followUp && !state.data.repo.isSample && Boolean(els.commitPushToggle?.checked);
  const needsConfirm = !["fetch", "stageAll", "commit"].includes(action) || pushAfterCommit;
  if (needsConfirm && !options.skipConfirm && !state.data.repo.isSample && !confirm(actionConfirmMessage(action, names[action]))) return false;
  const repoPath = repoPathSnapshot();
  const worktreeOnly = action === "stageAll" || action === "discardAll";
  const affectedFiles = worktreeOnly ? [...new Set((state.data.workingFiles || []).map((file) => file.file).filter(Boolean))] : [];
  try {
    const payload = { action, ...currentBranchSnapshotPayload() };
    if (action === "fetch") Object.assign(payload, allRemoteConfigSnapshotPayload());
    if (action === "commit" || action === "amendCommit") {
      payload.summary = els.commitSummary.value.trim();
      payload.body = els.commitBody.value.trim();
    }
    const result = await api("/api/action", { method: "POST", body: JSON.stringify(payload) });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("{action}完成", { action: t(names[action]) }));
    if (action === "commit") {
      els.commitSummary.value = "";
      els.commitBody.value = "";
      reportDesktopRecoveryState();
    }
    if (worktreeOnly) {
      const data = await api("/api/worktree");
      if (!isCurrentRepoPath(repoPath)) return;
      mergeWorktreeState(data);
      if (action === "stageAll") {
        syncFileSelectionAfterAction("stageFile", affectedFiles, state.data.workingFiles);
      } else {
        state.selectedChanges.clear();
        state.selectedFile = "";
        state.workDiffScope = "unstaged";
      }
      renderStage();
      if (action === "stageAll" && typeof offerIndexUndo === "function") offerIndexUndo(result, "暂存全部");
      return;
    }
    state.commitDetails.clear();
    const historyView = preserveHistory ? {
      sha: state.selectedSha,
      top: els.historyScroll?.scrollTop || 0,
      anchor: state.filtered?.[Math.floor((els.historyScroll?.scrollTop || 0) / rowH)]?.sha,
    } : null;
    const refreshRef = createsCommit
      ? (state.data.repo.branch === "detached HEAD" ? "" : state.data.repo.branch) : state.selectedRef;
    const data = await loadStateForRepoPath(repoPath, refreshRef, preserveHistory ? state.historyLimit : 120);
    if (!data) return;
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef ?? state.selectedRef;
    state.selectedSha = historyView && state.data.commits.some((commit) => commit.sha === historyView.sha)
      ? historyView.sha : state.data.commits[0]?.sha || "";
    if (createsCommit) els.searchInput.value = "";
    renderAll();
    if (historyView && els.historyScroll) {
      const anchorIndex = state.filtered?.findIndex((commit) => commit.sha === historyView.anchor) ?? -1;
      els.historyScroll.scrollTop = anchorIndex >= 0 ? anchorIndex * rowH + historyView.top % rowH : historyView.top;
      if (typeof renderCommitViewport === "function") renderCommitViewport();
    } else if (createsCommit && els.historyScroll) {
      els.historyScroll.scrollTop = 0;
      if (typeof renderCommitViewport === "function") renderCommitViewport();
    }
    if (state.selectedSha) {
      await loadCommit(state.selectedSha);
      renderInspector();
    }
    if (typeof offerRecoveryUndo === "function") offerRecoveryUndo(result);
    if (pushAfterCommit) {
      const pushed = await runAction("push", { skipConfirm: true, followUp: true });
      if (!pushed) toast(t("提交已创建，但推送失败；提交仍已保留，请在同步页重试。"));
    }
    return true;
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
    return false;
  }
}

function currentBranchSnapshotPayload() {
  const payload = {
    expectedBranch: state.data?.repo?.branch || "",
    expectedHead: state.data?.repo?.headSha || "",
    ...worktreeSnapshotPayload(),
    ...operationSnapshotPayload(),
  };
  const upstream = state.data?.sync?.upstream || "";
  payload.expectedUpstream = upstream;
  payload.expectedUpstreamSha = state.data?.sync?.upstreamSha || "";
  if (upstream) {
    const remote = remoteForUpstream(upstream);
    if (remote?.name) {
      Object.assign(payload, {
        expectedUpstreamRemote: remote.name,
        expectedUpstreamFetchUrl: remote.fetchUrl || "",
        expectedUpstreamPushUrl: remote.pushUrl || "",
        expectedUpstreamPushUrls: remotePushUrls(remote),
      });
    }
  } else {
    const remote = defaultSyncRemote();
    payload.expectedDefaultRemote = remote?.name || "";
    if (remote?.name) {
      Object.assign(payload, {
        expectedDefaultRemoteFetchUrl: remote.fetchUrl || "",
        expectedDefaultRemotePushUrl: remote.pushUrl || "",
        expectedDefaultRemotePushUrls: remotePushUrls(remote),
      });
    }
  }
  return payload;
}

function remoteForUpstream(upstream) {
  if (!upstream) return null;
  return findRemote(splitRemoteBranchRef(upstream).remote);
}

function defaultSyncRemote() {
  const remotes = syncRemotes();
  return remotes.find((remote) => remote.name === "origin") || remotes[0] || null;
}

async function runRepoOperation(action, button) {
  if (!state.data) return;
  const messages = {
    continueRevert: "确认继续还原？请先确认所有冲突文件已经解决并暂存。",
    abortRevert: "确认中止还原？这会放弃当前这次还原，并回到还原前的状态。",
    continueCherryPick: "确认继续挑选？请先确认所有冲突文件已经解决并暂存。",
    skipCherryPick: "确认跳过当前挑选提交？这会放弃当前这一个提交的挑选，继续处理后续状态。",
    abortCherryPick: "确认中止挑选？这会放弃当前这次 cherry-pick，并回到挑选前的状态。",
    continueMerge: "确认继续合并？请先确认所有冲突文件已经解决并暂存。",
    abortMerge: "确认中止合并？这会放弃当前这次合并，并回到合并前的状态。",
    continueRebase: "确认继续变基？请先确认所有冲突文件已经解决并暂存。",
    skipRebase: "确认跳过当前变基提交？这会放弃当前这一个提交的变基，继续处理后续提交。",
    abortRebase: "确认中止变基？这会放弃当前这次 rebase，并回到变基前的状态。",
  };
  if (!state.data.repo.isSample && !confirm(t(messages[action] || "确认继续？"))) return;
  if (button) button.disabled = true;
  const repoPath = repoPathSnapshot();
  try {
    const result = await api("/api/action", { method: "POST", body: JSON.stringify({ action, ...currentBranchSnapshotPayload(), ...operationSnapshotPayload() }) });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("操作已完成"));
    state.commitDetails.clear();
    state.selectedChanges.clear();
    const data = await loadStateForRepoPath(repoPath);
    if (!data) return;
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || state.selectedRef;
    state.selectedSha = state.data.commits[0]?.sha || state.selectedSha;
    renderAll();
    if (state.selectedSha) {
      await loadCommit(state.selectedSha);
      renderInspector();
    }
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  } finally {
    if (button) button.disabled = false;
  }
}

async function fillLatestCommitMessage(request) {
  const currentRequest = () => !request || (state.commitMessageRequest === request
    && isCurrentRepoPath(request.repoPath) && state.data?.repo?.headSha === request.headSha
    && els.amendToggle.checked && els.commitSummary.value === request.summary && els.commitBody.value === request.body);
  if (!currentRequest()) return;
  const commit = currentHeadCommitForAmend();
  if (!canAmendCurrentHead() || !commit) {
    els.amendToggle.checked = false;
    updateAmendMode();
    toast(t("没有可追加的上一次提交"));
    return;
  }
  const repoPath = repoPathSnapshot();
  try {
    const detail = await api(`/api/commit?sha=${encodeURIComponent(commit.sha)}`);
    if (!isCurrentRepoPath(repoPath) || !currentRequest()) return;
    const message = commitMessageParts(commit, detail);
    els.commitSummary.value = message.summary;
    els.commitBody.value = message.body;
  } catch (error) {
    if (!isCurrentRepoPath(repoPath) || !currentRequest()) return;
    els.amendToggle.checked = false;
    if (request) await changeCommitMode();
    else updateAmendMode();
    toast(error.message);
  }
}

function updateAmendMode() {
  const canAmend = canAmendCurrentHead();
  if (!canAmend && els.amendToggle.checked) els.amendToggle.checked = false;
  els.amendToggle.disabled = !canAmend;
  els.amendToggle.title = canAmend ? t("修改上次提交会重写其 SHA") : t("当前分支还没有上一次提交");
  const enabled = canAmend && Boolean(els.amendToggle.checked);
  const pushToggle = els.commitPushToggle;
  if (pushToggle) {
    if (enabled && pushToggle.checked) pushToggle.checked = false;
    pushToggle.disabled = enabled || Boolean(state.data?.repo?.isSample);
    pushToggle.title = enabled
      ? t("追加提交暂不支持自动推送，请提交后手动推送")
      : state.data?.repo?.isSample
        ? t("示例模式不会执行实际推送")
        : t("提交成功后自动推送当前分支");
  }
  els.commitSubmit.textContent = enabled ? t("修改上次提交") : t("创建提交");
  els.commitSubmit.title = enabled ? t("修改上次提交会重写其 SHA") : t("创建新的提交");
}

function canAmendCurrentHead() {
  return Boolean(state.data?.repo?.headSha && !state.data?.sync?.unborn);
}

function currentHeadCommitForAmend() {
  const headSha = state.data?.repo?.headSha || "";
  if (!headSha) return null;
  return state.data?.commits?.find((commit) => commit.sha === headSha) || { sha: headSha, short: headSha.slice(0, 7), message: "" };
}

function operationSnapshotPayload() {
  const operation = state.data?.repo?.operation || {};
  return operation?.type && operation?.snapshot
    ? { expectedOperationType: operation.type, expectedOperationSnapshot: operation.snapshot }
    : {};
}

function actionConfirmMessage(action, name) {
  if (action === "amendCommit") return t("确认追加到上一次提交？这会重写最新提交 SHA。");
  if (action === "commit" && els.commitPushToggle?.checked) return t("确认创建提交并在成功后推送当前分支？\n\n如果推送失败，已创建的提交会保留，可在“同步”页重试。");
  if (action === "discardAll") return t("确认丢弃全部未提交更改？这会清空已暂存、未暂存和未跟踪文件，无法撤销。");
  if (action === "pullRebase") {
    const sync = state.data?.sync || {};
    const branch = sync.branch || state.data?.repo?.branch || t("当前分支");
    const upstream = sync.upstream || t("未设置 upstream");
    const stateText = t("领先 {ahead}，落后 {behind}{gone}", { ahead: sync.ahead || 0, behind: sync.behind || 0, gone: sync.upstreamGone ? t("，上游丢失") : "" });
    return t("确认变基拉取当前分支：{branch}？\n\n目标：{upstream}\n当前状态：{state}\n命令：git pull --rebase\n\n这会先拉取远端提交，再把本地未推送提交重新应用到远端之后；本地这些提交的 SHA 可能会改变。遇到冲突时，工作区会显示“继续变基 / 跳过变基 / 中止变基”。", { branch, upstream, state: stateText });
  }
  if (action === "push") {
    const branch = state.data?.repo?.branch || t("当前分支");
    const info = state.data?.branchInfo?.[branch] || {};
    const sync = state.data?.sync || {};
    const guard = syncPushGuard(sync);
    if (guard.blocked) {
      const nextStep = t(sync.unborn ? "请先创建首个提交后再推送。" : "通常请先使用“变基拉取”；只有确认要改写远端历史时，再使用“安全强推”。");
      return t("{guard}\n\nForkline 会阻止这次普通推送。{nextStep}", { guard: guard.text, nextStep });
    }
    if (info.upstream) {
      return t("确认推送当前分支：{branch}？\n\n目标：{upstream}\n当前状态：领先 {ahead}，落后 {behind}{gone}\n命令：git push", { branch, upstream: info.upstream, ahead: info.ahead || 0, behind: info.behind || 0, gone: info.upstreamGone ? t("，上游丢失") : "" });
    }
    return t("当前分支 {branch} 没有 upstream。确认推送并自动设置 upstream？\n\n默认命令：git push -u origin {branch}\n如果仓库没有 origin，会使用第一个远端。", { branch });
  }
  if (action === "forcePushLease") {
    const branch = state.data?.repo?.branch || t("当前分支");
    const info = state.data?.branchInfo?.[branch] || {};
    const sync = state.data?.sync || {};
    const upstream = info.upstream || t("未设置 upstream");
    const divergence = info.upstream
      ? t("当前状态：领先 {ahead}，落后 {behind}{gone}", { ahead: info.ahead || 0, behind: info.behind || 0, gone: info.upstreamGone ? t("，上游丢失") : "" })
      : sync.unborn
        ? t("当前分支还没有首个提交，后端会拒绝安全强推。")
        : t("当前分支没有 upstream，后端会拒绝安全强推。");
    return t("确认安全强推当前分支：{branch}？\n\n目标：{upstream}\n命令：git push --force-with-lease\n{divergence}\n\n这会改写远端分支历史。--force-with-lease 会在远端分支自你上次抓取后又变化时拒绝推送；如果不确定，请先抓取并检查远端提交。", { branch, upstream, divergence });
  }
  return t("确认执行：{action}？", { action: t(name) });
}

async function runUpstreamAction(action, ref = "", button = null) {
  if (!state.data) return;
  const branch = state.data?.repo?.branch || t("当前分支");
  const selectedRef = ref || els.detailBody.querySelector("[data-upstream-select]")?.value || "";
  let payload = null;
  let message = "";
  if (action === "set") {
    if (!selectedRef) {
      toast(t("请选择远端分支"));
      return;
    }
    payload = { action: "setUpstream", ref: selectedRef, ...currentBranchSnapshotPayload(), ...targetRefSnapshotPayload(selectedRef), ...remoteBranchConfigSnapshotPayload(selectedRef) };
    message = t("确认设置当前分支 upstream？\n\n当前分支：{branch}\n目标：{target}\n命令：git branch --set-upstream-to={target} {branch}", { branch, target: selectedRef });
  } else if (action === "unset") {
    const upstream = state.data?.sync?.upstream || state.data?.branchInfo?.[branch]?.upstream || "";
    payload = { action: "unsetUpstream", ...currentBranchSnapshotPayload() };
    message = t("确认取消当前分支 upstream？\n\n当前分支：{branch}\n原 upstream：{upstream}\n命令：git branch --unset-upstream {branch}", { branch, upstream: upstream || t("未设置") });
  }
  if (!payload) return;
  if (!state.data.repo.isSample && !confirm(message)) return;
  if (button) button.disabled = true;
  const repoPath = repoPathSnapshot();
  try {
    const result = await api("/api/action", { method: "POST", body: JSON.stringify(payload) });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("upstream 操作完成"));
    state.selectedTab = "sync";
    if (!await refreshSyncState()) renderInspector();
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  } finally {
    if (button) button.disabled = false;
  }
}

async function runRemoteAction(action, remoteName = "", button = null) {
  if (!state.data) return;
  const remote = findRemote(remoteName);
  let payload = null;
  let message = "";
  if (action === "add") {
    const existingNames = syncRemotes().map((item) => item.name);
    const defaultName = existingNames.includes("origin") ? "upstream" : "origin";
    const nameInput = prompt(t("远端名称："), defaultName);
    if (nameInput === null) return;
    const name = cleanPromptValue(nameInput, "远端名称");
    if (!name) return;
    const urlInput = prompt(t("远端 URL："), t("git@github.com:用户名/仓库名.git"));
    if (urlInput === null) return;
    const url = cleanPromptValue(urlInput, "远端 URL");
    if (!url) return;
    payload = { action: "addRemote", name, url };
    message = t("确认添加远端：{name}？\n\nURL：{url}\n命令：git remote add {name} {url}", { name, url });
  } else if (action === "edit") {
    if (!remote?.name) return;
    const currentUrl = remote.pushUrl || remote.fetchUrl || "";
    const urlInput = prompt(t("修改远端 {name} 的 URL：", { name: remote.name }), currentUrl);
    if (urlInput === null) return;
    const url = cleanPromptValue(urlInput, "远端 URL");
    if (!url) return;
    payload = { action: "setRemoteUrl", name: remote.name, url, ...remoteConfigSnapshotPayload(remote) };
    message = t("确认修改远端 URL：{name}？\n\n新 URL：{url}\n命令：git remote set-url {name} {url}", { name: remote.name, url });
  } else if (action === "delete") {
    if (!remote?.name) return;
    payload = { action: "deleteRemote", name: remote.name, ...remoteConfigSnapshotPayload(remote) };
    message = t("确认删除远端：{name}？\n\n命令：git remote remove {name}\n这个操作只会删除当前仓库里的远端配置，不会删除 GitHub 或服务器上的仓库。", { name: remote.name });
  } else if (action === "test") {
    if (!remote?.name) return;
    payload = { action: "testRemote", name: remote.name };
    message = "";
  } else if (action === "fetch") {
    if (!remote?.name) return;
    payload = { action: "fetchRemote", name: remote.name, ...remoteConfigSnapshotPayload(remote) };
    message = t("确认抓取远端：{name}？\n\n命令：git fetch {name} --prune", { name: remote.name });
  }
  if (!payload) return;
  if (message && !state.data.repo.isSample && !confirm(message)) return;
  if (button) button.disabled = true;
  const repoPath = repoPathSnapshot();
  try {
    const result = await api("/api/action", { method: "POST", body: JSON.stringify(payload) });
    if (!isCurrentRepoPath(repoPath)) return;
    if (action === "test") {
      const check = result.remoteCheck || {};
      state.remoteCheck = {
        ...check,
        status: "success",
        remote: check.remote || remote.name,
        heads: check.heads ?? 0,
        fetchUrl: check.fetchUrl || remote.fetchUrl || "",
        pushUrl: check.pushUrl || remote.pushUrl || remote.fetchUrl || "",
        command: check.command || `git ls-remote --heads ${check.remote || remote.name}`,
        output: check.output || result.output || t("远端连接正常"),
        checkedAt: remoteCheckTime(),
      };
    } else if (action === "add" || action === "edit" || action === "delete") {
      state.remoteCheck = null;
    }
    toast(result.output || t("远端操作完成"));
    state.commitDetails.clear();
    const data = await loadStateForRepoPath(repoPath);
    if (!data) return;
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || state.selectedRef;
    state.selectedTab = "sync";
    renderAll();
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    if (action === "test" && remote?.name) {
      const check = error.remoteCheck || {};
      state.remoteCheck = {
        ...check,
        status: "error",
        remote: check.remote || remote.name,
        fetchUrl: check.fetchUrl || remote.fetchUrl || "",
        pushUrl: check.pushUrl || remote.pushUrl || remote.fetchUrl || "",
        command: check.command || `git ls-remote --heads ${remote.name}`,
        output: check.output || error.message,
        checkedAt: remoteCheckTime(),
      };
      state.selectedTab = "sync";
      renderInspector();
    }
    toast(error.message);
  } finally {
    if (button) button.disabled = false;
  }
}

async function runRemoteMenuAction(action) {
  const remote = state.contextRemote;
  hideRemoteContextMenu();
  if (!remote?.name) return;
  if (action === "copyFetch" || action === "copyPush") {
    const url = action === "copyFetch" ? remote.fetchUrl : remote.pushUrl || remote.fetchUrl;
    if (!url) {
      toast(t("这个远端没有可复制的 URL"));
      return;
    }
    await copyText(url);
    toast(t(action === "copyFetch" ? "已复制 fetch URL" : "已复制 push URL"));
    return;
  }
  if (action === "copyCheckCommand") {
    await copyText(`git ls-remote --heads ${remote.name}`);
    toast(t("已复制诊断命令"));
    return;
  }
  const mapped = action === "test" || action === "fetch" || action === "edit" || action === "delete" ? action : "";
  if (mapped) await runRemoteAction(mapped, remote.name);
}

function syncRemotes() {
  return state.data?.sync?.remotes || [];
}

function findRemote(name) {
  return syncRemotes().find((remote) => remote.name === name) || null;
}

function remoteConfigSnapshotPayload(remote) {
  return {
    expectedFetchUrl: remote?.fetchUrl || "",
    expectedPushUrl: remote?.pushUrl || "",
    expectedPushUrls: remotePushUrls(remote),
  };
}

function allRemoteConfigSnapshotPayload() {
  return {
    expectedRemotes: syncRemotes().map((remote) => ({
      name: remote.name,
      fetchUrl: remote.fetchUrl || "",
      pushUrl: remote.pushUrl || "",
      pushUrls: remotePushUrls(remote),
    })),
  };
}

function remotePushUrls(remote) {
  const urls = Array.isArray(remote?.pushUrls) ? remote.pushUrls.map((url) => String(url || "")) : [];
  return urls.length ? urls : [remote?.pushUrl || ""];
}

function cleanPromptValue(value, label) {
  const text = String(value || "").trim();
  if (!text) toast(t("请填写{label}", { label: t(label) }));
  return text;
}

function selectedContextFiles() {
  const files = state.data?.workingFiles || [];
  const selected = new Set();
  for (const key of state.selectedChanges) {
    const [, ...pathParts] = key.split(":");
    const filePath = pathParts.join(":");
    if (filePath && files.some((file) => file.file === filePath)) selected.add(filePath);
  }
  if (!selected.size && state.contextFile?.file) selected.add(state.contextFile.file);
  return [...selected];
}

async function createStashFromSelection(files = null) {
  if (!state.data) return;
  const selectedOnly = Array.isArray(files);
  const stashFiles = selectedOnly ? files : [];
  const allFiles = state.data.workingFiles || [];
  if (!allFiles.length) {
    toast(t("没有可储藏的未提交更改"));
    return;
  }
  if (state.data?.sync?.unborn) {
    toast(t("当前分支还没有首个提交，不能创建储藏。请先提交一次，或使用“丢弃全部”清理未跟踪文件。"));
    return;
  }
  if (selectedOnly && !stashFiles.length) {
    toast(t("没有选中的文件可储藏"));
    return;
  }
  const targetText = selectedOnly ? t("{count} 个所选文件", { count: stashFiles.length }) : t("全部未提交更改");
  const defaultMessage = t("Forkline: 手动储藏 {time}", { time: new Date().toISOString().replace("T", " ").slice(0, 19) });
  const message = state.data.repo.isSample ? defaultMessage : prompt(t("为{target}填写储藏说明：", { target: targetText }), defaultMessage);
  if (message === null) return;
  const trimmedMessage = String(message || "").trim() || defaultMessage;
  if (!state.data.repo.isSample && !confirm(t("确认储藏{target}？\n\n说明：{message}", { target: targetText, message: trimmedMessage }))) return;
  const repoPath = repoPathSnapshot();
  try {
    const result = await api("/api/action", {
      method: "POST",
      body: JSON.stringify({ action: "createStash", message: trimmedMessage, files: selectedOnly ? stashFiles : [], ...currentBranchSnapshotPayload() }),
    });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(t("已创建储藏，工作区更改已移到右侧“储藏”列表"));
    const data = await api("/api/worktree?stashes=1");
    if (!isCurrentRepoPath(repoPath)) return;
    state.stashDetails.clear();
    state.selectedChanges.clear();
    mergeWorktreeState(data, { stashes: true });
    state.selectedStash = state.data.stashes?.[0]?.ref || state.selectedStash;
    state.selectedTab = "stashes";
    renderStage();
    renderInspector();
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  }
}

async function ignoreWorktreePath(action, file) {
  if (!state.data || !file) return;
  const mode = action === "ignoreDirectory" ? "directory" : "file";
  const target = mode === "directory" ? worktreeDirectoryForFile(file) : file;
  if (!target) {
    toast(t("根目录文件没有可忽略的所在目录"));
    return;
  }
  const command = mode === "directory" ? `/${target}/` : `/${file}`;
  const message =
    mode === "directory"
      ? t("确认把目录加入 .gitignore？\n\n目录：{target}/\n规则：{rule}\n\n这个操作只写入 .gitignore，不会删除本地文件。", { target, rule: command })
      : t("确认把文件加入 .gitignore？\n\n文件：{file}\n规则：{rule}\n\n这个操作只写入 .gitignore，不会删除本地文件。", { file, rule: command });
  if (!state.data.repo.isSample && !confirm(message)) return;
  const repoPath = repoPathSnapshot();
  try {
    const result = await api("/api/action", { method: "POST", body: JSON.stringify({ action: "ignoreWorktreePath", file, mode, ...currentBranchSnapshotPayload() }) });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("已更新 .gitignore"));
    state.selectedChanges.delete(changeKey("unstaged", file));
    state.selectedChanges.delete(changeKey("staged", file));
    const data = await api("/api/worktree");
    if (!isCurrentRepoPath(repoPath)) return;
    mergeWorktreeState(data);
    renderStage();
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  }
}

function worktreeDirectoryForFile(file) {
  const normalized = String(file || "").replaceAll("\\", "/");
  const index = normalized.lastIndexOf("/");
  return index > 0 ? normalized.slice(0, index) : "";
}

async function runSingleFileAction(action, file) {
  if (!state.data || !file) return;
  const names = {
    stageFile: "暂存",
    unstageFile: "取消暂存",
    discardWorktreeFile: "丢弃",
    discardStagedFile: "丢弃",
    resolveConflictOurs: "已使用当前版本解决冲突",
    resolveConflictTheirs: "已使用对方版本解决冲突",
  };
  if (isDiscardAction(action) && !state.data.repo.isSample && !confirm(discardConfirmMessage(action, [file]))) return;
  if (isConflictResolveAction(action) && !state.data.repo.isSample && !confirm(conflictResolveConfirmMessage(action, file))) return;
  const repoPath = repoPathSnapshot();
  try {
    const result = await api("/api/action", { method: "POST", body: JSON.stringify(singleFileActionPayload(action, file)) });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("{action}完成", { action: t(names[action] || "操作") }));
    state.selectedChanges.delete(changeKey("unstaged", file));
    state.selectedChanges.delete(changeKey("staged", file));
    const data = await api("/api/worktree");
    if (!isCurrentRepoPath(repoPath)) return;
    mergeWorktreeState(data);
    syncFileSelectionAfterAction(action, [file], state.data.workingFiles);
    renderStage();
    if ((action === "stageFile" || action === "unstageFile") && typeof offerIndexUndo === "function") offerIndexUndo(result, names[action]);
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  }
}

function singleFileActionPayload(action, file) {
  const snapshot = fileSnapshotPayload(file, fileActionSnapshotScope(action));
  if (action === "resolveConflictOurs") return { action: "resolveConflictFile", side: "ours", file, ...currentBranchSnapshotPayload(), ...snapshot };
  if (action === "resolveConflictTheirs") return { action: "resolveConflictFile", side: "theirs", file, ...currentBranchSnapshotPayload(), ...snapshot };
  return { action, file, ...currentBranchSnapshotPayload(), ...snapshot };
}

function fileActionSnapshotScope(action) {
  if (action === "resolveConflictOurs" || action === "resolveConflictTheirs") return "conflict";
  if (action === "unstageFile" || action === "discardStagedFile") return "staged";
  return "unstaged";
}

function syncFileSelectionAfterAction(action, files, nextFiles) {
  let fallback = null;
  for (const file of files) {
    state.selectedChanges.delete(changeKey("unstaged", file));
    state.selectedChanges.delete(changeKey("staged", file));
    const scope = nextScopeAfterFileAction(action, file, nextFiles);
    if (!scope) continue;
    state.selectedChanges.add(changeKey(scope, file));
    fallback = fallback || { file, scope };
    if (state.selectedFile === file) {
      state.selectedFile = file;
      state.workDiffScope = scope;
    }
  }
  if (files.includes(state.selectedFile) && !nextScopeAfterFileAction(action, state.selectedFile, nextFiles)) {
    state.selectedFile = fallback?.file || "";
    state.workDiffScope = fallback?.scope || "unstaged";
  } else if (!state.selectedFile && fallback) {
    state.selectedFile = fallback.file;
    state.workDiffScope = fallback.scope;
  }
}

function nextScopeAfterFileAction(action, file, nextFiles) {
  const matches = (nextFiles || []).filter((item) => item.file === file);
  const hasStaged = matches.some((item) => item.staged);
  const hasUnstaged = matches.some((item) => item.unstaged || (!item.staged && item.unstaged !== false));
  if (action === "stageFile" || isConflictResolveAction(action)) return hasStaged ? "staged" : hasUnstaged ? "unstaged" : "";
  if (action === "unstageFile") return hasUnstaged ? "unstaged" : hasStaged ? "staged" : "";
  if (action === "discardWorktreeFile") return hasStaged ? "staged" : "";
  if (action === "discardStagedFile") return hasUnstaged ? "unstaged" : "";
  return "";
}

function isConflictResolveAction(action) {
  return action === "resolveConflictOurs" || action === "resolveConflictTheirs";
}

function conflictResolveConfirmMessage(action, file) {
  const side = t(action === "resolveConflictOurs" ? "当前版本（git checkout --ours）" : "对方版本（git checkout --theirs）");
  return t("确认使用{side}解决冲突并暂存？\n\n文件：{file}\n这会覆盖此文件里的冲突标记。", { side, file });
}

async function runFileBatchAction(action, scope, button, paths) {
  if (!state.data) return;
  const groups = changeGroups(state.data.workingFiles || []);
  const candidates = groups[scope] || [];
  const files = Array.isArray(paths)
    ? [...new Set(paths)].filter((path) => candidates.some((file) => file.file === path))
    : selectedFilesInScope(scope, candidates).map((file) => file.file);
  if (!files.length) return;
  const names = { stageFile: "暂存", unstageFile: "取消暂存", discardWorktreeFile: "丢弃", discardStagedFile: "丢弃" };
  const name = names[action] || "操作";
  if (isDiscardAction(action) && !state.data.repo.isSample && !confirm(discardConfirmMessage(action, files))) return;
  if (button) button.disabled = true;
  const repoPath = repoPathSnapshot();
  let firstIndexTree = "";
  let lastIndexTree = "";
  try {
    for (const file of files) {
      if (!isCurrentRepoPath(repoPath)) return;
      const result = await api("/api/action", {
        method: "POST",
        body: JSON.stringify({ action, file, ...currentBranchSnapshotPayload(), ...fileSnapshotPayload(file, scope) }),
      });
      if (!isCurrentRepoPath(repoPath)) return;
      if (result.indexHistory?.before && !firstIndexTree) firstIndexTree = result.indexHistory.before;
      if (result.indexHistory?.after) lastIndexTree = result.indexHistory.after;
      state.selectedChanges.delete(changeKey(scope, file));
    }
    toast(t("{action}完成：{count} 个文件", { action: t(name), count: files.length }));
    const data = await api("/api/worktree");
    if (!isCurrentRepoPath(repoPath)) return;
    mergeWorktreeState(data);
    syncFileSelectionAfterAction(action, files, state.data.workingFiles);
    renderStage();
    if (firstIndexTree && lastIndexTree && typeof offerIndexUndo === "function") offerIndexUndo({ indexHistory: { before: firstIndexTree, after: lastIndexTree } }, name);
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  } finally {
    if (button) button.disabled = false;
  }
}

function isDiscardAction(action) {
  return action === "discardWorktreeFile" || action === "discardStagedFile";
}

function discardConfirmMessage(action, files) {
  const count = files.length;
  const target = count === 1 ? files[0] : t("{count} 个文件", { count });
  if (action === "discardStagedFile") {
    return t("确认丢弃已暂存改动：{target}？\n\n这会丢弃暂存区里的改动；如果同一文件还有未暂存内容，会保留在工作区。没有未暂存内容时，文件可能被恢复到 HEAD 或删除，无法撤销。", { target });
  }
  return t("确认丢弃工作区改动：{target}？此操作无法撤销。", { target });
}

async function rewordSelectedCommit(form) {
  if (!state.data) return;
  const sha = form.dataset.sha || state.selectedSha;
  const commit = commitRecordForSha(sha);
  if (!commit) return;
  const summary = form.elements.summary.value.trim();
  const body = form.elements.body.value.trim();
  if (!summary) {
    toast(t("请填写新的提交摘要"));
    return;
  }
  const previousIndex = state.data.commits.findIndex((item) => item.sha === sha);
  const targetName = t(sha === state.data.commits[0]?.sha ? "最新提交" : "历史提交");
  if (!state.data.repo.isSample && !confirm(t("确认修改 {target} {sha} 的提交信息？这会重写相关历史 SHA。", { target: targetName, sha: commit.short }))) return;
  const button = form.querySelector("button[type='submit']");
  button.disabled = true;
  const repoPath = repoPathSnapshot();
  try {
    const result = await api("/api/action", {
      method: "POST",
      body: JSON.stringify({ action: "rewordCommit", sha, summary, body, ...currentBranchSnapshotPayload() }),
    });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("提交信息已修改"));
    const data = await loadStateForRepoPath(repoPath);
    if (!data) return;
    state.commitDetails.clear();
    state.editingCommitSha = "";
    state.historyPlan = null;
    state.historyQueue = { items: [], loading: false, preview: null, error: "" };
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || state.selectedRef;
    const sameCommit = state.data.commits.find((item) => item.sha === sha);
    state.selectedSha = sameCommit?.sha || state.data.commits[Math.max(previousIndex, 0)]?.sha || state.data.commits[0]?.sha || "";
    renderAll();
    await renderSelectedCommitForRepoPath(repoPath);
    if (typeof offerRecoveryUndo === "function") offerRecoveryUndo(result);
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  } finally {
    button.disabled = false;
  }
}

function countFiles(files) {
  return files.reduce(
    (acc, file) => {
      acc[file.state] = (acc[file.state] || 0) + 1;
      return acc;
    },
    { M: 0, A: 0, D: 0, R: 0, C: 0 }
  );
}

globalThis.ForklineGitActions = {
  selectRef,
  checkoutBranch,
  checkoutRemoteBranch,
  mergeBranchRef,
  rebaseOntoRef,
  runAction,
  runRepoOperation,
  fillLatestCommitMessage,
  runUpstreamAction,
  runRemoteAction,
  runRemoteMenuAction,
  createStashFromSelection,
  ignoreWorktreePath,
  runSingleFileAction,
  runFileBatchAction,
  rewordSelectedCommit,
};

