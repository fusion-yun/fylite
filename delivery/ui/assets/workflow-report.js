// @ts-check
/* Result clearing and report rendering helpers for the EQ workflow workbench. */
'use strict';

window.FyWorkflowReport = (() => {
  /**
   * @param {{
   *   runId: string | null,
   *   byId: (id: string) => any,
   *   clearTrustBadgeBar: () => void,
   * }} ctx
   */
  function clearResult(ctx) {
    ctx.clearTrustBadgeBar();
    const analysisPanel = ctx.byId('analysis-panel');
    if (analysisPanel) analysisPanel.replaceChildren();
    for (const id of ['metrics', 'diagnostics', 'pf', 'comparison', 'download']) {
      const node = ctx.byId(id);
      if (node) node.replaceChildren();
    }
    const ident = ctx.byId('result-identity');
    if (ident) {
      ident.textContent = ctx.runId
        ? `当前运行 ${ctx.runId}：尚未读取结果。`
        : '请选择一次运行。';
    }
  }

  /**
   * @param {{
   *   getRunId: () => string | null,
   *   getLastRun: () => any,
   *   getCaseDoc: () => any,
   *   api: (route: string, body?: unknown) => Promise<any>,
   *   query: (route: string, extra?: Record<string, string>) => string,
   *   prefix: string,
   *   byId: (id: string) => any,
   *   esc: (v: unknown) => string,
   *   fmt: (v: unknown) => string,
   *   table: (headers: string[], rows: unknown[][]) => string,
   *   renderTrustBadgeBar: (data: any) => void,
   *   clearTrustBadgeBar: () => void,
   *   onError: (err: unknown) => void,
   * }} ctx
   * @returns {Promise<void>}
   */
  async function loadReport(ctx) {
    const runId = ctx.getRunId();
    const lastRun = ctx.getLastRun();
    const caseDoc = ctx.getCaseDoc();
    clearResult({
      runId,
      byId: ctx.byId,
      clearTrustBadgeBar: ctx.clearTrustBadgeBar,
    });
    if (!runId || !['completed', 'reused'].includes(lastRun?.status?.steps?.report?.state)) {
      ctx.byId('result-identity').textContent =
        `${runId}：尚无结果检查产物，请完成读取、处理和输入检查后生成分析结果。`;
      return;
    }
    const id = runId;
    const d = await ctx.api(ctx.query('analysis'));
    if (id !== ctx.getRunId()) return;

    const panel = ctx.byId('analysis-panel');
    /** @type {any} */ (window).renderAnalysis(d, panel);

    const compareHost = document.createElement('section');
    compareHost.className = 'run-comparator';
    panel.append(compareHost);
    /** @type {any} */ (window).FyScientificTasks.comparison(compareHost).catch(ctx.onError);

    ctx.renderTrustBadgeBar(d);
    ctx.byId('result-identity').textContent =
      `${id} · 输入修订 ${lastRun.snapshot.revision}；当前草稿修订 ${caseDoc.revision}。实验资格未通过验收。`;
    ctx.byId('metrics').innerHTML = Object.entries(d.summary)
      .map(([k, v]) => `<span class="metric">${ctx.esc(k)}<br><strong>${ctx.esc(ctx.fmt(v))}</strong></span>`)
      .join('');
    ctx.byId('diagnostics').innerHTML = ctx.table(
      ['类型', '槽位', '使用', '观测', '预测', '残差', '加权残差'],
      d.diagnostics.map((/** @type {any} */ x) => [
        x.kind,
        x.index,
        x.used_in_fit,
        x.observed,
        x.predicted,
        x.predicted - x.observed,
        x.weighted_residual,
      ]),
    );
    ctx.byId('pf').innerHTML = ctx.table(
      ['PF槽', '观测', '拟合', '变化'],
      d.pf.observed.map((/** @type {number} */ v, /** @type {number} */ i) => [
        i + 1,
        v,
        d.pf.fitted[i],
        d.pf.fitted[i] - v,
      ]),
    );
    ctx.byId('comparison').innerHTML =
      `<p>${ctx.esc(d.reference.same_recipe
        ? '相同默认配方，与旧版历史结果比较；不作为独立实验真值。'
        : '参数已变化，历史参考不是同条件验收目标。')}</p>`
      + ctx.table(['指标', '值'], Object.entries(d.reference));
    ctx.byId('download').innerHTML = ['report', 'solve', 'assemble', 'snapshot', 'native-input-identity']
      .map(n => `<a download="${n}.json" href="${ctx.esc(ctx.prefix + ctx.query('artifact', { name: `${n}.json` }))}">${ctx.esc(n)}.json</a>`)
      .join(' · ');
  }

  return {
    clearResult,
    loadReport,
  };
})();
