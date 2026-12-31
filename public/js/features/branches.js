// Branch lists, branch filters, and branch modal actions.
function remoteCheckoutBranch(remoteRef) {
  return splitRemoteBranchRef(remoteRef).branch;
}

function splitRemoteBranchRef(remoteRef) {
  const ref = String(remoteRef || "").trim();
  const remoteNames = [...(state.data?.repo?.remoteNames || [])]
    .filter(Boolean)
    .sort((left, right) => right.length - left.length);
  for (const remote of remoteNames) {
    const prefix = `${remote}/`;
    if (ref.startsWith(prefix) && ref.length > prefix.length) {
      return { remote, branch: ref.slice(prefix.length) };
    }
  }
  const parts = ref.split("/").filter(Boolean);
  if (parts.length < 2) return { remote: "", branch: "" };
  return { remote: parts[0], branch: parts.slice(1).join("/") };
}

function renderBranches() {
  els.branchList.innerHTML = "";
  els.remoteList.innerHTML = "";
  els.branchStrip.innerHTML = "";
  const currentRef = state.selectedRef;
  const currentBranch = state.data.repo.branch;
  const filterTerms = branchFilterTerms();

  const allChip = document.createElement("button");
  allChip.className = `branch-chip ${state.selectedRef ? "" : "active"}`;
  allChip.type = "button";
  allChip.innerHTML = `<span class="branch-dot" style="--branch:var(--quiet)"></span><span>${t("全部分支")}</span>`;
  allChip.addEventListener("click", () => selectRef(""));
  els.branchStrip.appendChild(allChip);

  const branchInfo = state.data.branchInfo || {};
  const localBranchItems = state.data.branches.map((branch, index) => {
    const info = branchInfo[branch] || {};
    const options = {
      local: true,
      checkout: true,
      current: branch === currentBranch,
      occupied: Boolean(info.worktreePath),
      worktreePath: info.worktreePath,
      prunable: info.prunable,
      upstream: info.upstream || "",
      ahead: Number(info.ahead || 0),
      behind: Number(info.behind || 0),
      upstreamGone: Boolean(info.upstreamGone),
      sha: info.sha || "",
      short: info.short || "",
      merge: true,
      rename: true,
      delete: true,
    };
    return { branch, index, options, active: branch === currentRef };
  });
  const remoteBranchItems = state.data.remotes.map((branch, index) => ({
    branch,
    index: index + 3,
    options: { remote: true, remoteCheckout: true, merge: true, deleteRemote: true, sha: remoteExpectedSha(branch) },
    active: branch === currentRef,
  }));
  const visibleLocalBranches = filterBranchItems(localBranchItems, filterTerms);
  const visibleRemoteBranches = filterBranchItems(remoteBranchItems, filterTerms);
  visibleLocalBranches.forEach(({ branch, index, options, active }) => {
    els.branchList.appendChild(branchButton(branch, index, active, options));
  });
  if (!visibleLocalBranches.length) appendBranchEmpty(els.branchList, filterTerms.length ? "没有匹配的本地分支" : "没有本地分支");
  localBranchItems.forEach(({ branch, index, options }) => {
    const chip = document.createElement("button");
    chip.className = `branch-chip ${branch === currentRef ? "active" : ""} ${branch === currentBranch ? "current-branch" : ""}`;
    chip.type = "button";
    chip.innerHTML = `<span class="branch-dot" style="--branch:${laneColor(index)}"></span><span>${escapeHtml(branch)}</span>`;
    chip.addEventListener("click", () => selectRef(branch));
    chip.addEventListener("contextmenu", (event) => {
      event.preventDefault();
      event.stopPropagation();
      showBranchContextMenuLazy(event, branch, options).catch((error) => toast(error.message));
    });
    els.branchStrip.appendChild(chip);
  });
  visibleRemoteBranches.forEach(({ branch, index, options, active }) => {
    els.remoteList.appendChild(branchButton(branch, index, active, options));
  });
  if (!visibleRemoteBranches.length) appendBranchEmpty(els.remoteList, filterTerms.length ? "没有匹配的远端分支" : "没有远端分支");
  updateBranchFilterMeta(filterTerms, visibleLocalBranches.length + visibleRemoteBranches.length, localBranchItems.length + remoteBranchItems.length);
}

