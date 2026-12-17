// render.js —— 玻璃 Toast 栈、KPI、双视图 SVG 图表、9 列账号列表渲染与实时更新

import {
  $, $$, STATE, esc, yuan, yuanDelta, intFmt, relTime, fullTime,
  isYesterday, levelClass, whiteMeta, visibleAccounts,
} from './state.js';

const TOAST_ICONS = {
  ok: '<path d="M3.5 8.5l3 3 6-6.5" stroke-linecap="round" stroke-linejoin="round"/>',
  warn: '<path d="M8 4.2v4.6M8 11.4v.4" stroke-linecap="round"/>',
  bad: '<path d="M4.8 4.8l6.4 6.4M11.2 4.8l-6.4 6.4" stroke-linecap="round"/>',
  info: '<path d="M8 7v4.5M8 4.3v.4" stroke-linecap="round"/>',
};

export function toast(title, text = '', type = 'info', duration = 3000) {
  const stack = $('#toastStack');
  if (!stack) return;
  while (stack.children.length >= 4) stack.firstElementChild?.remove();
  const item = document.createElement('div');
  item.className = `toast-item ${type}`;
  item.style.setProperty('--dur', `${duration}ms`);
  item.innerHTML = `<span class="toast-ico"><svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.9">${TOAST_ICONS[type] || TOAST_ICONS.info}</svg></span>`
    + `<div class="toast-cnt"><b>${esc(title)}</b>${text ? `<span>${esc(text)}</span>` : ''}</div><span class="toast-bar"><i></i></span>`;
  stack.appendChild(item);
  requestAnimationFrame(() => item.classList.add('on'));

  let timer = 0, remain = duration, t0 = Date.now();
  const dismiss = () => { clearTimeout(timer); if (!item.isConnected) return; item.classList.remove('on'); item.classList.add('out'); setTimeout(() => item.remove(), 240); };
  const arm = ms => { t0 = Date.now(); clearTimeout(timer); timer = setTimeout(dismiss, ms); };
  item.addEventListener('mouseenter', () => { clearTimeout(timer); remain = Math.max(400, remain - (Date.now() - t0)); });
  item.addEventListener('mouseleave', () => arm(remain));
  item.addEventListener('click', dismiss);
  arm(duration);
}

export function setBusy(on, label) {
  STATE.busy = on;
  STATE.progressMax = 0;
  STATE.lastProgressLabel = on ? (label || '刷新中…') : '';
  if (!on) { STATE.refreshingUid = ''; $$('#rows .row.row-loading').forEach(r => r.classList.remove('row-loading')); }
  $('#prog').classList.toggle('on', on);
  if (on) $('#prog').style.setProperty('--p', '0%');
  $('#win').classList.toggle('loading', on);
  const btn = $('#btnRefresh'), txt = $('#rfLabel');
  if (btn) { btn.classList.toggle('syncing', on); btn.title = on ? '点击停止当前刷新' : '刷新全部账号'; }
  if (txt) txt.textContent = on ? STATE.lastProgressLabel : '刷新全部';
  $('#btnQr').disabled = on;
  if ($('#btnRetryIssues')) $('#btnRetryIssues').disabled = on;
  $$('#rows .iconbtn').forEach(b => { b.disabled = on; });
}

export function setRefreshLabel(text) {
  STATE.lastProgressLabel = text;
  if ($('#rfLabel') && STATE.busy && !$('#btnRefresh')?.matches(':hover')) $('#rfLabel').textContent = text;
}

export function renderKpis() {
  const s = STATE.summary || {};
  $('#kpiTotal').textContent = s.haveQb ? yuan(s.totalQb) : '--';
  $('#kpiTotalSub').textContent = s.accounts ? `${s.haveQb} 个账号有数据 · ${Math.max(0, s.accounts - s.haveQb)} 个无 Q币` : '暂无数据';

  const baseN = Math.max(0, (s.accounts || 0) - (s.noBase || 0)), d = s.todayQb || 0, t = $('#kpiToday');
  t.textContent = baseN ? yuanDelta(d) : '--';
  t.className = 'k-num num ' + (!baseN ? 'c-mute' : d > 0 ? 'c-good' : d < 0 ? 'c-bad' : 'c-mute');
  $('#kpiTodaySub').textContent = baseN ? `基准 ${baseN} 个账号` : (s.accounts ? '今日尚未刷新或暂无基准' : '暂无数据');

  $('#kpiAcct').textContent = s.accounts ?? STATE.accounts.length;
  const sub = $('#kpiAcctSub');
  sub.textContent = s.expired ? `${s.expired} 个 cookie 已过期` : s.failed ? `${s.failed} 个需要重新登录`
    : s.warn ? `${s.warn} 个数据不全` : (s.accounts ? '全部正常' : '暂无数据');
  sub.className = 'k-sub' + (s.expired || s.failed ? ' c-bad' : s.warn ? ' c-warn' : '');

  $('#kpiScore').textContent = s.avgScore == null ? '--' : intFmt(s.avgScore);
  $('#kpiScoreSub').textContent = s.avgScore == null ? '暂无数据'
    : `最高 ${intFmt(s.maxScore)} · 最低 ${intFmt(s.minScore)}${s.haveScore ? ` · ${s.haveScore} 个有分` : ''}`;
}

