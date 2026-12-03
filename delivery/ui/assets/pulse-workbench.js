// @ts-check
/* Unified 0D design and 1.5D transport evolution interactive workbench. */
'use strict';

(() => {
  /** @type {any} */
  const cfg = /** @type {any} */ (window).FyWorkflowConfig;
  /** @type {any} */
  const trust = /** @type {any} */ (window).FyWorkflowTrust;
  const $ = cfg.byId;
  const esc = cfg.esc;
  const fmt = cfg.fmt;

  let pulseToken = '';
  let currentMode = '0d-design';
  /** @type {any} */
  let lastResult = null;
  /** @type {Array<{id: string, label: string, result: any}>} */
  let pinnedRuns = [];

  /** @param {string} mode */
  function setMode(mode) {
    currentMode = mode === '1.5d-evolve' ? '1.5d-evolve' : '0d-design';
    const is15d = currentMode === '1.5d-evolve';
    $('mode-tab-0d').setAttribute('aria-selected', String(!is15d));
    $('mode-tab-15d').setAttribute('aria-selected', String(is15d));
    $('pulse-mode-title').textContent = is15d ? '1.5D 输运演化参数' : '0D 放电设计参数';
    $('pulse-burnthrough-wrap').hidden = !is15d;
    if (!is15d) {
      $('pulse-burnthrough').checked = false;
    }
    if (is15d && Number($('pulse-tend').value) < 0.08) {
      $('pulse-tend').value = '0.12';
    } else if (!is15d && Number($('pulse-tend').value) > 0.2) {
      $('pulse-tend').value = '0.05';
    }
  }

  /**
   * Render interactive Plotly.js curves when vendored `window.Plotly` is loaded,
   * falling back cleanly to Canvas 2D if unavailable.
   * @param {string} canvasId
   * @param {Array<{label: string, color: string, points: number[][], dashed?: boolean}>} series
   * @param {string} xLabel
   * @param {string} yLabel
   */
  function drawSeries(canvasId, series, xLabel, yLabel) {
    const canvas = /** @type {HTMLCanvasElement | null} */ ($(canvasId));
    const plotly = /** @type {any} */ (window).Plotly;
    const host = /** @type {HTMLElement | null} */ ($(`${canvasId}-plotly`));
    if (plotly && typeof plotly.react === 'function' && host) {
      if (canvas) canvas.hidden = true;
      host.hidden = false;
      const traces = series
        .map(s => {
          const valid = s.points.filter(p => Number.isFinite(p[0]) && Number.isFinite(p[1]));
          return {
            x: valid.map(p => p[0]),
            y: valid.map(p => p[1]),
            type: 'scatter',
            mode: 'lines',
            name: s.label,
            line: { color: s.color, width: s.dashed ? 1.6 : 2.2, dash: s.dashed ? 'dash' : 'solid' },
          };
        })
        .filter(t => t.x.length > 0);
      plotly.react(
        host,
        traces,
        {
          margin: { l: 56, r: 16, t: 28, b: 44 },
          paper_bgcolor: '#ffffff',
          plot_bgcolor: '#ffffff',
          hovermode: 'x unified',
          xaxis: { title: xLabel, gridcolor: '#e2e8f0' },
          yaxis: { title: yLabel, gridcolor: '#e2e8f0' },
          legend: { orientation: 'h', y: 1.12 },
        },
        { responsive: true, displaylogo: false },
      );
      return;
    }
    if (host) host.hidden = true;
    if (!canvas) return;
    canvas.hidden = false;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    const allPts = series.flatMap(s => s.points).filter(p => Number.isFinite(p[0]) && Number.isFinite(p[1]));
    if (!allPts.length) {
      ctx.fillStyle = '#526477';
      ctx.font = '13px sans-serif';
      ctx.fillText('暂无有效数值点', 24, 36);
      return;
    }
    let xmin = Math.min(...allPts.map(p => p[0]));
    let xmax = Math.max(...allPts.map(p => p[0]));
    let ymin = Math.min(...allPts.map(p => p[1]));
    let ymax = Math.max(...allPts.map(p => p[1]));
    if (xmin === xmax) xmax = xmin + 1;
    if (ymin === ymax) ymax = ymin + 1;

    const padL = 62;
    const padR = 20;
    const padT = 32;
    const padB = 38;
    const plotW = canvas.width - padL - padR;
    const plotH = canvas.height - padT - padB;
    const X = (/** @type {number} */ x) => padL + ((x - xmin) / (xmax - xmin)) * plotW;
    const Y = (/** @type {number} */ y) => padT + plotH - ((y - ymin) / (ymax - ymin)) * plotH;

    ctx.strokeStyle = '#cbd5e1';
    ctx.lineWidth = 1;
    ctx.strokeRect(padL, padT, plotW, plotH);
    ctx.fillStyle = '#334155';
    ctx.font = '11.5px sans-serif';
    ctx.fillText(yLabel, 6, 16);
    ctx.fillText(xLabel, padL + plotW / 2 - 20, canvas.height - 8);
    ctx.fillText(ymax.toPrecision(3), 4, padT + 10);
    ctx.fillText(ymin.toPrecision(3), 4, padT + plotH);
    ctx.fillText(xmin.toPrecision(3), padL, canvas.height - 20);
    ctx.fillText(xmax.toPrecision(3), padL + plotW - 44, canvas.height - 20);

    series.forEach((s, idx) => {
      if (!s.points.length) return;
      ctx.strokeStyle = s.color;
      ctx.fillStyle = s.color;
      ctx.lineWidth = s.dashed ? 1.4 : 1.8;
      ctx.setLineDash(s.dashed ? [5, 4] : []);
      ctx.beginPath();
      s.points.forEach(([x, y], j) => {
        if (j === 0) ctx.moveTo(X(x), Y(y));
        else ctx.lineTo(X(x), Y(y));
      });
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.fillText(s.label, padL + 6 + (idx % 4) * 120, 18);
    });
  }

  /**
   * Build time-evolution traces for a pulse result.
   * @param {any} result
   * @param {string} suffix
   * @param {boolean} dashed
   * @returns {Array<{label: string, color: string, points: number[][], dashed?: boolean}>}
   */
  function buildTimeSeries(result, suffix, dashed) {
    const times = result?.summary?.time || [];
    const gq = result?.summary?.global_quantities || {};
    const ipArr = gq.ip?.value || [];
    const wthArr = gq.energy_thermal?.value || [];
    /** @type {Array<{label: string, color: string, points: number[][], dashed?: boolean}>} */
    const out = [];
    if (times.length && ipArr.length === times.length) {
      out.push({
        label: `Ip (MA)${suffix}`,
        color: dashed ? '#14b8a6' : '#0f766e',
        dashed,
        points: times.map((/** @type {number} */ t, /** @type {number} */ i) => [t, ipArr[i] / 1e6]),
      });
    }
    if (times.length && wthArr.length === times.length) {
      out.push({
        label: `W_th (MJ)${suffix}`,
        color: dashed ? '#60a5fa' : '#1d4ed8',
        dashed,
        points: times.map((/** @type {number} */ t, /** @type {number} */ i) => [t, wthArr[i] / 1e6]),
      });
    }
    return out;
  }

  /**
   * Build radial profile traces at sliceIdx (clamped to valid range).
   * @param {any} result
   * @param {number} sliceIdx
   * @param {string} suffix
   * @param {boolean} dashed
   * @returns {Array<{label: string, color: string, points: number[][], dashed?: boolean}>}
   */
  function buildProfileSeries(result, sliceIdx, suffix, dashed) {
    const cpSlices = result?.core_profiles?.profiles_1d || [];
    const eqSlices = result?.equilibrium?.time_slice || [];
    const cpIdx = cpSlices.length ? Math.max(0, Math.min(sliceIdx, cpSlices.length - 1)) : 0;
    const eqIdx = eqSlices.length ? Math.max(0, Math.min(sliceIdx, eqSlices.length - 1)) : 0;
    const cp = cpSlices[cpIdx];
    const eq = eqSlices[eqIdx]?.profiles_1d;
    /** @type {Array<{label: string, color: string, points: number[][], dashed?: boolean}>} */
    const out = [];
    const rhoCp = cp?.grid?.rho_tor_norm || [];
    const te = cp?.electrons?.temperature || [];
    const ti = cp?.t_i_average || [];
    if (rhoCp.length && te.length === rhoCp.length) {
      out.push({
        label: `Te (keV)${suffix}`,
        color: dashed ? '#f87171' : '#b91c1c',
        dashed,
        points: rhoCp.map((/** @type {number} */ r, /** @type {number} */ i) => [r, te[i] / 1e3]),
      });
    }
    if (rhoCp.length && ti.length === rhoCp.length) {
      out.push({
        label: `Ti (keV)${suffix}`,
        color: dashed ? '#fbbf24' : '#d97706',
        dashed,
        points: rhoCp.map((/** @type {number} */ r, /** @type {number} */ i) => [r, ti[i] / 1e3]),
      });
    }
    const rhoEq = eq?.rho_tor_norm || [];
    const qArr = eq?.q || [];
    if (rhoEq.length && qArr.length === rhoEq.length) {
      out.push({
        label: `q${suffix}`,
        color: dashed ? '#818cf8' : '#4338ca',
        dashed,
        points: rhoEq.map((/** @type {number} */ r, /** @type {number} */ i) => [r, qArr[i]]),
      });
    }
    return out;
  }

  /** @param {number} sliceIdx */
  function renderChartsForSlice(sliceIdx) {
    if (!lastResult) return;
    const timeSeries = buildTimeSeries(lastResult, '', false);
    pinnedRuns.forEach((pin, idx) => {
      timeSeries.push(...buildTimeSeries(pin.result, ` [对比${idx + 1}]`, true));
    });
    drawSeries('pulse-plot', timeSeries, 'time (s)', 'MA / MJ');

    const cpSlices = lastResult.core_profiles?.profiles_1d || [];
    const total = Math.max(1, cpSlices.length);
    const clamped = Math.max(0, Math.min(sliceIdx, total - 1));
    const sliceTime = cpSlices[clamped]?.time;
    $('pulse-slice-label').textContent = Number.isFinite(sliceTime)
      ? `切片 ${clamped + 1}/${total} · t=${Number(sliceTime).toFixed(4)} s`
      : `切片 ${clamped + 1}/${total}`;

    const profSeries = buildProfileSeries(lastResult, clamped, '', false);
    pinnedRuns.forEach((pin, idx) => {
      const pinLast = Math.max(0, (pin.result?.core_profiles?.profiles_1d || []).length - 1);
      profSeries.push(...buildProfileSeries(pin.result, pinLast, ` [对比${idx + 1}]`, true));
    });
    drawSeries('pulse-profile-plot', profSeries, 'rho_N', 'keV / q');
  }

  /**
   * @param {string} filename
   * @param {string} content
   * @param {string} mime
   */
  function downloadBlob(filename, content, mime) {
    const url = URL.createObjectURL(new Blob([content], { type: mime }));
    const a = document.createElement('a');
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
  }

  function updatePinStatus() {
    $('pulse-clear-pins').disabled = pinnedRuns.length === 0;
    $('pulse-pins-status').textContent = pinnedRuns.length
      ? `已固定 ${pinnedRuns.length} 条对比`
      : '';
  }

  /** @param {any} result */
  function renderResult(result) {
    lastResult = result;
    trust.renderTrustBadgeBar(result, 'trust-badge-bar');
    const rec = result.entry?.record || {};
    const sumScalars = rec['fylite:universal_summary'] || {};
    $('pulse-run-identity').textContent =
      `运行 ${result.run_id} · 目录 ${result.run_dir}`;

    const tb = result.trust_badge || rec['fylite:trust_badge'] || {};
    const cons = tb.conservation || {};
    const kpiEntries = [
      ['状态 / 层级', `${String(tb.status || '-').toUpperCase()} / ${tb.tier || '-'}`],
      ['t_end (s)', fmt(sumScalars.t_end)],
      ['Accepted Windows', fmt(sumScalars.accepted_windows)],
      ['max inventory rel', fmt(cons.max_inventory_rel ?? sumScalars.max_inventory_relative_defect)],
      ['max em rel', fmt(cons.max_em_rel ?? sumScalars.max_em_relative_defect)],
      ['Benchmark', String(tb.benchmark?.revalidation_commit || tb.benchmark?.reference_kernel_commit || '-').slice(0, 12)],
    ];
    $('pulse-kpis').innerHTML = kpiEntries
      .map(([k, v]) => `<div class="pulse-kpi"><small>${esc(k)}</small><strong>${esc(v)}</strong></div>`)
      .join('');

    const cpSlices = result.core_profiles?.profiles_1d || [];
    const maxIdx = Math.max(0, cpSlices.length - 1);
    const slider = /** @type {HTMLInputElement} */ ($('pulse-slice-slider'));
    slider.min = '0';
    slider.max = String(maxIdx);
    slider.value = String(maxIdx);
    $('pulse-slice-wrap').hidden = cpSlices.length <= 1;

    $('pulse-pin-run').disabled = false;
    $('pulse-export-csv').disabled = false;
    $('pulse-export-json').disabled = false;
    updatePinStatus();
    renderChartsForSlice(maxIdx);

    $('pulse-raw').textContent = JSON.stringify(
      {
        trust_badge: tb,
        universal_summary: sumScalars,
        startup_receipt: rec['fylite:startup_receipt'] || null,
        quench_receipt: rec['fylite:quench_receipt'] || null,
      },
      null,
      2,
    );
  }

  $('pulse-slice-slider').oninput = () => {
    renderChartsForSlice(Number(/** @type {HTMLInputElement} */ ($('pulse-slice-slider')).value));
  };

  $('pulse-pin-run').onclick = () => {
    if (!lastResult) return;
    const id = String(lastResult.run_id || `run-${pinnedRuns.length + 1}`);
    if (!pinnedRuns.some(p => p.id === id)) {
      if (pinnedRuns.length >= 3) pinnedRuns.shift();
      pinnedRuns.push({ id, label: currentMode, result: lastResult });
    }
    updatePinStatus();
    renderChartsForSlice(Number(/** @type {HTMLInputElement} */ ($('pulse-slice-slider')).value));
  };

  $('pulse-clear-pins').onclick = () => {
    pinnedRuns = [];
    updatePinStatus();
    renderChartsForSlice(Number(/** @type {HTMLInputElement} */ ($('pulse-slice-slider')).value));
  };

  $('pulse-export-csv').onclick = () => {
    if (!lastResult) return;
    const times = lastResult.summary?.time || [];
    const gq = lastResult.summary?.global_quantities || {};
    const ipArr = gq.ip?.value || [];
    const wthArr = gq.energy_thermal?.value || [];
    const lines = ['time_s,ip_a,energy_thermal_j'];
    for (let i = 0; i < times.length; i++) {
      lines.push(`${times[i] ?? ''},${ipArr[i] ?? ''},${wthArr[i] ?? ''}`);
    }
    downloadBlob(`${lastResult.run_id || 'fylite-pulse'}.csv`, lines.join('\n') + '\n', 'text/csv;charset=utf-8');
  };

  $('pulse-export-json').onclick = () => {
    if (!lastResult) return;
    downloadBlob(`${lastResult.run_id || 'fylite-pulse'}.json`, JSON.stringify(lastResult, null, 2), 'application/json;charset=utf-8');
  };

  $('mode-tab-0d').onclick = () => setMode('0d-design');
  $('mode-tab-15d').onclick = () => setMode('1.5d-evolve');

  $('pulse-form').onsubmit = async ev => {
    ev.preventDefault();
    $('pulse-alert').textContent = '';
    const runBtn = $('pulse-run');
    runBtn.disabled = true;
    try {
      const payload = {
        mode: currentMode,
        device: $('pulse-device').value,
        ip_a: Number($('pulse-ip').value),
        b0_t: Number($('pulse-b0').value),
        t_end_s: Number($('pulse-tend').value),
        p_aux_w: Number($('pulse-paux').value),
        physics_closure: $('pulse-closure').value,
        burnthrough: Boolean($('pulse-burnthrough').checked),
      };
      const resp = await fetch('/fylite/api/pulse/run', {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'X-FyLite-Token': pulseToken,
        },
        body: JSON.stringify(payload),
      });
      const data = await resp.json();
      if (!resp.ok) {
        throw Error(data.error || `HTTP ${resp.status}`);
      }
      renderResult(data);
    } catch (err) {
      trust.clearTrustBadgeBar('trust-badge-bar');
      $('pulse-alert').textContent = err instanceof Error ? err.message : String(err);
    } finally {
      runBtn.disabled = false;
    }
  };

  (async () => {
    try {
      if (location.hash === '#15d') setMode('1.5d-evolve');
      else setMode('0d-design');
      const resp = await fetch('/fylite/api/pulse/info');
      const info = await resp.json();
      pulseToken = info.token || '';
      $('pulse-readiness').textContent = info.fy_ready
        ? `原生 fy 就绪 (${info.fy_bin}) · 个人目录写入`
        : '未检测到可执行 fy 二进制（请先构建 release/debug fy）';
      $('pulse-run').disabled = !info.fy_ready;
    } catch (err) {
      $('pulse-alert').textContent = err instanceof Error ? err.message : String(err);
    }
  })();
})();