function branchFilterTerms() {
  return String(state.branchFilter || "")
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean);
}

function filterBranchItems(items, terms) {
  if (!terms.length) return items;
  return items.filter((item) => {
    const text = branchSearchText(item.branch, item.options);
    return terms.every((term) => text.includes(term));
  });
}

function branchSearchText(branch, options = {}) {
  return [
    branch,
    options.upstream,
    options.upstreamGone ? "上游丢失 gone" : "",
    options.ahead ? `领先 ahead ${options.ahead}` : "",
    options.behind ? `落后 behind ${options.behind}` : "",
    options.remote ? remoteCheckoutBranch(branch) : "",
  ]
    .filter(Boolean)
    .join(" ")
    .toLowerCase();
}

function updateBranchFilterMeta(terms, visibleCount, totalCount) {
  const active = terms.length > 0;
  els.branchFilterCount.textContent = active ? `${visibleCount}/${totalCount}` : "";
  els.branchFilterCount.title = active ? t("分支筛选结果：{visible} / {total}", { visible: visibleCount, total: totalCount }) : "";
  els.branchFilterCount.hidden = !active;
  els.clearBranchFilter.hidden = !active;
}

function appendBranchEmpty(root, text) {
  const empty = document.createElement("div");
  empty.className = "branch-empty";
  empty.textContent = t(text);
  root.appendChild(empty);
}

function updateBranchFilter(value) {
  state.branchFilter = String(value || "");
  renderBranches();
}

function clearBranchFilter() {
  if (!state.branchFilter && !els.branchFilterInput.value) return;
  state.branchFilter = "";
  els.branchFilterInput.value = "";
  renderBranches();
  els.branchFilterInput.focus();
}

