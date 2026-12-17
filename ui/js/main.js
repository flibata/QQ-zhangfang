// main.js —— 前端主入口（窗口控制、列表交互、图表折叠、查询事件流）

import { invoke, listen, appWindow, $, $$, STATE, sortAccounts, setTheme, syncAvatarCache } from './state.js';
import { renderKpis, renderChart, renderRows, bindChartReadout, updateRowFromEvent, setBusy, setRefreshLabel, toast } from './render.js';
import { registerModalCallbacks, openQr, startQrLogin, initLoginEvents, showDetail, openSettings, initSettingsControls, closeModal, confirmDialog } from './modals.js';
import { initEffects, enterAnimation, animateChartIn, countUp } from './effects.js';

const ICON_MAX = '<svg viewBox="0 0 10 10"><rect x=".5" y=".5" width="9" height="9" fill="none" stroke="currentColor" stroke-width="1"/></svg>';
const ICON_RESTORE = '<svg viewBox="0 0 10 10"><rect x=".5" y="2.5" width="7" height="7" fill="none" stroke="currentColor" stroke-width="1"/><path d="M2.5 2.5V.5h7v7h-2" fill="none" stroke="currentColor" stroke-width="1"/></svg>';

async function syncMaxIcon() {
  const btn = $('#btnWinMax'); if (!btn) return;
  try {
    const maxed = await appWindow.isMaximized();
    btn.innerHTML = maxed ? ICON_RESTORE : ICON_MAX;
    btn.title = maxed ? '还原' : '最大化';
    btn.setAttribute('aria-label', btn.title);
  } catch {}
}

function setChartMode(mode) {
  STATE.chartMode = mode;
  $$('#chartSeg button').forEach(b => {
    const on = b.dataset.mode === mode;
    b.classList.toggle('on', on);
    b.setAttribute('aria-selected', String(on));
  });
  $('#chartReadout')?.classList.remove('on');
}

function setChartCollapsed(collapsed) {
  $('#chartCard')?.classList.toggle('collapsed', collapsed);
  $('#btnChart')?.setAttribute('aria-expanded', String(!collapsed));
  if ($('#btnChartTxt')) $('#btnChartTxt').textContent = collapsed ? '展开' : '收起';
}

function syncSelectedRowClass() {
  $$('#rows .row').forEach(r => r.classList.toggle('selected', r.dataset.uid === STATE.selectedUid));
}

async function selectAccount(uid) {
  if (STATE.selectedUid === uid) return clearSelection();
  if (!STATE.selectedUid) STATE.prevChartCollapsed = !!$('#chartCard')?.classList.contains('collapsed');
  STATE.selectedUid = uid;
  syncSelectedRowClass();
  setChartMode('total');
  setChartCollapsed(false);
  const r = await invoke('account_chart', { uid });
  if (STATE.selectedUid !== uid) return;
  STATE.selectedChart = r?.chart || [];
  STATE.selectedChartTotal = r?.chartTotal || [];
  renderChart();
  animateChartIn();
}

function clearSelection() {
  if (!STATE.selectedUid) return;
  STATE.selectedUid = '';
  STATE.selectedChart = null;
  STATE.selectedChartTotal = null;
  syncSelectedRowClass();
  setChartMode('delta');
  setChartCollapsed(STATE.prevChartCollapsed);
  renderChart();
  if (!STATE.prevChartCollapsed) animateChartIn();
}

async function refreshAll() {
  const scroller = $('#listScroll'), prevTop = scroller ? scroller.scrollTop : 0;
  const data = await invoke('bootstrap', {
    knownAvatarGen: STATE.avatarGen || null,
    knownAvatarUids: [...STATE.avatarCache.keys()],
  });
  syncAvatarCache(data.accounts, data.avatarGen);
  Object.assign(STATE, {
    accounts: sortAccounts(data.accounts || []), summary: data.summary || {},
    chart: data.chart || [], chartTotal: data.chartTotal || [],
    config: data.config || {}, dataDir: data.dataDir || '', today: data.today || '',
  });
  if (STATE.selectedUid && !STATE.accounts.some(a => a.uid === STATE.selectedUid)) {
    STATE.selectedUid = ''; STATE.selectedChart = null; STATE.selectedChartTotal = null; setChartMode('delta');
  } else if (STATE.selectedUid) {
    const r = await invoke('account_chart', { uid: STATE.selectedUid });
    STATE.selectedChart = r?.chart || []; STATE.selectedChartTotal = r?.chartTotal || [];
  }
  setTheme(STATE.config.palette || 'navy');
  renderKpis(); renderChart(); renderRows(); bindChartReadout();
  if (scroller && prevTop > 0) scroller.scrollTop = prevTop;
}