function activeChartSeries() {
  const isTotal = STATE.chartMode === 'total';
  if (STATE.selectedUid) return (isTotal ? STATE.selectedChartTotal : STATE.selectedChart) || [];
  return (isTotal ? STATE.chartTotal : STATE.chart) || [];
}

export function renderChart() {
  const selEl = $('#chartSelected');
  if (selEl) {
    const acct = STATE.selectedUid ? STATE.accounts.find(a => a.uid === STATE.selectedUid) : null;
    selEl.hidden = !acct;
    if (acct) selEl.innerHTML = `当前：<b>${esc(acct.displayName)}</b><span>×</span>`;
  }
  const svg = $('#chart');
  if (!svg || $('#chartCard')?.classList.contains('collapsed')) return;
  const W = svg.clientWidth || 1100, H = 130, isTotal = STATE.chartMode === 'total';
  if ($('#chartLegend')) {
    $('#chartLegend').innerHTML = isTotal
      ? `<span><i style="background:var(--brand)"></i>${STATE.selectedUid ? '该账号 Q币余额' : '总 Q币余额'}</span>`
      : '<span><i style="background:var(--chart-up)"></i>增加</span><span><i style="background:var(--chart-down)"></i>减少</span>';
  }
  const src = activeChartSeries();
  const data = src.map(p => [p.date.slice(5), (p.value || 0) / 100]);
  svg.setAttribute('height', H);
  svg.setAttribute('viewBox', `0 0 ${W} ${H}`);
  if (!data.length) {
    svg.innerHTML = `<text x="${W / 2}" y="${H / 2}" text-anchor="middle" font-size="12" fill="var(--fg-3)">${isTotal ? '暂无余额历史快照' : '暂无数据：至少要有两天快照才能看出每日新增'}</text>`;
    return;
  }

  const vals = data.map(d => d[1]), dMax = Math.max(...vals), dMin = Math.min(...vals);
  if (isTotal) {
    const padL = 56, padR = 16, padT = 18, padB = 28, pW = W - padL - padR, pH = H - padT - padB;
    const pad = Math.max((dMax - dMin) * 0.18, dMax > 0 ? dMax * 0.08 : 1);
    const vmax = dMax + pad, vmin = Math.max(0, dMin - pad), span = Math.max(vmax - vmin, 1e-6);
    const y = v => padT + pH - (v - vmin) / span * pH;
    const pts = data.map(([label, v], i) => ({ label, v, cx: data.length === 1 ? padL + pW / 2 : padL + pW * i / (data.length - 1), cy: y(v) }));
    const lineD = pts.map((p, i) => `${i ? 'L' : 'M'}${p.cx.toFixed(1)},${p.cy.toFixed(1)}`).join(' ');
    const areaD = pts.length > 1 ? `${lineD} L${pts.at(-1).cx.toFixed(1)},${padT + pH} L${pts[0].cx.toFixed(1)},${padT + pH} Z` : '';
    const slot = Math.max(24, pW / data.length), step = data.length > 14 ? Math.ceil(data.length / 10) : 1;
    let out = '<defs><linearGradient id="totAreaGrad" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="var(--brand)" stop-opacity="0.24"/><stop offset="100%" stop-color="var(--brand)" stop-opacity="0.01"/></linearGradient></defs>';
    [vmax, (vmax + vmin) / 2, vmin].forEach(v => { out += `<line x1="${padL}" x2="${W - padR}" y1="${y(v).toFixed(1)}" y2="${y(v).toFixed(1)}" stroke="var(--chart-grid)"/>`; });
    if (areaD) out += `<path d="${areaD}" fill="url(#totAreaGrad)"/><path d="${lineD}" fill="none" stroke="var(--brand)" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>`;
    pts.forEach((p, i) => {
      out += `<g class="pt-col" data-i="${i}" tabindex="0"><rect x="${(p.cx - slot / 2).toFixed(1)}" y="${padT - 8}" width="${slot.toFixed(1)}" height="${pH + 14}" fill="transparent"/>`
        + `<circle class="pt-dot" cx="${p.cx.toFixed(1)}" cy="${p.cy.toFixed(1)}" r="3.4" fill="var(--bg-surface)" stroke="var(--brand)" stroke-width="2"/>`
        + (i === 0 || i === pts.length - 1 || data.length <= 10 ? `<text x="${p.cx.toFixed(1)}" y="${(p.cy - 8).toFixed(1)}" text-anchor="middle" font-size="9.5" font-family="var(--font-num)" fill="var(--fg-brand)">${p.v.toFixed(2)}</text>` : '')
        + (i % step === 0 || i === pts.length - 1 ? `<text x="${p.cx.toFixed(1)}" y="${H - 6}" text-anchor="middle" font-size="9.5" font-family="var(--font-num)" fill="var(--fg-3)">${p.label}</text>` : '') + '</g>';
    });
    svg.innerHTML = out
      + `<text x="${padL - 8}" y="${y(vmax) + 4}" text-anchor="end" font-size="10" font-family="var(--font-num)" fill="var(--fg-2)">${vmax.toFixed(0)}</text>`
      + `<text x="${padL - 8}" y="${y(vmin) + 4}" text-anchor="end" font-size="10" font-family="var(--font-num)" fill="var(--fg-2)">${vmin.toFixed(0)}</text>`;
    return;
  }

  const padL = 52, padR = 10, padT = 16, padB = 30, pW = W - padL - padR, pH = H - padT - padB;
  let vmax = Math.max(0, dMax), vmin = Math.min(0, dMin);
  if (vmax - vmin < 1e-9) { const r = Math.max(Math.abs(dMax), 0.5); vmax = r; vmin = -r; }
  const y = v => padT + pH - (v - vmin) / (vmax - vmin) * pH, y0 = y(0);
  const slot = pW / data.length, bw = Math.max(10, Math.min(40, slot * 0.66));
  let out = [vmax, vmin].map(v => `<line x1="${padL}" x2="${W - padR}" y1="${y(v).toFixed(1)}" y2="${y(v).toFixed(1)}" stroke="var(--chart-grid)"/>`).join('');
  if (vmin < 0 && vmax > 0) out += `<line x1="${padL}" x2="${W - padR}" y1="${y0.toFixed(1)}" y2="${y0.toFixed(1)}" stroke="var(--line-strong)"/>`;
  data.forEach(([label, v], i) => {
    const cx = padL + slot * i + slot / 2, top = Math.min(y(v), y0), h = Math.max(Math.abs(y(v) - y0), v ? 1.5 : 0);
    const up = v > 0, flat = v === 0, fill = flat ? 'var(--chart-zero)' : up ? 'var(--chart-up)' : 'var(--chart-down)';
    const cls = flat ? 'bar flat' : up ? 'bar up' : 'bar down';
    out += `<g class="col" data-i="${i}" tabindex="0"><rect class="slot" x="${(cx - slot / 2 + 3).toFixed(1)}" y="${padT - 12}" width="${Math.max(slot - 6, bw + 8).toFixed(1)}" height="${pH + 16}" rx="6"/>`
      + (flat ? `<rect class="${cls}" x="${(cx - bw / 2).toFixed(1)}" y="${(y0 - 2).toFixed(1)}" width="${bw}" height="2" rx="1" fill="${fill}"/>`
        : `<rect class="${cls}" x="${(cx - bw / 2).toFixed(1)}" y="${top.toFixed(1)}" width="${bw}" height="${h.toFixed(1)}" rx="3" fill="${fill}" style="transform-origin:50% ${up ? '100%' : '0%'}"/>`)
      + `<text x="${cx.toFixed(1)}" y="${(up ? top - 5 : flat ? y0 - 8 : top + h + 12).toFixed(1)}" text-anchor="middle" font-size="9.5" font-family="var(--font-num)" fill="${flat ? 'var(--fg-3)' : fill}">${flat ? '0.00' : yuanDelta(v * 100)}</text>`
      + `<text x="${cx.toFixed(1)}" y="${H - 6}" text-anchor="middle" font-size="9.5" font-family="var(--font-num)" fill="var(--fg-3)">${label}</text></g>`;
  });
  out += `<text x="${padL - 8}" y="${y(vmax) + 4}" text-anchor="end" font-size="10" font-family="var(--font-num)" fill="var(--fg-2)">${vmax.toFixed(2)}</text>`
    + `<text x="${padL - 8}" y="${y(vmin) + 4}" text-anchor="end" font-size="10" font-family="var(--font-num)" fill="var(--fg-2)">${vmin.toFixed(2)}</text>`;
  if (vmin < 0 && vmax > 0) out += `<text x="${padL - 8}" y="${y0 + 4}" text-anchor="end" font-size="10" font-family="var(--font-num)" fill="var(--fg-3)">0.00</text>`;
  svg.innerHTML = out;
}

