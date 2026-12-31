// Theme, layout resizing, and small shared utility functions.
const themeCatalog = [
  { id: "dark", label: "深色", description: "中性炭灰底色，适合长时间阅读图谱", swatches: ["#141619", "#1a1d22", "#4c8df6", "#3fb950"] },
  { id: "light", label: "浅色", description: "原生浅灰界面，明亮环境清晰通透", swatches: ["#f5f6f8", "#ffffff", "#2563eb", "#1a7f37"] },
  { id: "graphite", label: "石墨", description: "柔和深暖灰，层次克制", swatches: ["#18191b", "#27292d", "#7aa2f7", "#d4a759"] },
  { id: "forest", label: "森林", description: "低饱和深松灰，护眼沉稳", swatches: ["#121715", "#1f2824", "#56b687", "#6aa5d9"] },
  { id: "rose", label: "樱色", description: "暖纸浅灰底色，柔和低干扰", swatches: ["#f7f5f6", "#ffffff", "#9e3c62", "#2f6db0"] },
  { id: "contrast", label: "高对比", description: "纯黑强对比，状态辨识度更高", swatches: ["#000000", "#12161c", "#58a6ff", "#e3b341"] },
];
const darkLanePalette = ["#4c8df6", "#3fb950", "#d29922", "#a371f7", "#e06c65", "#39c5cf", "#db61a2"];
const lightLanePalette = ["#2563eb", "#1a7f37", "#b45309", "#7c3aed", "#dc2626", "#0891b2", "#be185d"];
const historyColumnStorageKey = "forkline-history-columns";
const historyColumnVariables = {
  graph: "--history-graph-col-w",
  message: "--history-message-w",
  author: "--history-author-w",
  time: "--history-time-w",
  sha: "--history-sha-w",
};
let historyColumnPreferences = {};

function laneColor(index) {
  const isLight = typeof state !== "undefined" && (state.theme === "light" || state.theme === "rose");
  const palette = isLight ? lightLanePalette : darkLanePalette;
  return palette[Math.abs(Number(index) || 0) % palette.length];
}

function initTheme() {
  const queryTheme = new URLSearchParams(window.location.search).get("theme");
  const storedTheme = (window.ForklinePreferenceStorage?.storage || localStorage).getItem("forkline-theme");
  const theme = normalizeTheme(queryTheme) || normalizeTheme(storedTheme) || "dark";
  applyTheme(theme, false);
}

function normalizeTheme(theme) {
  const value = String(theme || "").trim().toLowerCase();
  return themeCatalog.some((item) => item.id === value) ? value : "";
}

function applyTheme(theme, persist = true) {
  const selected = normalizeTheme(theme) || "dark";
  const current = themeCatalog.find((item) => item.id === selected) || themeCatalog[0];
  const currentIndex = themeCatalog.indexOf(current);
  const next = themeCatalog[(currentIndex + 1) % themeCatalog.length];
  state.theme = selected;
  const rootEl = document.documentElement;
  if (rootEl.classList && typeof window !== "undefined" && typeof window.requestAnimationFrame === "function") {
    rootEl.classList.add("theme-switching");
    rootEl.dataset.theme = selected;
    window.requestAnimationFrame(() => window.requestAnimationFrame(() => rootEl.classList.remove("theme-switching")));
  } else {
    rootEl.dataset.theme = selected;
  }
  if (persist) (window.ForklinePreferenceStorage?.storage || localStorage).setItem("forkline-theme", selected);
  const themeLabel = els.themeToggle?.querySelector?.(".theme-toggle-label");
  if (themeLabel) themeLabel.textContent = t(current.label);
  else els.themeToggle.textContent = t(current.label);
  els.themeToggle.title = t("当前配色：{current}；点击切换到：{next}", { current: t(current.label), next: t(next.label) });
  syncDesktopTitleBarTheme();
}

function syncDesktopTitleBarTheme() {
  const setTitleBarTheme = window.forklineDesktop?.setTitleBarTheme;
  if (typeof setTitleBarTheme !== "function") return;
  const styles = getComputedStyle(document.documentElement);
  setTitleBarTheme({
    color: styles.getPropertyValue("--topbar").trim(),
    symbolColor: styles.getPropertyValue("--text").trim(),
  });
}