async function doQueryAll() {
  if (STATE.busy) { await invoke('cancel_query'); setRefreshLabel('正在停止…'); return; }
  const n = STATE.accounts.length;
  if (!n) return toast('还没有账号', '请先点击「扫码登录」添加账号', 'warn');
  STATE.refreshingUid = '';
  setBusy(true, `刷新中 0/${n}`);
  if ((await invoke('query_all'))?.busy) setBusy(false);
}

async function doQueryIssues() {
  if (STATE.busy) return;
  const r = await invoke('query_issues');
  if (r?.ok) { STATE.refreshingUid = ''; setBusy(true, `重试中 0/${r.count || ''}`); }
  else if (r?.empty) toast('暂无异常账号', '', 'ok');
}

async function doQueryOne(uid) {
  if (STATE.busy) return toast('正在刷新中', '请等待本轮刷新完成后再单独刷新', 'warn');
  STATE.refreshingUid = uid;
  $(`.row[data-uid="${uid}"]`)?.classList.add('row-loading');
  setBusy(true, '刷新中 0/1');
  if ((await invoke('query_one', { uid }))?.busy) setBusy(false);
}

async function copyQq(qq) {
  if (!qq) return;
  try { await navigator.clipboard.writeText(qq); } catch {
    const ta = Object.assign(document.createElement('textarea'), { value: qq });
    ta.style.cssText = 'position:fixed;opacity:0';
    document.body.appendChild(ta); ta.select(); document.execCommand('copy'); ta.remove();
  }
  toast('已复制 QQ 号', qq, 'ok', 1800);
}

