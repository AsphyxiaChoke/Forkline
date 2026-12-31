(() => {
  "use strict";
  if (window !== window.top) return;
  const fetchAsset = window.fetch.bind(window);
  function localize(data, locale) {
    /* 响应本地化 */
    return localizeResponseData(data, locale);
  }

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
      data = await window.__TAURI_INTERNALS__.invoke("repository_request", { request });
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
