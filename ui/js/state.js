// state.js —— IPC 封装、全局状态、格式化、排序筛选与主题管理

export const { invoke } = window.__TAURI__.core;
export const { listen } = window.__TAURI__.event;
export const appWindow = window.__TAURI__.window.getCurrentWindow();
export const $ = (s, r = document) => r.querySelector(s);
export const $$ = (s, r = document) => [...r.querySelectorAll(s)];

export const STATE = {
  accounts: [], summary: {}, chart: [], chartTotal: [], chartMode: 'delta',
  config: {}, dataDir: '', today: '', busy: false, progressMax: 0,
  loginGen: 0, qrOpen: false, search: '', filter: 'all',
  sortBy: '', sortDir: 'desc', refreshingUid: '', lastProgressLabel: '',
  selectedUid: '', selectedChart: null, selectedChartTotal: null, prevChartCollapsed: false,
  avatarGen: 0, avatarCache: new Map(),
};

function dataUrlToBlobUrl(dataUrl) {
  if (!dataUrl || !dataUrl.startsWith('data:')) return dataUrl || '';
  try {
    const [head, b64] = dataUrl.split(',');
    const mime = head.match(/data:([^;]+)/)?.[1] || 'image/png';
    const bin = atob(b64), arr = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) arr[i] = bin.charCodeAt(i);
    return URL.createObjectURL(new Blob([arr], { type: mime }));
  } catch { return dataUrl; }
}

/** 增量同步头像缓存：仅在 avatarGen 变更或新账号出现时解码一次为 blob: URL，避免重复 IPC 与 Base64 解码 */
export function syncAvatarCache(accounts, gen) {
  const cache = STATE.avatarCache;
  const genChanged = gen !== STATE.avatarGen;
  if (genChanged) STATE.avatarGen = gen || 0;
  const alive = new Set();
  for (const a of accounts || []) {
    alive.add(a.uid);
    if (a.avatar !== undefined) {
      const old = cache.get(a.uid);
      if (old?.startsWith('blob:')) URL.revokeObjectURL(old);
      cache.set(a.uid, a.avatar ? dataUrlToBlobUrl(a.avatar) : '');
    }
    a.avatar = cache.get(a.uid) || '';
  }
  for (const [uid, url] of cache) {
    if (!alive.has(uid)) {
      if (url?.startsWith('blob:')) URL.revokeObjectURL(url);
      cache.delete(uid);
    }
  }
}

export const PALETTES = [
  ['navy', '深蓝银行', '#1E3A8A'], ['graphite', '石墨中性', '#334155'],
  ['indigo', '靛紫科技', '#4F46E5'], ['ink', '墨金极简', '#171717'],
  ['alipay', '海蓝清透', '#0958D9'], ['wechat', '翡翠森绿', '#0A7D3E'],
  ['sky', '晴空浅蓝', '#0369A1'], ['amber', '暖橙活力', '#C2410C'],
];

export const DEFAULT_CONFIG = {
  concurrency: 3, interval: 1.2, auto_query_on_start: false, keepalive_hours: 0,
  cache_profile: true, close_to_tray: true, request_timeout: 15, history_keep_days: 0, palette: 'navy',
};

const ESC_MAP = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
export const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ESC_MAP[c]);
export const yuan = v => v == null ? '--' : (v / 100).toFixed(2);
export const yuanDelta = v => v == null ? '' : (v > 0 ? '+' : '') + (v / 100).toFixed(2);
export const intFmt = v => v == null ? '--' : Number(v).toLocaleString();
export const fullTime = ts => ts > 0 ? new Date(ts * 1000).toLocaleString('zh-CN', { hour12: false }) : '--';
export const signalBars = sc => { const n = Number(sc); return isFinite(n) && n > 0 ? Math.max(1, Math.min(5, Math.round(n / 200))) : 0; };

export const isYesterday = (base, today) =>
  !!(base && today && Math.round((new Date(today + 'T00:00:00') - new Date(base + 'T00:00:00')) / 86400000) === 1);