function branchButton(branch, index, active, options = {}) {
  const row = document.createElement("div");
  row.className = `branch-row ${options.current ? "current-branch" : ""}`;
  row.addEventListener("contextmenu", (event) => {
    event.preventDefault();
    event.stopPropagation();
    showBranchContextMenuLazy(event, branch, options).catch((error) => toast(error.message));
  });
  const button = document.createElement("button");
  button.className = `nav-item ${active ? "active" : ""} ${options.current ? "current-branch" : ""} ${options.remote ? "is-remote" : "is-local"}`;
  button.type = "button";
  button.title = branchTrackingTitle(branch, options);
  const iconId = options.remote ? "#ic-remote" : "#ic-branch";
  button.innerHTML = `<span class="branch-glyph" style="--branch:${laneColor(index)}" aria-hidden="true"><svg class="ui-icon ui-icon-sm" aria-hidden="true" focusable="false"><use href="${iconId}"></use></svg></span><span class="branch-copy"><span class="branch-name">${escapeHtml(branch)}</span>${branchTrackingHtml(options)}</span>`;
  button.addEventListener("click", () => selectRef(branch));
  let checkoutActionButton = null;
  row.appendChild(button);
  if (options.checkout) {
    const checkout = document.createElement("button");
    checkoutActionButton = checkout;
    const blocked = options.occupied && !options.current;
    const canPrune = blocked && options.prunable;
    checkout.className = "branch-checkout";
    checkout.type = "button";
    checkout.textContent = t(options.current ? "当前" : canPrune ? "清理" : blocked ? "占用" : "切换");
    checkout.disabled = Boolean(options.current || (blocked && !canPrune));
    checkout.title = branchCheckoutTitle(branch, options, blocked);
    if (canPrune) {
      checkout.classList.add("prune");
      checkout.addEventListener("click", (event) => {
        event.stopPropagation();
        cleanupStaleWorktree(branch, checkout, options);
      });
    } else if (blocked) {
      checkout.classList.add("blocked");
    } else {
      checkout.addEventListener("click", (event) => {
        event.stopPropagation();
        checkoutBranch(branch, checkout);
      });
    }
    button.addEventListener("dblclick", (event) => {
      event.preventDefault();
      if (options.current) return;
      if (canPrune) cleanupStaleWorktree(branch, checkoutActionButton, options);
      else if (!blocked) checkoutBranch(branch, checkoutActionButton);
    });
    row.appendChild(checkout);
  }
  if (options.remoteCheckout) {
    const checkout = document.createElement("button");
    checkoutActionButton = checkout;
    const localBranch = remoteCheckoutBranch(branch);
    checkout.className = "branch-checkout remote";
    checkout.type = "button";
    checkout.textContent = t("签出");
    checkout.disabled = Boolean(!localBranch || localBranch === state.data.repo.branch);
    checkout.title = !localBranch
      ? t("这个远端引用不能自动推导本地分支名")
      : checkout.disabled
        ? t("对应的本地分支已经是当前分支")
        : t("签出 {remote} 为本地分支 {local}", { remote: branch, local: localBranch });
    checkout.addEventListener("click", (event) => {
      event.stopPropagation();
      checkoutRemoteBranch(branch, checkout);
    });
    button.addEventListener("dblclick", (event) => {
      event.preventDefault();
      if (!checkout.disabled) checkoutRemoteBranch(branch, checkoutActionButton);
    });
    row.appendChild(checkout);
  }
  if (options.merge) {
    const merge = document.createElement("button");
    merge.className = "branch-merge";
    merge.type = "button";
    merge.textContent = t("合并");
    merge.disabled = Boolean(options.current);
    merge.title = options.current ? t("不能把当前分支合并到自己") : t("合并 {branch} 到当前分支", { branch });
    merge.addEventListener("click", (event) => {
      event.stopPropagation();
      mergeBranchRef(branch);
    });
    row.appendChild(merge);
  }
  if (options.delete) {
    const rename = document.createElement("button");
    const renameBlocked = Boolean(options.occupied && !options.current);
    rename.className = "branch-rename";
    rename.type = "button";
    rename.textContent = t("改");
    rename.disabled = renameBlocked;
    rename.title = renameBlocked ? t("分支被其他工作树占用，不能重命名") : t("重命名本地分支 {branch}", { branch });
    rename.addEventListener("click", (event) => {
      event.stopPropagation();
      openRenameBranchModal(branch);
    });
    row.appendChild(rename);

    const remove = document.createElement("button");
    const blocked = Boolean(options.current || options.occupied);
    remove.className = "branch-delete";
    remove.type = "button";
    remove.textContent = t("删");
    remove.disabled = blocked;
    remove.title = branchDeleteTitle(branch, options, blocked);
    remove.addEventListener("click", (event) => {
      event.stopPropagation();
      deleteBranch(branch, remove);
    });
    row.appendChild(remove);
  }
  return row;
}

function branchTrackingHtml(options = {}) {
  if (!options.local) return "";
  const badges = [];
  if (options.upstream) badges.push(`<span class="branch-badge upstream" title="${escapeAttr(options.upstream)}">${escapeHtml(options.upstream)}</span>`);
  else if (options.current) badges.push(`<span class="branch-badge muted">${t("未设置 upstream")}</span>`);
  if (options.upstreamGone) badges.push(`<span class="branch-badge danger">${t("上游丢失")}</span>`);
  if (options.ahead) badges.push(`<span class="branch-badge ahead">↑${Number(options.ahead)}</span>`);
  if (options.behind) badges.push(`<span class="branch-badge behind">↓${Number(options.behind)}</span>`);
  return badges.length ? `<span class="branch-meta">${badges.join("")}</span>` : "";
}

function branchTrackingTitle(branch, options = {}) {
  if (!options.local) return branch;
  const parts = [branch];
  if (options.current) parts.push(t("当前分支"));
  if (options.upstream) parts.push(t("upstream：{upstream}", { upstream: options.upstream }));
  else if (options.current) parts.push(t("未设置 upstream，推送时会自动设置"));
  if (options.upstreamGone) parts.push(t("上游分支已不存在"));
  if (options.ahead) parts.push(t("领先 {count} 个提交", { count: options.ahead }));
  if (options.behind) parts.push(t("落后 {count} 个提交", { count: options.behind }));
  return parts.join("\n");
}