export function bindChartReadout() {
  const wrap = $('#chart'), box = $('#chartReadout');
  if (!wrap || !box || wrap.dataset.bound) return;
  wrap.dataset.bound = '1';
  const hit = e => {
    const c = e.target.closest('.col, .pt-col');
    if (!c) return;
    const p = activeChartSeries()[+c.dataset.i];
    if (!p) return;
    const isTotal = STATE.chartMode === 'total';
    const col = isTotal ? 'var(--fg-brand)' : p.value > 0 ? 'var(--fg-success)' : p.value < 0 ? 'var(--fg-danger)' : 'var(--fg-3)';
    box.innerHTML = `<span style="color:var(--fg-3)">${esc(p.date.slice(5))}</span><b style="color:${col}">${isTotal ? yuan(p.value) : yuanDelta(p.value)}</b><span style="color:var(--fg-3)">元</span>`;
    box.classList.add('on');
  };
  wrap.addEventListener('mouseover', hit);
  wrap.addEventListener('focusin', hit);
  wrap.addEventListener('mouseleave', () => box.classList.remove('on'));
}

function formatDeltaCell(dqb, baseDate) {
  const inner = dqb == null ? '<span class="delta flat" title="暂无今日对比基准">今日 --</span>'
    : dqb > 0 ? `<span class="delta up"><span class="arw">▲</span>${yuanDelta(dqb)}</span>`
    : dqb < 0 ? `<span class="delta down"><span class="arw">▼</span>${yuanDelta(dqb)}</span>`
    : '<span class="delta flat">0.00</span>';
  const sub = dqb != null && baseDate && !isYesterday(baseDate, STATE.today)
    ? `<span class="delta-base" title="对比基准日：${esc(baseDate)}">较 ${esc(baseDate.slice(5))}</span>` : '';
  return `<span class="delta-wrap">${inner}${sub}</span>`;
}