export function relTime(ts) {
  if (!ts || ts <= 0) return '--';
  const d = new Date(ts * 1000), now = new Date(), sec = Math.floor((now - d) / 1000);
  if (sec < 60) return '刚刚';
  const pad = n => String(n).padStart(2, '0');
  if (d.toDateString() === now.toDateString()) return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  const y = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
  if (d.toDateString() === y.toDateString()) return '昨天';
  const days = Math.floor(sec / 86400);
  return days < 30 ? `${days} 天前` : `${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

export function levelClass(s) {
  s = String(s || '');
  if (/极高|极好|优秀|卓越/.test(s)) return 'good';
  if (/良好/.test(s)) return 'ok';
  if (/一般|普通/.test(s)) return 'mid';
  return /较差|偏低|差|低/.test(s) ? 'bad' : 'none';
}

export function whiteMeta(st, msg = '') {
  const tip = msg ? `（${msg}）` : '';
  if (st === 'white') return { text: '白号', cls: 'white', title: `检测结果：白号${tip}` };
  if (st === 'black') return { text: '黑号', cls: 'black', title: `检测结果：黑号${tip}` };
  if (st === 'invalid') return { text: '失效', cls: 'invalid', title: `活动校验失效${tip}` };
  return { text: '—', cls: 'none', title: '暂未检测' };
}

const CN = { 一: 1, 二: 2, 三: 3, 四: 4, 五: 5, 六: 6, 七: 7, 八: 8, 九: 9 };
function nameSeq(name) {
  const s = String(name || '').trim();
  if (!s || /^QQ\s*\d+$/i.test(s)) return null;
  const m = s.match(/[0-9０-９]+/);
  if (m) return parseInt(m[0].replace(/[０-９]/g, c => String.fromCharCode(c.charCodeAt(0) - 0xFEE0)), 10);
  const cn = s.match(/[一二三四五六七八九]?十[一二三四五六七八九]?|[一二三四五六七八九]/);
  if (!cn) return null;
  const t = cn[0], i = t.indexOf('十');
  return i < 0 ? CN[t] : (i === 0 ? 1 : CN[t[i - 1]]) * 10 + (CN[t[i + 1]] || 0);
}

export function sortAccounts(list) {
  return (list || []).map((a, i) => [a, i, nameSeq(a.displayName)])
    .sort((x, y) => (x[2] == null && y[2] == null ? x[1] - y[1] : x[2] == null ? -1 : y[2] == null ? 1 : x[2] - y[2] || x[1] - y[1]))
    .map(p => p[0]);
}

export function visibleAccounts() {
  const q = STATE.search.trim().toLowerCase();
  let list = (STATE.accounts || []).filter(a => {
    if (STATE.filter === 'issue' && a.statusLevel !== 'bad' && a.statusLevel !== 'warn') return false;
    if ((STATE.filter === 'white' || STATE.filter === 'black') && a.whiteStatus !== STATE.filter) return false;
    return !q || `${a.displayName || ''} ${a.nickname || ''} ${a.remark || ''} ${a.qq || ''}`.toLowerCase().includes(q);
  });
  if (STATE.sortBy) {
    const key = STATE.sortBy === 'delta' ? 'deltaQb' : STATE.sortBy, mul = STATE.sortDir === 'asc' ? 1 : -1;
    list = [...list].sort((a, b) => a[key] == null && b[key] == null ? 0 : a[key] == null ? 1 : b[key] == null ? -1 : (a[key] - b[key]) * mul);
  }
  return list;
}

export function applyCustomPalette(hex) {
  const s = String(hex || '#1E3A8A').replace('#', ''), v = s.length === 3 ? s.replace(/./g, c => c + c) : s;
  const rgb = [0, 2, 4].map(i => parseInt(v.slice(i, i + 2), 16) || 0).join(',');
  const r = document.documentElement;
  r.dataset.theme = 'custom';
  r.style.setProperty('--brand', hex);
  r.style.setProperty('--accent', hex);
  r.style.setProperty('--brand-soft', `rgba(${rgb},.14)`);
  r.style.setProperty('--brand-line', `rgba(${rgb},.34)`);
}

export function setTheme(name) {
  if (name === 'custom') return applyCustomPalette(STATE.config?.customColor || '#1E3A8A');
  const r = document.documentElement;
  ['--brand', '--accent', '--brand-soft', '--brand-line'].forEach(k => r.style.removeProperty(k));
  r.dataset.theme = name || 'navy';
}
