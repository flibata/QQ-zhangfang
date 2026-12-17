// modals.js —— 单码扫码弹窗、详情弹窗、3 卡片设置弹窗与确认框

import {
  invoke, listen, $, $$, STATE, PALETTES, DEFAULT_CONFIG,
  esc, yuan, yuanDelta, intFmt, fullTime, levelClass, signalBars, whiteMeta,
  setTheme, applyCustomPalette,
} from './state.js';
import { toast } from './render.js';

let onNeedRefresh = async () => {}, onQueryOne = async () => {};
export const registerModalCallbacks = ({ refreshAll, queryOne }) => { onNeedRefresh = refreshAll; onQueryOne = queryOne; };

export function showModal(sel) {
  $('#layer').classList.add('on');
  ['#mdQr', '#mdSet', '#mdDetail', '#mdConfirm'].forEach(s => { const el = $(s); if (el) el.hidden = s !== sel; });
}

export function closeModal() {
  $('#layer').classList.remove('on');
  ['#mdQr', '#mdSet', '#mdDetail', '#mdConfirm'].forEach(s => { const el = $(s); if (el) el.hidden = true; });
  if (STATE.qrOpen) { STATE.qrOpen = false; invoke('cancel_qr_login').catch(() => {}); }
}

// 1. 统一单码扫码登录
const setQrSteps = stage => $$('#qrSteps .step').forEach(el => {
  const n = +el.dataset.step;
  el.classList.toggle('done', n < stage); el.classList.toggle('cur', n === stage);
});
const setQrStatus = (txt, kind = 'wait') => { const t = $('#qrStatusText'); if (t) { t.textContent = txt; t.className = 'qrst ' + kind; } };

export async function startQrLogin() {
  STATE.qrOpen = true; showModal('#mdQr'); setQrSteps(1);
  if ($('#qrImg')) $('#qrImg').innerHTML = '<div style="color:var(--fg-3);font-size:12.5px">正在获取二维码…</div>';
  setQrStatus('正在获取登录二维码…', 'wait');
  try {
    const r = await invoke('start_qr_login');
    if (r?.gen) STATE.loginGen = r.gen;
    if (r?.ok === false) setQrStatus(r.error || '启动失败', 'bad');
  } catch (err) { setQrStatus('启动失败：' + err, 'bad'); }
}
export const openQr = () => { if (!STATE.qrOpen) startQrLogin(); };

export async function initLoginEvents() {
  const stale = p => p?.gen && STATE.loginGen && p.gen !== STATE.loginGen;
  await listen('login:qr', ({ payload: p = {} }) => {
    if (stale(p)) return;
    if ($('#qrImg')) $('#qrImg').innerHTML = `<img src="${p.image}" alt="登录二维码">`;
    setQrSteps(2); setQrStatus('请使用手机 QQ 扫描二维码', 'wait');
  });
  await listen('login:status', ({ payload: p = {} }) => {
    if (stale(p)) return;
    const s = String(p.status || 'wait').toLowerCase();
    if (s === 'scanned') { setQrSteps(3); setQrStatus('已扫码，请在手机上确认登录', 'scan'); }
    else if (s === 'exchanging') { setQrSteps(3); setQrStatus('已确认，正在拉取 Q币与信用分…', 'scan'); }
    else { setQrSteps(2); setQrStatus('请使用手机 QQ 扫描二维码', 'wait'); }
  });
  await listen('login:done', ({ payload: p = {} }) => {
    if (stale(p)) return;
    setQrSteps(4); setQrStatus('登录成功，数据已同步', 'done');
    toast('登录成功', `QQ ${p.qq}${p.note ? ' · ' + p.note : ''}`, 'ok');
    setTimeout(async () => { closeModal(); await onNeedRefresh(); }, 600);
  });
  await listen('login:failed', ({ payload: p = {} }) => { if (!stale(p)) setQrStatus(p.message || '登录失败', 'bad'); });
  await listen('login:expired', ({ payload: p = {} }) => { if (!stale(p)) setQrStatus('二维码已失效，请点击「刷新二维码」重试', 'bad'); });
}