function toggleTheme() {
  const currentIndex = themeCatalog.findIndex((item) => item.id === state.theme);
  applyTheme(themeCatalog[(currentIndex + 1 + themeCatalog.length) % themeCatalog.length].id);
  if (typeof state !== "undefined" && state.data) {
    if (typeof renderBranches === "function") renderBranches();
    if (typeof renderCommits === "function") renderCommits({ inspector: "never" });
  }
  if (state.selectedTab === "settings") renderInspector();
}

function refreshThemeLocale() {
  const current = themeCatalog.find((item) => item.id === state.theme) || themeCatalog[0];
  const currentIndex = themeCatalog.indexOf(current);
  const next = themeCatalog[(currentIndex + 1) % themeCatalog.length];
  const themeLabel = els.themeToggle?.querySelector?.(".theme-toggle-label");
  if (themeLabel) themeLabel.textContent = t(current.label);
  if (els.themeToggle) {
    els.themeToggle.title = t("当前配色：{current}；点击切换到：{next}", { current: t(current.label), next: t(next.label) });
  }
}

function decorateCommandHints(root = document) {
  const hints = [];
  if (root?.matches?.(".mini-btn > .command-hint")) hints.push(root);
  root?.querySelectorAll?.(".mini-btn > .command-hint").forEach((hint) => hints.push(hint));
  hints.forEach((hint) => {
    const button = hint.parentElement;
    const command = String(hint.textContent || "").trim();
    if (!button?.classList?.contains("mini-btn") || !command) return;
    const currentTitle = String(button.getAttribute("title") || "").trim();
    if (!currentTitle) {
      button.setAttribute("title", command);
      return;
    }
    if (!currentTitle.toLowerCase().includes(command.toLowerCase())) {
      button.setAttribute("title", `${currentTitle}\n${command}`);
    }
  });
}

function initCommandHints() {
  decorateCommandHints(document);
  const observer = new MutationObserver((records) => {
    records.forEach((record) => {
      record.addedNodes.forEach((node) => {
        if (node?.nodeType === 1) decorateCommandHints(node);
      });
    });
  });
  observer.observe(document.body, { childList: true, subtree: true });
  return observer;
}

function resetLayoutPreferences() {
  [
    ["forkline-sidebar-w", "--sidebar-w"],
    ["forkline-inspector-w", "--inspector-w"],
    ["forkline-stage-h", "--stage-h"],
  ].forEach(([store, variable]) => {
    try {
      (window.ForklinePreferenceStorage?.storage || localStorage).removeItem(store);
    } catch {
    }
    document.documentElement.style.removeProperty(variable);
  });
  try {
    (window.ForklinePreferenceStorage?.storage || localStorage).removeItem(historyColumnStorageKey);
  } catch {
  }
  historyColumnPreferences = {};
  (window.ForklinePreferenceStorage?.storage || localStorage).removeItem("forkline-stage-columns");
  ["--stage-worktree-w", "--stage-index-w", "--stage-commit-w"].forEach((variable) => document.documentElement.style.removeProperty(variable));
  Object.values(historyColumnVariables).forEach((variable) => document.querySelector(".history").style.removeProperty(variable));
  if (typeof scheduleCommitViewportRender === "function") scheduleCommitViewportRender();
  if (typeof scheduleCommitGraphResize === "function") scheduleCommitGraphResize();
  toast(t("布局已恢复默认"));
  renderInspector();
}

function beginResizeDrag(event, handle, update, finish) {
  event.preventDefault();
  handle.setPointerCapture?.(event.pointerId);
  document.body.classList.add("resizing");
  let frame = 0;
  let latest = null;
  const flush = () => {
    frame = 0;
    if (!latest) return;
    const input = latest;
    latest = null;
    update(input);
  };
  const move = (input) => {
    latest = input;
    if (!frame) frame = window.requestAnimationFrame(flush);
  };
  const stop = (input) => {
    if (frame) window.cancelAnimationFrame(frame);
    if (input?.type === "pointerup") latest = input;
    flush();
    document.body.classList.remove("resizing");
    document.removeEventListener("pointermove", move);
    document.removeEventListener("pointerup", stop);
    document.removeEventListener("pointercancel", stop);
    finish();
  };
  document.addEventListener("pointermove", move);
  document.addEventListener("pointerup", stop, { once: true });
  document.addEventListener("pointercancel", stop, { once: true });
}