export function renderRows() {
  const box = $('#rows'), all = STATE.accounts || [], hasAny = all.length > 0;
  if ($('#emptyState')) $('#emptyState').hidden = hasAny;
  if ($('#listCard')) $('#listCard').hidden = !hasAny;

  const issue = all.filter(a => a.statusLevel === 'bad' || a.statusLevel === 'warn').length;
  $('#fcAll').textContent = String(all.length);
  $('#fcIssue').textContent = String(issue);
  $('#fcWhite').textContent = String(all.filter(a => a.whiteStatus === 'white').length);
  $('#fcBlack').textContent = String(all.filter(a => a.whiteStatus === 'black').length);
  if ($('#btnRetryIssues')) { $('#btnRetryIssues').hidden = !issue; $('#btnRetryIssues').disabled = STATE.busy; }
  $$('#filterPills .fp').forEach(b => b.classList.toggle('on', b.dataset.filter === STATE.filter));
  $$('#listHead .th-sort').forEach(th => {
    const on = th.dataset.sort === STATE.sortBy;
    th.classList.toggle('asc', on && STATE.sortDir === 'asc');
    th.classList.toggle('desc', on && STATE.sortDir === 'desc');
  });

  if (!hasAny) { box.innerHTML = ''; return; }
  const list = visibleAccounts();
  if (!list.length) { box.innerHTML = '<div class="list-empty-filter">没有符合当前搜索或筛选条件的账号</div>'; return; }

  const AV = ['var(--av-1)', 'var(--av-2)', 'var(--av-3)', 'var(--av-4)', 'var(--av-5)'];
  const dis = STATE.busy ? ' disabled' : '';
  box.innerHTML = list.map((a, i) => {
    const ava = a.avatar ? `<img src="${a.avatar}" alt="">` : esc((a.nickname || a.remark || a.qq || 'Q').trim().slice(0, 1) || 'Q');
    const wb = whiteMeta(a.whiteStatus, a.whiteMsg), lvl = a.level || '—', exp = a.statusLevel === 'bad';
    const loading = STATE.busy && STATE.refreshingUid === a.uid ? ' row-loading' : '';
    const sel = STATE.selectedUid === a.uid ? ' selected' : '';
    const op1 = exp
      ? `<button class="iconbtn" data-act="relogin" title="凭据已过期，点此重新扫码"${dis}><svg><use href="#ic-qr"/></svg></button>`
      : `<button class="iconbtn" data-act="refresh" title="刷新这个账号"${dis}><svg><use href="#ic-rf"/></svg></button>`;
    return `<div class="row st-${a.statusLevel || 'idle'}${loading}${sel}" data-uid="${esc(a.uid)}" tabindex="0" title="${esc(a.displayName)} · 单击看余额走势，双击看详情">
      <div class="c-id"><span class="ava" style="background:${a.avatar ? 'transparent' : AV[i % 5]}">${ava}</span>
        <span class="id-txt"><span class="id-name">${esc(a.displayName)}${a.remark && a.nickname ? `<span class="chip">${esc(a.nickname)}</span>` : ''}</span>
        <span class="id-qq num${a.qq ? ' copyable' : ''}" data-copy-qq="${esc(a.qq || '')}" title="${a.qq ? '点击复制 QQ 号' : ''}">QQ ${esc(a.qq || '--')}</span></span></div>
      <div class="c-qb">${a.qb == null ? '<span class="qb na" title="暂未获取到 Q币">—</span>' : `<span class="qb num">${yuan(a.qb)}</span>`}</div>
      <div class="c-delta">${formatDeltaCell(a.deltaQb, a.baseDate)}</div>
      <div class="c-score">${a.score == null ? '<span class="score" style="color:var(--fg-3)">—</span>' : `<span class="score num">${intFmt(a.score)}</span>`}</div>
      <div class="c-white"><span class="wb ${wb.cls}" title="${esc(wb.title)}">${esc(wb.text)}</span></div>
      <div class="c-level"><span class="lv ${levelClass(lvl)}">${esc(lvl)}</span></div>
      <div class="c-status"><span class="st ${a.statusLevel}" title="${esc(a.status)}"><i></i><span class="t">${esc(a.status)}</span></span></div>
      <div class="c-time num" title="${esc(fullTime(a.lastTs))}">${esc(relTime(a.lastTs))}</div>
      <div class="c-ops">${op1}<button class="iconbtn danger" data-act="delete" title="删除账号"${dis}><svg><use href="#ic-del"/></svg></button></div>
    </div>`;
  }).join('');
}