// 2. 账号详情
export async function showDetail(uid) {
  const d = await invoke('account_detail', { uid });
  if (!d?.ok) return;
  const modal = $('#mdDetail');
  const row = (k, v, m) => `<div class="d-item"><span class="k">${k}</span><span class="v${m ? ' mono' : ''}">${v}</span></div>`;
  const wide = (k, v) => `<div class="d-item d-wide"><span class="k">${k}</span><span class="v">${v}</span></div>`;
  const pill = (ok, t) => `<span class="st ${ok ? 'ok' : 'bad'}"><i></i><span class="t">${t}</span></span>`;
  const delta = d.deltaQb == null ? '<span class="delta flat">今日 --</span>'
    : d.deltaQb > 0 ? `<span class="delta up"><span class="arw">▲</span>${yuanDelta(d.deltaQb)} 元</span>`
    : d.deltaQb < 0 ? `<span class="delta down"><span class="arw">▼</span>${yuanDelta(d.deltaQb)} 元</span>`
    : '<span class="delta flat">0.00 元（持平）</span>';
  const wb = whiteMeta(d.whiteStatus, d.whiteMsg), lc = levelClass(d.level), ava = STATE.avatarCache.get(uid) || d.avatar;
  const recent = (d.recentHistory || []).map(h => `<span class="hist-chip"><span>${esc(h.date.slice(5))}</span><b>${yuan(h.qb)}</b></span>`).join('');
  const errs = Object.entries(d.errors || {});

  modal.innerHTML = `<div class="m-head"><div><h2>账号详情</h2><div class="m-sub">最近更新：${esc(fullTime(d.lastTs))}</div></div>
      <button class="iconbtn m-x" aria-label="关闭"><svg><use href="#ic-x"/></svg></button></div>
    <div class="m-body">
      <div class="d-head">
        <span class="ava" style="background:${ava ? 'transparent' : 'var(--av-1)'}">${ava ? `<img src="${ava}" alt="">` : esc((d.nickname || d.qq || 'Q').slice(0, 1))}</span>
        <div style="flex:1;min-width:0"><div class="d-name" id="detailTitleName">${esc(d.displayName)}${d.remark && d.nickname ? `<span class="chip">${esc(d.nickname)}</span>` : ''}</div>
          <div class="d-qq num${d.qq ? ' id-qq copyable' : ''}" data-copy-qq="${esc(d.qq || '')}" title="${d.qq ? '点击复制 QQ 号' : ''}">QQ ${esc(d.qq || '--')}</div></div>
      </div>
      <div class="d-grid">
        <div class="d-sec">余额与新增</div>
        ${row('Q币余额', `<span style="font-size:15px;font-weight:600;color:var(--fg-brand)">${yuan(d.qb)} 元</span>`, true)}
        ${row('今日新增', delta)}${row('对比基准', esc(d.baseDate || '--'), true)}
        ${row('限时 Q币', d.limitQb ? `${yuan(d.limitQb)} 元` : '0.00 元', true)}
        <div class="d-sec">信用与账号状态</div>
        ${row('信用分', `<span class="num">${intFmt(d.score)}</span><span class="signal ${lc}">${[1, 2, 3, 4, 5].map(i => `<i class="${i <= signalBars(d.score) ? 'on' : ''}" style="height:${6 + i * 3}px"></i>`).join('')}</span><span class="lv ${lc}">${esc(d.level || '未知')}</span>`, true)}
        ${row('黑白号', `<span class="wb ${wb.cls}" title="${esc(wb.title)}">${esc(wb.text)}</span>${d.whiteMsg ? `<span style="margin-left:6px;font-size:11.5px;color:var(--fg-3)">${esc(d.whiteMsg)}</span>` : ''}`)}
        ${row('信用分更新', esc(fullTime(d.creditMtime)), true)}
        ${row('账号状态', `<span class="st ${d.statusLevel || 'idle'}"><i></i><span class="t">${esc(d.status || '--')}</span></span>`)}
        <div class="d-sec">资料与备注</div>
        ${row('昵称', esc(d.nickname || '--'))}${row('性别 / 地区', esc([d.gender, d.region].filter(Boolean).join(' · ') || '--'))}
        ${wide('账号备注', `<div class="remark-row"><input class="remark-input" id="detailRemark" value="${esc(d.remark || '')}" placeholder="输入自定义备注（如：1号 / 主号）"><button class="btn btn-ghost" data-act="save-remark" style="height:28px;font-size:12px">保存</button></div>`)}
        ${wide('Q币登录态', pill(d.payOk, d.payOk ? '可用 · play.qq.com (cw_key)' : '已失效，请重新扫码登录'))}
        ${wide('信用分登录态', pill(d.creditOk, d.creditOk ? '可用 · play.qq.com (yun_key)' : '已失效，请重新扫码登录'))}
        <div class="d-sec">历史快照</div>
        ${wide('快照统计', `${d.snapshotDays} 天 · 最早 ${esc(d.firstDate || '--')} · 最新 ${esc(d.lastDate || '--')}`)}
        ${recent ? wide('近期 Q币', `<div class="hist-strip">${recent}</div>`) : ''}
        ${errs.length ? wide('接口提示', errs.map(([k, v]) => `${esc(k)}: ${esc(String(v).slice(0, 60))}`).join('<br>')) : ''}
      </div>
    </div>
    <div class="m-foot">
      <button class="btn btn-ghost" data-act="close">关闭</button>
      ${d.statusLevel === 'bad' || !d.payOk || !d.creditOk ? '<button class="btn btn-ghost" data-act="relogin">重新扫码</button>' : ''}
      <button class="btn btn-primary" data-act="refresh-one"><svg style="width:14px;height:14px"><use href="#ic-rf"/></svg>刷新该账号</button>
    </div>`;

  $$('.m-x, [data-act="close"]', modal).forEach(b => b.addEventListener('click', closeModal));
  $('[data-act="refresh-one"]', modal)?.addEventListener('click', async () => { closeModal(); await onQueryOne(uid); });
  $('[data-act="relogin"]', modal)?.addEventListener('click', startQrLogin);
  $('[data-copy-qq]', modal)?.addEventListener('click', async e => {
    const qq = e.currentTarget.dataset.copyQq; if (!qq) return;
    try { await navigator.clipboard.writeText(qq); } catch {}
    toast('已复制 QQ 号', qq, 'ok', 1800);
  });
  const saveRemark = async () => {
    const remark = ($('#detailRemark', modal)?.value || '').trim();
    await invoke('update_account', { uid, remark });
    const titleEl = $('#detailTitleName', modal);
    if (titleEl) titleEl.innerHTML = `${esc(remark || d.nickname || (d.qq ? `QQ ${d.qq}` : '新账号'))}${remark && d.nickname ? `<span class="chip">${esc(d.nickname)}</span>` : ''}`;
    await onNeedRefresh(); toast('已保存', '账号备注已更新', 'ok');
  };
  $('[data-act="save-remark"]', modal)?.addEventListener('click', saveRemark);
  $('#detailRemark', modal)?.addEventListener('keydown', e => { if (e.key === 'Enter') saveRemark(); });
  showModal('#mdDetail');
}