function branchCheckoutTitle(branch, options, blocked) {
  if (options.current) return t("当前分支");
  if (!blocked) return t("切换到 {branch}", { branch });
  if (options.prunable) return t("失效 worktree 占用：{path}。点击清理后可再切换", { path: options.worktreePath || t("未知路径") });
  return t("已在其他工作树签出：{path}", { path: options.worktreePath || t("未知路径") });
}

function branchDeleteTitle(branch, options, blocked) {
  if (options.current) return t("不能删除当前分支");
  if (options.occupied) return t("分支被其他工作树占用，先清理或切换后再删除");
  return t("删除本地分支 {branch}", { branch });
}

function branchExpectedSha(branch) {
  const infoSha = state.data?.branchInfo?.[branch]?.sha || "";
  if (infoSha) return infoSha;
  const cleanupRow = (state.data?.branchCleanup || []).find((row) => row.branch === branch);
  return cleanupRow?.lastCommit || "";
}

function remoteExpectedSha(remoteRef) {
  return state.data?.remoteInfo?.[remoteRef]?.sha || "";
}

function refExpectedSha(ref) {
  if (!ref) return "";
  const tagName = String(ref || "").replace(/^refs\/tags\//, "");
  const tag = (state.data?.tags || []).find((item) => item.name === tagName);
  return state.data?.branchInfo?.[ref]?.sha || state.data?.remoteInfo?.[ref]?.sha || tag?.object || "";
}

function targetRefSnapshotPayload(ref) {
  const expectedTargetSha = refExpectedSha(ref);
  return expectedTargetSha ? { expectedTargetSha } : {};
}

async function deleteBranch(branch, button) {
  if (!state.data || !branch) return;
  if (!confirm(t("确认删除本地分支：{branch}？\n\n会使用安全删除；如果分支还没有合并，Git 会阻止删除。", { branch }))) return;
  const repoPath = repoPathSnapshot();
  try {
    if (button) button.disabled = true;
    const result = await api("/api/action", { method: "POST", body: JSON.stringify({ action: "deleteBranch", branch, sha: branchExpectedSha(branch) }) });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("已删除本地分支 {branch}", { branch }));
    const nextRef = state.selectedRef === branch ? state.data.repo.branch || "" : state.selectedRef;
    const data = await loadStateForRepoPath(repoPath, nextRef);
    if (!data) return;
    state.commitDetails.clear();
    state.selectedRef = nextRef;
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || state.selectedRef;
    state.selectedSha = state.data.commits[0]?.sha || state.selectedSha;
    renderAll();
    await renderSelectedCommitForRepoPath(repoPath);
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  } finally {
    if (button) button.disabled = false;
  }
}

async function deleteRemoteBranch(remoteRef) {
  if (!state.data || !remoteRef) return;
  const command = remoteDeleteCommand(remoteRef);
  if (!confirm(t("确认删除远端分支：{branch}？\n\n此操作会删除远端仓库中的分支，不会删除本地分支。\n命令：{command}", { branch: remoteRef, command }))) return;
  const repoPath = repoPathSnapshot();
  try {
    const result = await api("/api/action", { method: "POST", body: JSON.stringify({ action: "deleteRemoteBranch", ref: remoteRef, sha: remoteExpectedSha(remoteRef), ...remoteBranchConfigSnapshotPayload(remoteRef) }) });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("已删除远端分支 {branch}", { branch: remoteRef }));
    const nextRef = state.selectedRef === remoteRef ? state.data.repo.branch || "" : state.selectedRef;
    const data = await loadStateForRepoPath(repoPath, nextRef);
    if (!data) return;
    state.commitDetails.clear();
    state.selectedRef = nextRef;
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || state.selectedRef;
    state.selectedSha = state.data.commits[0]?.sha || state.selectedSha;
    renderAll();
    await renderSelectedCommitForRepoPath(repoPath);
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  }
}

function remoteDeleteCommand(remoteRef) {
  const parsed = splitRemoteBranchRef(remoteRef);
  if (!parsed.remote || !parsed.branch) return t("git push <远端> --delete <分支>");
  return `git push ${parsed.remote} --delete ${parsed.branch}`;
}

