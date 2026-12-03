// @ts-check
/* Configurable API prefix, DOM helpers, formatting utilities, and state labels for FyLite workflow UI. */
'use strict';

window.FyWorkflowConfig = (() => {
  /** @type {any} */
  const globalCfg = /** @type {any} */ (window).FYLITE_EQ_CONFIG || {};
  const apiPrefix = String(globalCfg.apiPrefix || '/fylite/eq/api/workflow/');
  const infoEndpoint = String(globalCfg.infoEndpoint || '/fylite/eq/api/info');
  const catalogUrl = String(globalCfg.catalogUrl || 'ui/workflows.json?v=pipeline11');

  /** @type {Record<string, string>} */
  const states = {
    waiting_review: '待审阅',
    rejected: '用户退回',
    pending: '未开始',
    running: '运行中',
    completed: '已完成',
    reused: '复用上游',
    failed: '失败',
    skipped: '本计划未选',
    starting: '启动中',
    cancelled: '已取消',
    converged: '收敛',
    not_converged: '未收敛',
    not_assessed: '未判定',
  };

  /**
   * @param {string} id
   * @returns {any}
   */
  function byId(id) {
    return document.getElementById(id);
  }

  /**
   * @param {unknown} v
   * @returns {string}
   */
  function esc(v) {
    const map = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
    return String(v ?? '').replace(/[&<>"']/g, c => map[/** @type {keyof typeof map} */ (c)] || c);
  }

  /**
   * @param {unknown} v
   * @returns {string}
   */
  function fmt(v) {
    return typeof v === 'number' ? Number(v).toPrecision(6) : String(v ?? '—');
  }

  /**
   * @param {string[]} headers
   * @param {unknown[][]} rows
   * @returns {string}
   */
  function table(headers, rows) {
    const head = headers.map(x => `<th>${esc(x)}</th>`).join('');
    const body = rows.map(r => `<tr>${r.map(v => `<td>${esc(fmt(v))}</td>`).join('')}</tr>`).join('');
    return `<table><thead><tr>${head}</tr></thead><tbody>${body}</tbody></table>`;
  }

  /**
   * @param {() => string} getToken
   * @param {string} [prefixOverride]
   */
  function createApi(getToken, prefixOverride) {
    const base = prefixOverride || apiPrefix;
    /**
     * @param {string} route
     * @param {unknown} [body]
     * @returns {Promise<any>}
     */
    return async function api(route, body) {
      /** @type {RequestInit} */
      const init = body === undefined
        ? {}
        : {
            method: 'POST',
            headers: {
              'Content-Type': 'application/json',
              'X-FyLite-Token': getToken(),
            },
            body: JSON.stringify(body),
          };
      const resp = await fetch(base + route, init);
      const data = await resp.json();
      if (!resp.ok) {
        throw Error(data.error || String(resp.status));
      }
      return data;
    };
  }

  /**
   * @param {string} route
   * @param {() => { caseId: string | null, runId: string | null }} getContext
   * @param {Record<string, string>} [extra]
   * @returns {string}
   */
  function query(route, getContext, extra = {}) {
    const ctx = getContext();
    return `${route}?${new URLSearchParams({
      case_id: String(ctx.caseId || ''),
      run_id: String(ctx.runId || ''),
      ...extra,
    })}`;
  }

  return {
    apiPrefix,
    infoEndpoint,
    catalogUrl,
    states,
    byId,
    esc,
    fmt,
    table,
    createApi,
    query,
  };
})();