// 3. 偏好设置（即改即生效）
const CHECK = '<svg class="theme-check" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2"><path d="M3.5 8.5l3 3 6-6.5" stroke-linecap="round" stroke-linejoin="round"/></svg>';
async function persistConfig(patch, msg = '') {
  STATE.config = { ...DEFAULT_CONFIG, ...STATE.config, ...patch };
  await invoke('save_config', { config: STATE.config });
  if (msg) toast(msg, '', 'ok', 2000);
}
const markPal = k => $$('.theme-tile').forEach(b => b.classList.toggle('on', b.dataset.pal === k));

function syncSettingsUi() {
  const cfg = { ...DEFAULT_CONFIG, ...STATE.config };
  const conc = [2, 3, 5].includes(cfg.concurrency) ? cfg.concurrency : 3;
  const ka = [0, 12, 24].includes(cfg.keepalive_hours) ? cfg.keepalive_hours : 0;
  $$('#concSeg button').forEach(b => b.classList.toggle('on', +b.dataset.conc === conc));
  $$('#keepaliveSeg button').forEach(b => b.classList.toggle('on', +b.dataset.ka === ka));
  for (const [id, v] of [['#swAuto', cfg.auto_query_on_start], ['#swTray', cfg.close_to_tray]]) {
    const el = $(id); if (el) { el.classList.toggle('on', !!v); el.setAttribute('aria-checked', String(!!v)); }
  }
  if ($('#dataDirText')) $('#dataDirText').textContent = STATE.dataDir || '';
  const box = $('#paletteRow'), c0 = cfg.customColor || '#1E3A8A';
  if (!box) return;
  box.innerHTML = PALETTES.map(([k, lab, c]) => `<button type="button" class="theme-tile" data-pal="${k}"><span class="theme-swatch" style="background:linear-gradient(135deg,${c},color-mix(in srgb,${c} 72%,#000))"></span><span>${lab}</span>${CHECK}</button>`).join('')
    + `<label class="theme-tile theme-tile-custom" data-pal="custom"><input type="color" id="palCustom" value="${c0}"><span class="theme-swatch" id="palCustomDot" style="background:${c0}"></span><span>自定义品牌主色</span><span class="custom-hex" id="palCustomHex">${c0.toUpperCase()}</span>${CHECK}</label>`;
  const inp = $('#palCustom');
  inp?.addEventListener('input', () => {
    applyCustomPalette(inp.value); markPal('custom');
    if ($('#palCustomDot')) $('#palCustomDot').style.background = inp.value;
    if ($('#palCustomHex')) $('#palCustomHex').textContent = inp.value.toUpperCase();
  });
  inp?.addEventListener('change', () => { applyCustomPalette(inp.value); persistConfig({ palette: 'custom', customColor: inp.value }, '自定义主题已应用'); });
  $$('.theme-tile', box).forEach(b => b.addEventListener('click', () => {
    if (b.dataset.pal === 'custom') return;
    setTheme(b.dataset.pal); markPal(b.dataset.pal); persistConfig({ palette: b.dataset.pal });
  }));
  markPal(cfg.palette || 'navy');
}