function remoteBranchConfigSnapshotPayload(remoteRef) {
  const remote = findRemote(splitRemoteBranchRef(remoteRef).remote);
  return remote?.name ? remoteConfigSnapshotPayload(remote) : {};
}

function worktreePruneSnapshotPayload() {
  const snapshot = state.data?.worktreePruneSnapshot || "";
  return snapshot ? { expectedWorktreePruneSnapshot: snapshot } : {};
}

async function cleanupStaleWorktree(branch, button, options = {}) {
  if (!state.data) return;
  const pathText = options.worktreePath ? t("\n占用路径：{path}", { path: options.worktreePath }) : "";
  if (!state.data.repo.isSample && !confirm(t("确认清理 {branch} 的失效 worktree 记录？{pathText}\n\n这只清理 Git 的失效 worktree 元数据，不会删除当前工作区文件。", { branch, pathText }))) return;
  const repoPath = repoPathSnapshot();
  try {
    if (button) button.disabled = true;
    const result = await api("/api/action", { method: "POST", body: JSON.stringify({ action: "pruneWorktrees", branch, ...worktreePruneSnapshotPayload() }) });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("已清理失效 worktree 记录"));
    const data = await loadStateForRepoPath(repoPath);
    if (!data) return;
    state.commitDetails.clear();
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || state.selectedRef;
    renderAll();
    await renderSelectedCommitForRepoPath(repoPath);
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  } finally {
    if (button) button.disabled = false;
  }
}

function openBranchModal() {
  if (!state.data) return;
  if (typeof prepareExclusiveModal === "function" && !prepareExclusiveModal(els.branchModal)) return;
  const commit = commitRecordForSha(state.selectedSha);
  state.branchModalMode = "create";
  state.branchRenameOld = "";
  state.branchStartSha = commit?.sha || "";
  els.branchNameInput.value = "";
  els.branchModalTitle.textContent = t("新建分支");
  els.branchNameInput.placeholder = t("例如 feature/login");
  const unborn = Boolean(state.data?.sync?.unborn && !commit);
  els.branchCheckoutToggle.checked = true;
  els.branchCheckoutToggle.disabled = unborn;
  els.branchCheckoutToggle.title = unborn ? t("当前分支还没有首个提交，只能创建并切换到新的无提交分支") : "";
  els.branchCheckoutLabel.style.display = "";
  els.branchSubmit.textContent = t("创建分支");
  els.branchStartText.textContent = commit
    ? t("从选中提交 {sha} 创建分支。", { sha: commit.short })
    : unborn
      ? t("当前分支还没有提交，只能创建并切换到新的无提交分支。")
    : t("从当前 HEAD 创建分支。");
  els.branchModal.classList.add("show");
  els.branchModal.setAttribute("aria-hidden", "false");
  if (typeof syncModalBodyState === "function") syncModalBodyState();
  else document.body.classList.add("modal-open");
  setTimeout(() => els.branchNameInput.focus(), 0);
}

function openBranchModalFromRef(ref, label = "分支") {
  if (!state.data || !ref) return;
  if (typeof prepareExclusiveModal === "function" && !prepareExclusiveModal(els.branchModal)) return;
  state.branchModalMode = "create";
  state.branchRenameOld = "";
  state.branchStartSha = ref;
  els.branchNameInput.value = "";
  els.branchModalTitle.textContent = t("新建分支");
  els.branchNameInput.placeholder = t("例如 feature/login");
  els.branchCheckoutToggle.checked = true;
  els.branchCheckoutToggle.disabled = false;
  els.branchCheckoutToggle.title = "";
  els.branchCheckoutLabel.style.display = "";
  els.branchSubmit.textContent = t("创建分支");
  els.branchStartText.textContent = t("从{label} {ref} 的最新提交创建分支。", { label: t(label), ref });
  els.branchModal.classList.add("show");
  els.branchModal.setAttribute("aria-hidden", "false");
  if (typeof syncModalBodyState === "function") syncModalBodyState();
  else document.body.classList.add("modal-open");
  setTimeout(() => els.branchNameInput.focus(), 0);
}

