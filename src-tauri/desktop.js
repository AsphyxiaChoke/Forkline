(() => {
  "use strict";
  if (window !== window.top) return;

  const fetchAsset = window.fetch.bind(window);
  const originalOpen = typeof window.open === "function" ? window.open.bind(window) : null;
  const ZOOM_FACTORS = Object.freeze([0.75, 0.8, 0.9, 1, 1.1]);
  const FILE_EDITOR_THEMES = new Set(["dark", "light", "graphite", "forest", "rose", "contrast"]);

  function invoke(cmd, args) {
    return window.__TAURI_INTERNALS__.invoke(cmd, args);
  }

  function currentWindowLabel() {
    return window.__TAURI_INTERNALS__?.metadata?.currentWindow?.label || "main";
  }

  function fileEditorTheme(value) {
    const theme = String(value || "").trim().toLowerCase();
    return FILE_EDITOR_THEMES.has(theme) ? theme : "";
  }

  function normalizeOpenFileEditorPayload(value) {
    if (!value || typeof value !== "object" || Array.isArray(value)) return null;
    const source = value.source === "commit" ? "commit" : value.source === "worktree" ? "worktree" : "";
    const file = String(value.file || "");
    const rawTheme = String(value.theme || "").trim();
    const theme = fileEditorTheme(rawTheme);
    if (!source || !file || file.includes("\0")) return null;
    if (rawTheme && !theme) return null;
    return {
      file,
      previousFile: String(value.previousFile || ""),
      source,
      commit: String(value.commit || ""),
      theme,
    };
  }

  // 通过 Tauri v2 event plugin 订阅受限窗口事件并返回标准 unsubscribe 函数；onReady 在注册完成后触发。
  function listenWindowEvent(eventName, onPayload, onReady) {
    let disposed = false;
    let eventId = null;
    const callbackId = window.__TAURI_INTERNALS__.transformCallback((event) => {
      if (!disposed) onPayload(event?.payload);
    });
    const target = { kind: "AnyLabel", label: currentWindowLabel() };
    invoke("plugin:event|listen", { event: eventName, target, handler: callbackId })
      .then((id) => {
        if (disposed) {
          window.__TAURI_EVENT_PLUGIN_INTERNALS__?.unregisterListener?.(eventName, id);
          void invoke("plugin:event|unlisten", { event: eventName, eventId: id }).catch(() => {});
          window.__TAURI_INTERNALS__.unregisterCallback(callbackId);
        } else {
          eventId = id;
          if (typeof onReady === "function") onReady();
        }
      })
      .catch(() => {
        window.__TAURI_INTERNALS__.unregisterCallback(callbackId);
      });

    return () => {
      if (disposed) return;
      disposed = true;
      if (eventId !== null) {
        const id = eventId;
        eventId = null;
        window.__TAURI_EVENT_PLUGIN_INTERNALS__?.unregisterListener?.(eventName, id);
        void invoke("plugin:event|unlisten", { event: eventName, eventId: id }).catch(() => {});
      }
      window.__TAURI_INTERNALS__.unregisterCallback(callbackId);
    };
  }

  function localize(data, locale) {
    /* 响应本地化 */
    return localizeResponseData(data, locale);
  }

  // 挂载与 Electron preload 契约 100% 对等的桌面桥接（Batch 1 + Batch 2 + Batch 3 共 21/21 项全闭环）。
  const desktopBridge = Object.freeze({
    zoomFactors: ZOOM_FACTORS,
    getZoomFactor: () => invoke("desktop_zoom_get"),
    setZoomFactor: (value) => {
      const numeric = Number(value);
      return invoke("desktop_zoom_set", { value: Number.isFinite(numeric) ? numeric : 0.9 });
    },
    setTitleBarTheme: (value) => {
      const color = typeof value?.color === "string" ? value.color : null;
      const symbolColor = typeof value?.symbolColor === "string" ? value.symbolColor : null;
      void invoke("desktop_titlebar_theme", { color, symbolColor }).catch(() => {});
    },
    reportRecoveryState: (value) => {
      if (currentWindowLabel() !== "main") return;
      void invoke("desktop_recovery_state_report", {
        value: value && typeof value === "object" ? value : {},
      }).catch(() => {});
    },
    saveRecoveryDraft: (value) =>
      currentWindowLabel() === "main"
        ? invoke("desktop_recovery_draft_save", { value: value ?? null })
        : Promise.resolve(false),
    readRecoveryDraft: () =>
      currentWindowLabel() === "main"
        ? invoke("desktop_recovery_draft_read")
        : Promise.resolve(null),
    readRecentRepositories: () => invoke("desktop_recent_repositories_read"),
    writeRecentRepositories: (value) => {
      if (currentWindowLabel() !== "main") return Promise.resolve([]);
      return invoke("desktop_recent_repositories_write", {
        value: Array.isArray(value) ? value : [],
      });
    },
    readPreferences: () => invoke("desktop_preferences_read"),
    writePreference: (key, value) => {
      if (currentWindowLabel() !== "main") return Promise.resolve(true);
      return invoke("desktop_preferences_write", { key: String(key || ""), value: String(value) });
    },
    removePreference: (key) => {
      if (currentWindowLabel() !== "main") return Promise.resolve(true);
      return invoke("desktop_preferences_remove", { key: String(key || "") });
    },
    getInstallerUpdateState: () => invoke("desktop_updater_state"),
    checkInstallerUpdate: () => invoke("desktop_updater_check"),
    installInstallerUpdate: (version) =>
      invoke("desktop_updater_install", { version: String(version || "") }),
    openFileEditorWindow: (file, previousFile, source, commit, theme) =>
      invoke("desktop_file_editor_open", {
        request: {
          file: String(file || ""),
          previousFile: String(previousFile || ""),
          source: source === "commit" ? "commit" : "worktree",
          commit: String(commit || ""),
          theme: fileEditorTheme(theme),
        },
      }),
    closeFileEditorWindow: () => invoke("desktop_file_editor_close"),
    onOpenFileEditor: (handler) => {
      if (typeof handler !== "function") return () => {};
      let disposed = false;
      const deliver = (payload) => {
        if (disposed) return;
        const normalized = normalizeOpenFileEditorPayload(payload);
        if (normalized) handler(normalized);
      };
      const unlisten = listenWindowEvent("forkline:file-editor:open-context", deliver, () => {
        if (disposed) return;
        void invoke("desktop_file_editor_take_pending")
          .then((pending) => {
            if (!disposed && pending) deliver(pending);
          })
          .catch(() => {});
      });
      return () => {
        if (disposed) return;
        disposed = true;
        unlisten();
      };
    },
    onFileEditorCloseRequested: (handler) => {
      if (typeof handler !== "function") return () => {};
      return listenWindowEvent("forkline:file-editor:close-requested", () => handler());
    },
    onInstallerUpdateState: (handler) => {
      if (typeof handler !== "function") return () => {};
      let disposed = false;
      const deliver = (state) => {
        if (disposed) return;
        handler(state && typeof state === "object" ? { ...state } : null);
      };
      const unlisten = listenWindowEvent("forkline:installer-update:state", deliver);
      if (currentWindowLabel() === "main") {
        void invoke("desktop_updater_state")
          .then((current) => {
            if (!disposed && current && typeof current === "object") deliver(current);
          })
          .catch(() => {});
      }
      return () => {
        if (disposed) return;
        disposed = true;
        unlisten();
      };
    },
    onOpenRepository: (handler) => {
      if (typeof handler !== "function") return () => {};
      let disposed = false;
      const deliver = (repository) => {
        if (disposed) return;
        const target = typeof repository === "string" ? repository.trim() : "";
        if (target) handler(target);
      };
      // 事件监听完成注册后再拉取待打开仓库，彻底消除 repo_listener_ready 竞态窗口。
      const unlisten = listenWindowEvent("forkline:open-repository", deliver, () => {
        if (disposed || currentWindowLabel() !== "main") return;
        void invoke("take_pending_repository")
          .then((pending) => {
            if (!disposed && pending) deliver(pending);
          })
          .catch(() => {});
      });
      return () => {
        if (disposed) return;
        disposed = true;
        unlisten();
      };
    },
  });

  Object.defineProperty(window, "forklineDesktop", {
    value: desktopBridge,
    writable: false,
    configurable: false,
    enumerable: true,
  });

  // 键盘缩放快捷键（Ctrl+- / Ctrl+= / Ctrl+0）同步持久化并联动主窗与独立编辑器窗。
  window.addEventListener("keydown", (event) => {
    if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
    const key = String(event.key || "").toLowerCase();
    let direction = null;
    if (key === "-" || key === "_" || key === "subtract") direction = -1;
    else if (key === "=" || key === "+" || key === "add") direction = 1;
    else if (key === "0") direction = 0;
    if (direction === null) return;
    event.preventDefault();
    void invoke("desktop_zoom_step", { direction })
      .then((applied) => {
        if (typeof window.state === "object" && window.state) {
          window.state.desktopZoom = Number(applied);
          if (window.state.selectedTab === "settings" && typeof window.renderInspector === "function") {
            window.renderInspector();
          }
        }
        window.dispatchEvent(new Event("resize"));
      })
      .catch(() => {});
  }, true);

  // 外链通过 Rust 严格白名单（仅 http/https）交系统默认浏览器打开，避免前端误报弹窗被拦截。
  window.open = (target, name, features) => {
    const raw = String(target || "").trim();
    if (/^https?:\/\//i.test(raw)) {
      try {
        const parsed = new URL(raw);
        if ((parsed.protocol === "http:" || parsed.protocol === "https:") && parsed.origin !== location.origin) {
          void invoke("open_external_url", { url: parsed.href }).catch(() => {});
          return { opener: null, closed: false, close() {}, focus() {} };
        }
      } catch {}
    }
    return originalOpen ? originalOpen(target, name, features) : null;
  };

  // 同源业务请求直接进入桌面命令，静态资源继续走 WebView2。
  window.fetch = async (input, options = {}) => {
    const url = new URL(input instanceof Request ? input.url : input, location.href);
    if (url.origin !== location.origin || !url.pathname.startsWith("/api/")) {
      return fetchAsset(input, options);
    }
    const headers = new Headers(options.headers);
    const locale = headers.get("X-Forkline-Locale") || "zh-CN";
    let repo = headers.get("X-Forkline-Repo-Path") || "";
    let data;
    try {
      if (repo.startsWith("v1:")) repo = decodeURIComponent(repo.slice(3));
      const request = {
        path: url.pathname, method: options.method || "GET", repo,
        query: Object.fromEntries(url.searchParams),
        body: options.body ? JSON.parse(options.body) : {},
      };
      data = await invoke("repository_request", { request });
    } catch (error) {
      data = { error: error instanceof URIError ? "页面仓库上下文编码无效。请刷新页面后再试。" : String(error?.message || error) };
    }
    await window.ForklineI18nLoader.ensure(locale);
    return Response.json(localize(data, locale), { status: data?.error ? 400 : 200 });
  };

  document.addEventListener("DOMContentLoaded", () => {
    const style = document.createElement("style");
    style.textContent = `/* 桌面样式 */`;
    document.head.append(style);
  }, { once: true });
})();