async function boot() {
  registerModalCallbacks({ refreshAll, queryOne: doQueryOne });

  // 窗口控制（含标题栏双击最大化）
  $('[data-win="min"]')?.addEventListener('click', () => appWindow.minimize());
  $('#btnWinMax')?.addEventListener('click', () => appWindow.toggleMaximize().then(syncMaxIcon));
  $('[data-win="close"]')?.addEventListener('click', () => appWindow.close());
  $('.tbar')?.addEventListener('mousedown', e => {
    if (e.target.closest('.cap')) return;
    if (e.detail === 2) appWindow.toggleMaximize().then(syncMaxIcon);
    else appWindow.startDragging();
  });
  syncMaxIcon();

  // 列表事件委托
  const rows = $('#rows');
  rows?.addEventListener('dblclick', e => {
    if (!e.target.closest('.iconbtn, .id-qq.copyable')) { const r = e.target.closest('.row'); if (r) showDetail(r.dataset.uid); }
  });
  rows?.addEventListener('keydown', e => { if (e.key === 'Enter') { const r = e.target.closest('.row'); if (r) showDetail(r.dataset.uid); } });
  rows?.addEventListener('click', async e => {
    const qqEl = e.target.closest('.id-qq.copyable');
    if (qqEl?.dataset.copyQq) { e.stopPropagation(); return copyQq(qqEl.dataset.copyQq); }
    const btn = e.target.closest('.iconbtn');
    if (btn) {
      const row = btn.closest('.row');
      if (!row) return;
      e.stopPropagation();
      const { uid } = row.dataset, { act } = btn.dataset;
      if (act === 'refresh') doQueryOne(uid);
      else if (act === 'relogin') startQrLogin();
      else if (act === 'delete') {
        const a = STATE.accounts.find(x => x.uid === uid) || {};
        if (await confirmDialog('确认删除账号', `确定删除「${a.displayName || a.qq || ''}」吗？对应的历史快照与缓存也会一并删除，且不可恢复。`, '删除')) {
          await invoke('remove_account', { uid }); await refreshAll(); toast('已删除账号', a.displayName || a.qq || '', 'ok');
        }
      }
      return;
    }
    const row = e.target.closest('.row');
    if (row) selectAccount(row.dataset.uid);
  });

  // 搜索 / 筛选 / 排序
  const inp = $('#searchInput'), clr = $('#searchClear');
  inp?.addEventListener('input', () => { STATE.search = inp.value; if (clr) clr.hidden = !inp.value; renderRows(); });
  clr?.addEventListener('click', () => { if (inp) { inp.value = ''; inp.focus(); } STATE.search = ''; clr.hidden = true; renderRows(); });
  $('#filterPills')?.addEventListener('click', e => { const b = e.target.closest('.fp'); if (b) { STATE.filter = b.dataset.filter || 'all'; renderRows(); } });
  $('#listHead')?.addEventListener('click', e => {
    const col = e.target.closest('.th-sort')?.dataset.sort; if (!col) return;
    if (STATE.sortBy !== col) { STATE.sortBy = col; STATE.sortDir = 'desc'; }
    else if (STATE.sortDir === 'desc') STATE.sortDir = 'asc';
    else { STATE.sortBy = ''; STATE.sortDir = 'desc'; }
    renderRows();
  });

  // 图表切换与丝滑折叠
  $('#chartSelected')?.addEventListener('click', clearSelection);
  $('#chartSeg')?.addEventListener('click', e => {
    const mode = e.target.closest('button[data-mode]')?.dataset.mode;
    if (!mode || mode === STATE.chartMode) return;
    setChartMode(mode);
    renderChart(); animateChartIn();
  });
  $('#btnChart')?.addEventListener('click', () => {
    const c = !$('#chartCard').classList.contains('collapsed');
    setChartCollapsed(c);
    if (!c) setTimeout(() => { renderChart(); animateChartIn(); }, 40);
  });

  initSettingsControls();
  await listen('query:event', ({ payload: p = {} }) => {
    if (p.kind === 'progress') {
      const pct = p.total ? p.done / p.total * 100 : 0;
      if (pct > STATE.progressMax) { STATE.progressMax = pct; $('#prog').style.setProperty('--p', pct.toFixed(1) + '%'); }
      setRefreshLabel(`刷新中 ${p.done}/${p.total}`);
    } else if (p.kind === 'finished') {
      setBusy(false); refreshAll();
      if (p.silent) return;
      if (p.cancelled) toast('已停止刷新', `本次已完成 ${p.ok} 个账号并已保存`, 'info');
      else if (p.bad && p.ok) toast('刷新完成（部分失效）', `成功 ${p.ok} 个，${p.bad} 个需重新扫码`, 'warn', 3800);
      else if (p.bad) toast('刷新失败', `${p.bad} 个账号登录态已失效，请重新扫码`, 'bad', 3800);
      else if (p.ok) toast('刷新完成', `已成功更新 ${p.ok} 个账号`, 'ok');
    } else {
      updateRowFromEvent(p);
    }
  });
  await initLoginEvents();
  await refreshAll();
  initEffects();

  const btnRf = $('#btnRefresh');
  btnRf?.addEventListener('click', doQueryAll);
  btnRf?.addEventListener('mouseenter', () => { if (STATE.busy && $('#rfLabel')) $('#rfLabel').textContent = '停止刷新'; });
  btnRf?.addEventListener('mouseleave', () => { if (STATE.busy && $('#rfLabel')) $('#rfLabel').textContent = STATE.lastProgressLabel || '刷新中…'; });
  $('#btnRetryIssues')?.addEventListener('click', doQueryIssues);
  $('#btnQr')?.addEventListener('click', openQr);
  $('#btnQrEmpty')?.addEventListener('click', openQr);
  $('#btnQrRefresh')?.addEventListener('click', startQrLogin);
  $('#btnSet')?.addEventListener('click', openSettings);
  $$('#layer .m-x').forEach(b => b.addEventListener('click', closeModal));
  $('#layer')?.addEventListener('mousedown', e => { if (e.target.id === 'layer') closeModal(); });
  document.addEventListener('keydown', e => { if (e.key === 'Escape') closeModal(); });

  let rz = 0;
  window.addEventListener('resize', () => { clearTimeout(rz); rz = setTimeout(() => { renderChart(); syncMaxIcon(); }, 120); });
  countUp(); enterAnimation();
  if (STATE.config.auto_query_on_start && STATE.accounts.length) setTimeout(doQueryAll, 700);
}

if (document.readyState === 'loading') window.addEventListener('DOMContentLoaded', boot);
else boot();