function initLayoutResizers() {
  const root = document.documentElement;
  const configs = {
    sidebar: { varName: "--sidebar-w", store: "forkline-sidebar-w", preferred: 240, min: 120, max: () => layoutMax("sidebar"), axis: "x", sign: 1 },
    inspector: { varName: "--inspector-w", store: "forkline-inspector-w", preferred: 340, min: 160, max: () => layoutMax("inspector"), axis: "x", sign: -1 },
    stage: { varName: "--stage-h", store: "forkline-stage-h", preferred: 300, min: 120, max: () => layoutMax("stage"), axis: "y", sign: -1 },
  };
  document.querySelectorAll("[data-resizer]").forEach((handle) => {
    const config = configs[handle.dataset.resizer];
    if (!config) return;
    handle.addEventListener("pointerdown", (event) => {
      if (event.button > 0) return;
      const startPoint = config.axis === "x" ? event.clientX : event.clientY;
      const startSize = numericCssVar(config.varName);
      const max = configMax(config);
      const grid = document.querySelector(config.axis === "y" ? ".main" : ".workspace");
      const property = config.axis === "y" ? "grid-template-rows" : "grid-template-columns";
      const tracks = getComputedStyle(grid).getPropertyValue(property).split(" ");
      const track = config.axis === "y" ? 2 : handle.dataset.resizer === "sidebar" ? 0 : 4;
      tracks[config.axis === "y" ? 1 : 2] = "minmax(0, 1fr)";
      let current = startSize;
      beginResizeDrag(event, handle, (input) => {
        const point = config.axis === "x" ? input.clientX : input.clientY;
        const next = clamp(startSize + (point - startPoint) * config.sign, config.min, max);
        if (next === current) return;
        current = next;
        tracks[track] = `${next}px`;
        grid.style.setProperty(property, tracks.join(" "));
        if (config.axis === "y" && typeof scheduleCommitViewportRender === "function") scheduleCommitViewportRender();
      }, () => {
        root.style.setProperty(config.varName, `${current}px`);
        grid.style.removeProperty(property);
        (window.ForklinePreferenceStorage?.storage || localStorage).setItem(config.store, String(current));
        applyHistoryColumnPreferences();
      });
    });
  });
  window.addEventListener("resize", () => clampLayoutVars(configs));
  clampLayoutVars(configs);
  initHistoryColumnResizers();
  initStageColumnResizers();
}

function initStageColumnResizers() {
  const stage = document.querySelector(".stage");
  if (!stage) return;
  const variables = ["--stage-worktree-w", "--stage-index-w", "--stage-commit-w"];
  const storage = window.ForklinePreferenceStorage?.storage || localStorage;
  const apply = (widths) => widths.forEach((width, index) => {
    document.documentElement.style.setProperty(variables[index], `${width}fr`);
  });
  try {
    const stored = JSON.parse(storage.getItem("forkline-stage-columns") || "null");
    if (Array.isArray(stored) && stored.length === 3 && stored.every((width) => Number.isFinite(width) && width > 0)) apply(stored);
  } catch {}
  stage.querySelectorAll("[data-stage-resizer]").forEach((handle) => {
    const sizes = () => [...stage.querySelectorAll(":scope > .changes, :scope > .commit-form")].map((panel) => panel.getBoundingClientRect().width);
    const resize = (widths, delta, preview = false) => {
      const index = Number(handle.dataset.stageResizer);
      const pair = widths[index] + widths[index + 1];
      const next = [...widths];
      next[index] = clamp(widths[index] + delta, 100, pair - 100);
      next[index + 1] = pair - next[index];
      if (preview) stage.style.gridTemplateColumns = next.map((width) => `minmax(100px, ${width}fr)`).join(" 5px ");
      else apply(next);
      return next;
    };
    handle.addEventListener("pointerdown", (event) => {
      if (event.button !== 0) return;
      event.preventDefault();
      const widths = sizes();
      const startX = event.clientX;
      let next = widths;
      beginResizeDrag(event, handle, (input) => {
        next = resize(widths, input.clientX - startX, true);
      }, () => {
        apply(next);
        stage.style.removeProperty("grid-template-columns");
        storage.setItem("forkline-stage-columns", JSON.stringify(next));
      });
    });
    handle.addEventListener("keydown", (event) => {
      if (!["ArrowLeft", "ArrowRight"].includes(event.key)) return;
      event.preventDefault();
      storage.setItem("forkline-stage-columns", JSON.stringify(resize(sizes(), event.key === "ArrowRight" ? 8 : -8)));
    });
  });
}