function openRenameBranchModal(branch) {
  if (!state.data || !branch) return;
  if (typeof prepareExclusiveModal === "function" && !prepareExclusiveModal(els.branchModal)) return;
  state.branchModalMode = "rename";
  state.branchRenameOld = branch;
  state.branchStartSha = "";
  els.branchNameInput.value = branch;
  els.branchNameInput.placeholder = t("新的分支名");
  els.branchModalTitle.textContent = t("重命名分支");
  els.branchStartText.textContent = t("将 {branch} 重命名为新的本地分支名。", { branch });
  els.branchCheckoutToggle.disabled = false;
  els.branchCheckoutToggle.title = "";
  els.branchCheckoutLabel.style.display = "none";
  els.branchSubmit.textContent = t("重命名");
  els.branchModal.classList.add("show");
  els.branchModal.setAttribute("aria-hidden", "false");
  if (typeof syncModalBodyState === "function") syncModalBodyState();
  else document.body.classList.add("modal-open");
  setTimeout(() => {
    els.branchNameInput.focus();
    els.branchNameInput.select();
  }, 0);
}

function closeBranchModal() {
  els.branchModal.classList.remove("show");
  els.branchModal.setAttribute("aria-hidden", "true");
  if (typeof syncModalBodyState === "function") syncModalBodyState();
  else document.body.classList.remove("modal-open");
  state.branchStartSha = "";
  state.branchRenameOld = "";
  state.branchModalMode = "create";
}

async function submitBranchForm(event) {
  event.preventDefault();
  if (!state.data) return;
  const branch = els.branchNameInput.value.trim();
  if (!branch) {
    toast(t("请输入分支名"));
    els.branchNameInput.focus();
    return;
  }
  if (state.branchModalMode === "rename") {
    await renameBranchFromForm(branch);
    return;
  }
  const checkout = els.branchCheckoutToggle.checked;
  const submit = els.branchForm.querySelector('button[type="submit"]');
  const repoPath = repoPathSnapshot();
  try {
    submit.disabled = true;
    const result = await api("/api/action", {
      method: "POST",
      body: JSON.stringify({ action: "createBranch", branch, start: state.branchStartSha, checkout, ...currentBranchSnapshotPayload(), ...targetRefSnapshotPayload(state.branchStartSha), ...remoteBranchConfigSnapshotPayload(state.branchStartSha) }),
    });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("已创建分支 {branch}", { branch }));
    const nextRef = result.checkedOut ? branch : state.selectedRef;
    const data = await loadStateForRepoPath(repoPath, nextRef);
    if (!data) return;
    closeBranchModal();
    state.commitDetails.clear();
    state.selectedRef = nextRef;
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || state.selectedRef;
    state.selectedSha = state.data.commits[0]?.sha || state.selectedSha;
    renderAll();
    await renderSelectedCommitForRepoPath(repoPath);
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  } finally {
    submit.disabled = false;
  }
}

async function renameBranchFromForm(nextBranch) {
  const oldBranch = state.branchRenameOld;
  if (!oldBranch) return;
  if (oldBranch === nextBranch) {
    closeBranchModal();
    return;
  }
  const submit = els.branchSubmit;
  const repoPath = repoPathSnapshot();
  try {
    submit.disabled = true;
    const result = await api("/api/action", {
      method: "POST",
      body: JSON.stringify({ action: "renameBranch", branch: oldBranch, sha: branchExpectedSha(oldBranch), newBranch: nextBranch, ...currentBranchSnapshotPayload() }),
    });
    if (!isCurrentRepoPath(repoPath)) return;
    toast(result.output || t("已重命名为 {branch}", { branch: nextBranch }));
    const nextRef = state.selectedRef === oldBranch || state.data.repo.branch === oldBranch ? nextBranch : state.selectedRef;
    const data = await loadStateForRepoPath(repoPath, nextRef);
    if (!data) return;
    closeBranchModal();
    state.commitDetails.clear();
    state.selectedRef = nextRef;
    state.data = data;
    state.selectedRef = state.data.repo.selectedRef || state.selectedRef;
    renderAll();
    await renderSelectedCommitForRepoPath(repoPath);
  } catch (error) {
    if (!isCurrentRepoPath(repoPath)) return;
    toast(error.message);
  } finally {
    submit.disabled = false;
  }
}