export function openSettings() { syncSettingsUi(); showModal('#mdSet'); }

export function initSettingsControls() {
  const m = $('#mdSet'); if (!m) return;
  $$('#concSeg button', m).forEach(b => b.addEventListener('click', () => {
    $$('#concSeg button', m).forEach(x => x.classList.toggle('on', x === b));
    persistConfig({ concurrency: +b.dataset.conc || 3 });
  }));
  $$('#keepaliveSeg button', m).forEach(b => b.addEventListener('click', () => {
    const h = +b.dataset.ka || 0;
    $$('#keepaliveSeg button', m).forEach(x => x.classList.toggle('on', x === b));
    persistConfig({ keepalive_hours: h }, h ? `已开启每 ${h} 小时后台保活` : '已关闭后台定时保活');
  }));
  for (const [id, key] of [['#swAuto', 'auto_query_on_start'], ['#swTray', 'close_to_tray']]) {
    $(id)?.addEventListener('click', e => {
      const on = e.currentTarget.classList.toggle('on');
      e.currentTarget.setAttribute('aria-checked', String(on));
      persistConfig({ [key]: on });
    });
  }
  $('#btnSetReset')?.addEventListener('click', async () => {
    STATE.config = { ...DEFAULT_CONFIG }; await invoke('save_config', { config: STATE.config });
    setTheme('navy'); syncSettingsUi(); toast('已恢复默认设置', '', 'ok');
  });
  $$('[data-data-act]', m).forEach(b => b.addEventListener('click', async () => {
    const act = b.dataset.dataAct;
    if (act === 'open') invoke('open_data_dir');
    else if (act === 'export') { const r = await invoke('export_data'); if (r.ok) toast('备份已导出', r.path, 'ok', 3800); else if (!r.cancelled) toast('导出失败', r.error || '', 'bad'); }
    else if (act === 'import') { const r = await invoke('import_data'); if (r.ok) { await onNeedRefresh(); toast('备份已导入', `已合并 ${r.accounts} 个账号（原数据已自动备份）`, 'ok', 3800); } else if (!r.cancelled) toast('导入失败', r.error || '', 'bad'); }
    else if (act === 'clear') { await invoke('clear_cache'); await onNeedRefresh(); toast('缓存已清空', '头像与昵称将在下次刷新时重新获取', 'ok'); }
  }));
}

// 4. 确认弹窗
export function confirmDialog(title, desc, okText = '确定') {
  return new Promise(resolve => {
    let dlg = $('#mdConfirm');
    if (!dlg) { dlg = document.createElement('div'); dlg.className = 'modal'; dlg.id = 'mdConfirm'; dlg.style.minWidth = '420px'; $('#layer').appendChild(dlg); }
    dlg.innerHTML = `<div class="m-head"><div><h2>${esc(title)}</h2><div class="m-sub">${esc(desc)}</div></div></div>
      <div class="m-foot"><button class="btn btn-ghost" data-c="0">取消</button><button class="btn btn-danger" data-c="1">${esc(okText)}</button></div>`;
    showModal('#mdConfirm');
    $$('[data-c]', dlg).forEach(b => b.addEventListener('click', () => {
      dlg.hidden = true; $('#layer').classList.remove('on'); resolve(b.dataset.c === '1');
    }, { once: true }));
  });
}