function initHistoryColumnResizers() {
  const handles = [...document.querySelectorAll("[data-history-resizer]")].filter((handle) => handle.dataset.historyResizer);
  if (!handles.length) return;
  historyColumnPreferences = loadHistoryColumnPreferences();
  applyHistoryColumnPreferences();
  handles.forEach((handle) => {
    handle.addEventListener("pointerdown", (event) => beginHistoryColumnResize(event, handle));
    handle.addEventListener("keydown", (event) => resizeHistoryColumnFromKeyboard(event, handle));
  });
  window.addEventListener("resize", applyHistoryColumnPreferences);
}

function beginHistoryColumnResize(event, handle) {
  if (event.button > 0) return;
  const boundary = historyResizeBoundary(handle);
  if (!boundary) return;
  const startX = event.clientX;
  const leftName = boundary.left.dataset.historyColumn;
  const leftWidth = boundary.left.getBoundingClientRect().width;
  const limit = historyColumnLimit(leftName);
  freezeVisibleHistoryColumnWidths(boundary.cells);
  beginResizeDrag(event, handle, (input) => {
    updateHistoryColumnPreference(leftName, clamp(leftWidth + input.clientX - startX, limit.min, limit.max));
  }, saveHistoryColumnPreferences);
}

function resizeHistoryColumnFromKeyboard(event, handle) {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  const boundary = historyResizeBoundary(handle);
  if (!boundary) return;
  event.preventDefault();
  freezeVisibleHistoryColumnWidths(boundary.cells);
  resizeHistoryBoundary(
    boundary.left.dataset.historyColumn,
    boundary.right.dataset.historyColumn,
    boundary.left.getBoundingClientRect().width,
    boundary.right.getBoundingClientRect().width,
    event.key === "ArrowRight" ? 8 : -8
  );
  saveHistoryColumnPreferences();
}

function historyResizeBoundary(handle) {
  const left = handle.closest?.("[data-history-column]");
  const cells = visibleHistoryColumnCells();
  const index = cells.indexOf(left);
  if (!left || index < 0 || index >= cells.length - 1) return null;
  return { cells, left, right: cells[index + 1] };
}

function visibleHistoryColumnCells() {
  return [...document.querySelectorAll(".history-head > [data-history-column]")]
    .filter((cell) => getComputedStyle(cell).display !== "none");
}

function freezeVisibleHistoryColumnWidths(cells = visibleHistoryColumnCells()) {
  const widths = cells.map((cell) => [cell.dataset.historyColumn, Math.round(cell.getBoundingClientRect().width)]);
  widths.forEach(([name, width]) => {
    if (!historyColumnVariables[name]) return;
    historyColumnPreferences[name] = width;
    setHistoryColumnWidth(name, width);
  });
}

function resizeHistoryBoundary(leftName, rightName, leftWidth, rightWidth, delta) {
  if (!historyColumnVariables[leftName]) return;
  const limit = historyColumnLimit(leftName);
  updateHistoryColumnPreference(leftName, clamp(leftWidth + delta, limit.min, limit.max));
}

function updateHistoryColumnPreference(name, width) {
  const next = Math.round(width);
  if (historyColumnPreferences[name] === next) return;
  historyColumnPreferences[name] = next;
  setHistoryColumnWidth(name, next);
}

function setHistoryColumnWidth(name, width) {
  const variable = historyColumnVariables[name];
  if (variable) document.querySelector(".history").style.setProperty(variable, `${Math.round(width)}px`);
  if (name === "graph" && typeof scheduleCommitGraphResize === "function") scheduleCommitGraphResize();
}

function applyHistoryColumnPreferences() {
  const entries = Object.entries(historyColumnPreferences).filter(([name, width]) => historyColumnVariables[name] && Number.isFinite(width));
  if (!entries.length) return;
  entries.forEach(([name, width]) => {
    const limit = historyColumnLimit(name);
    setHistoryColumnWidth(name, clamp(width, limit.min, limit.max));
  });
}

function historyColumnLimit(name) {
  if (name === "graph") return { min: historyGraphMinimumWidth(), max: Infinity };
  if (name === "message") return { min: historyMessageMinimumWidth(), max: Infinity };
  return { min: 56, max: Infinity };
}

function historyGraphMinimumWidth() {
  const history = document.querySelector(".history");
  const value = Number.parseFloat(getComputedStyle(history || document.documentElement).getPropertyValue("--graph-w"));
  return Math.max(96, value || 132);
}