export function updateRowFromEvent(p) {
  const row = $(`.row[data-uid="${p.uid}"]`);
  if (!row) return;
  const setStatus = (sl, st) => {
    row.classList.remove('st-ok', 'st-warn', 'st-bad', 'st-idle');
    row.classList.add('st-' + sl);
    const el = row.querySelector('.c-status .st');
    if (el && st) { el.className = `st ${sl}`; el.title = st; const t = el.querySelector('.t'); if (t) t.textContent = st; }
  };
  if (p.kind === 'one_done') {
    const qb = row.querySelector('.qb');
    if (qb) { qb.textContent = yuan(p.qb); qb.classList.toggle('na', p.qb == null); }
    if (p.deltaQb !== undefined) row.querySelector('.c-delta').innerHTML = formatDeltaCell(p.deltaQb, p.baseDate);
    if (p.score !== undefined) row.querySelector('.score').textContent = intFmt(p.score);
    if (p.whiteStatus !== undefined) {
      const wb = whiteMeta(p.whiteStatus, p.whiteMsg || ''), el = row.querySelector('.wb');
      if (el) { el.textContent = wb.text; el.className = 'wb ' + wb.cls; el.title = wb.title; }
    }
    if (p.level) { const lv = row.querySelector('.lv'); if (lv) { lv.textContent = p.level; lv.className = 'lv ' + levelClass(p.level); } }
    if (p.status) setStatus(p.statusLevel || 'ok', p.status);
    if (p.lastTs) { const tm = row.querySelector('.c-time'); if (tm) { tm.textContent = relTime(p.lastTs); tm.title = fullTime(p.lastTs); } }
  } else if (p.status) {
    setStatus(p.statusLevel || (p.kind === 'one_error' ? 'bad' : 'warn'), p.status);
  }
  row.classList.remove('row-loading', 'sync-ok', 'sync-bad');
  void row.offsetWidth;
  row.classList.add(p.kind === 'one_done' ? 'sync-ok' : 'sync-bad');
}
