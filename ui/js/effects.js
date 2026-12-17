// effects.js —— 完整鼠标悬浮特效（KPI 3D 倾斜+光斑、列表行光斑跟随、点击水波纹、入场与图表动效；进入时缓存 rect 避免布局抖动）

const REDUCE = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
const EASE = 'cubic-bezier(.16,1,.3,1)';
const EASE_BACK = 'cubic-bezier(.34,1.42,.5,1)';

export function initEffects() {
  document.querySelectorAll('.kpi').forEach((el, i) => el.style.setProperty('--i', i));
  if (REDUCE) return;

  // 1. KPI 3D 指针倾斜 + 光斑跟随（仅 pointerenter 读一次包围盒）
  document.querySelectorAll('.kpis .kpi').forEach(card => {
    let rect = null, raf = 0, mx = 0, my = 0;
    card.addEventListener('pointerenter', () => { rect = card.getBoundingClientRect(); });
    card.addEventListener('pointermove', e => {
      mx = e.clientX; my = e.clientY;
      if (raf || !rect) return;
      raf = requestAnimationFrame(() => {
        raf = 0;
        if (!rect) return;
        const px = (mx - rect.left) / rect.width, py = (my - rect.top) / rect.height;
        card.style.setProperty('--mx', (px * 100).toFixed(1) + '%');
        card.style.setProperty('--my', (py * 100).toFixed(1) + '%');
        card.style.transform = `perspective(780px) rotateX(${((0.5 - py) * 9).toFixed(2)}deg) rotateY(${((px - 0.5) * 11).toFixed(2)}deg) translateY(-4px)`;
      });
    });
    card.addEventListener('pointerleave', () => { rect = null; card.style.transform = ''; });
  });

  // 2. 列表行光斑跟随（事件委托 + 仅换行时缓存包围盒）
  const rows = document.getElementById('rows');
  if (rows) {
    let raf = 0, cur = null, rect = null, cx = 0, cy = 0;
    rows.addEventListener('pointermove', e => {
      const row = e.target.closest('.row');
      if (!row) return;
      if (row !== cur) { cur = row; rect = row.getBoundingClientRect(); }
      cx = e.clientX; cy = e.clientY;
      if (raf) return;
      raf = requestAnimationFrame(() => {
        raf = 0;
        if (!cur?.isConnected || !rect) return;
        cur.style.setProperty('--mx', ((cx - rect.left) / rect.width * 100).toFixed(1) + '%');
        cur.style.setProperty('--my', ((cy - rect.top) / rect.height * 100).toFixed(1) + '%');
      });
    });
    rows.addEventListener('pointerleave', () => { cur = rect = null; });
  }

  // 3. 点击水波纹（事件委托）
  document.addEventListener('pointerdown', e => {
    const b = e.target.closest('.btn,.iconbtn,.cap,.theme-tile,.data-card,.fp');
    if (!b || b.disabled) return;
    const r = b.getBoundingClientRect(), d = Math.max(r.width, r.height) * 1.15;
    const s = document.createElement('span');
    s.className = 'ripple';
    s.style.cssText = `width:${d}px;height:${d}px;left:${e.clientX - r.left - d / 2}px;top:${e.clientY - r.top - d / 2}px`
      + (b.classList.contains('btn-primary') ? ';background:radial-gradient(circle,rgba(255,255,255,.7),transparent 70%)' : '');
    b.appendChild(s);
    setTimeout(() => s.remove(), 600);
  });
}

export function animateChartIn() {
  if (REDUCE || document.getElementById('chartCard')?.classList.contains('collapsed')) return;
  document.querySelectorAll('#chart .col .bar:not(.flat)').forEach((b, i) =>
    b.animate([{ transform: 'scaleY(0)' }, { transform: 'scaleY(1)' }], { duration: 420, delay: 20 + i * 16, easing: EASE }));
}

export function enterAnimation() {
  if (REDUCE) return;
  document.querySelectorAll('.kpis .kpi').forEach((el, i) =>
    el.animate([{ opacity: 0, transform: 'translateY(14px)' }, { opacity: 1, transform: 'none' }], { duration: 480, delay: 40 + i * 65, easing: EASE_BACK }));
  animateChartIn();
  document.querySelectorAll('#rows .row').forEach((el, i) =>
    el.animate([{ opacity: 0, transform: 'translateX(-12px)' }, { opacity: 1, transform: 'none' }], { duration: 420, delay: 140 + Math.min(i, 10) * 26, easing: EASE_BACK }));
}

export function countUp() {
  if (REDUCE) return;
  document.querySelectorAll('.kpi .k-num').forEach(el => {
    const raw = el.textContent.trim(), m = raw.match(/^([+-]?)([\d,]+(?:\.\d+)?)$/);
    if (!m) return;
    const sign = m[1], dec = (m[2].split('.')[1] || '').length, target = parseFloat(m[2].replace(/,/g, ''));
    let t0 = 0;
    requestAnimationFrame(function step(ts) {
      const p = Math.min(1, (ts - (t0 ||= ts)) / 620);
      const v = target * (1 - Math.pow(1 - p, 3));
      el.textContent = p < 1 ? sign + (dec ? v.toFixed(dec) : Math.round(v).toLocaleString()) : raw;
      if (p < 1) requestAnimationFrame(step);
    });
  });
}