function historyMessageMinimumWidth() {
  return 80;
}

function loadHistoryColumnPreferences() {
  try {
    const parsed = JSON.parse((window.ForklinePreferenceStorage?.storage || localStorage).getItem(historyColumnStorageKey) || "{}");
    return Object.fromEntries(Object.entries(parsed).filter(([name, width]) => historyColumnVariables[name] && Number.isFinite(width)));
  } catch {
    return {};
  }
}

function saveHistoryColumnPreferences() {
  (window.ForklinePreferenceStorage?.storage || localStorage).setItem(historyColumnStorageKey, JSON.stringify(historyColumnPreferences));
}

function clampLayoutVars(configs) {
  Object.values(configs).forEach((config) => {
    const next = clamp(preferredLayoutSize(config), config.min, configMax(config));
    document.documentElement.style.setProperty(config.varName, `${next}px`);
  });
}

function preferredLayoutSize(config) {
  const storedValue = (window.ForklinePreferenceStorage?.storage || localStorage).getItem(config.store);
  const stored = Number(storedValue);
  return storedValue !== null && Number.isFinite(stored) ? stored : config.preferred;
}

function layoutMax(kind) {
  const width = window.innerWidth || 1160;
  const height = window.innerHeight || 760;
  const sidebar = numericCssVar("--sidebar-w") || 240;
  const inspector = numericCssVar("--inspector-w") || 340;
  if (portraitWorkspaceActive()) {
    if (kind === "sidebar") return Math.max(120, width - 7 - 240);
    if (kind === "inspector") return Math.max(160, width - 28);
  }
  const resizers = 14;
  const mainMin = 240;
  if (kind === "sidebar") return Math.max(120, width - inspector - resizers - mainMin);
  if (kind === "inspector") return Math.max(160, width - sidebar - resizers - mainMin);
  if (kind === "stage") return Math.max(120, height - 220);
  return 520;
}

function portraitWorkspaceActive() {
  return typeof window.matchMedia === "function"
    && window.matchMedia("(orientation: portrait) and (max-width: 1600px)").matches;
}

function configMax(config) {
  return typeof config.max === "function" ? config.max() : config.max;
}

function numericCssVar(name) {
  return Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue(name)) || 0;
}

function clamp(value, min, max) {
  return Math.max(min, Math.min(max, value));
}

function initials(name) {
  const parts = String(name || "?").trim().split(/[\s._-]+/).filter(Boolean);
  if (parts.length >= 2) return escapeHtml((parts[0][0] + parts[1][0]).toUpperCase());
  return escapeHtml(parts[0]?.slice(0, 2).toUpperCase() || "?");
}

function escapeHtml(value) {
  return String(value ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#039;");
}

function escapeAttr(value) {
  return escapeHtml(value).replaceAll("\n", " ");
}

function dismissToast() {
  clearTimeout(toast.timer);
  toast.timer = 0;
  els.toast.classList.remove("show");
  els.toast.setAttribute("aria-hidden", "true");
  if (els.toastClose) els.toastClose.disabled = true;
}

function renderDesktopStatus() {
  const status = document.getElementById("desktopStatus");
  if (!status) return;
  const repo = state.data?.repo;
  const operations = state.data?.runningOperations || [];
  const activity = operations.length ? t(operations[0].label || "Git 操作") : t("就绪");
  status.textContent = repo ? `${repo.name} · ${repo.branch} | ${t("{count} 个更改", { count: state.data?.workingFiles?.length || 0 })} | ${activity}` : t("未打开仓库");
  status.title = repo?.path || "";
}

function toast(message) {
  const text = String(message || "");
  if (els.toastMessage) {
    els.toastMessage.textContent = text;
  } else {
    els.toast.textContent = text;
  }
  if (els.toastClose) {
    const label = typeof t === "function" ? t("关闭提示") : "关闭提示";
    els.toastClose.disabled = false;
    els.toastClose.title = label;
    els.toastClose.setAttribute("aria-label", label);
  }
  els.toast.setAttribute("aria-hidden", "false");
  els.toast.classList.add("show");
  clearTimeout(toast.timer);
  const duration = clamp(2200 + text.length * 45, 2600, text.includes("\n") ? 16000 : 7600);
  toast.timer = setTimeout(dismissToast, duration);
}

