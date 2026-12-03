// @ts-check
/* Unified Trust Badge banner renderer shared by EQ and Universal Pulse workbenches. */
'use strict';

window.FyWorkflowTrust = (() => {
  /**
   * @param {unknown} v
   * @returns {string}
   */
  function localEsc(v) {
    const cfg = /** @type {any} */ (window).FyWorkflowConfig;
    if (cfg && typeof cfg.esc === 'function') {
      return cfg.esc(v);
    }
    const map = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
    return String(v ?? '').replace(/[&<>"']/g, c => map[/** @type {keyof typeof map} */ (c)] || c);
  }

  /**
   * @param {string} [elementId]
   * @returns {void}
   */
  function clearTrustBadgeBar(elementId = 'trust-badge-bar') {
    const bar = document.getElementById(elementId);
    if (!bar) return;
    bar.hidden = true;
    bar.textContent = '';
    bar.className = 'trust-badge-bar';
  }

  /**
   * @param {any} data
   * @param {string} [elementId]
   * @returns {void}
   */
  function renderTrustBadgeBar(data, elementId = 'trust-badge-bar') {
    const bar = document.getElementById(elementId);
    if (!bar) return;
    const tb = data && (data.trust_badge || data.entry?.record?.['fylite:trust_badge']);
    if (tb && tb.schema === 'fylite.trust-badge/1') {
      const st = String(tb.status || 'caution');
      bar.className = `trust-badge-bar ${st === 'verified' ? 'is-ok' : (st === 'degraded' ? 'is-bad' : 'is-warn')}`;
      const conservedText = tb.conservation?.conserved === true
        ? '守恒通过'
        : (tb.conservation?.conserved === false ? '守恒未过' : '未提供');
      const domText = tb.domain?.extrapolation_flag ? '外推警告' : '域内有效';
      const bm = String(tb.benchmark?.revalidation_commit || tb.benchmark?.reference_kernel_commit || '').slice(0, 12);
      bar.innerHTML =
        `<span class="trust-pill">${localEsc(st.toUpperCase())}</span>`
        + `<span>schema: <code>${localEsc(tb.schema)}</code></span>`
        + `<span>· 层: <strong>${localEsc(tb.tier || '-')}</strong></span>`
        + `<span>· ${localEsc(conservedText)}</span>`
        + `<span>· ${localEsc(domText)}</span>`
        + (bm ? `<span>· benchmark: <code>${localEsc(bm)}</code></span>` : '');
      bar.hidden = false;
      return;
    }
    bar.className = 'trust-badge-bar is-warn';
    const same = Boolean(data?.reference?.same_recipe);
    bar.innerHTML =
      '<span class="trust-pill">CAUTION</span>'
      + '<span>EQ 逆向平衡报告 · 实验资格未通过验收</span>'
      + `<span>· ${localEsc(same ? '相同配方参考对比' : '参数已变化（非同条件验收）')}</span>`;
    bar.hidden = false;
  }

  return {
    clearTrustBadgeBar,
    renderTrustBadgeBar,
  };
})();
