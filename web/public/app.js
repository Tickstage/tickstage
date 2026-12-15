const TPS = 20;
const RATES = [0.1, 0.25, 0.5, 1];
const view = document.getElementById('view');
const tray = document.getElementById('tray');
const toastEl = document.getElementById('toast');
const searchEl = document.getElementById('search');
const refreshBtn = document.getElementById('refresh');

const state = {
  lib: null,
  loadError: null,
  q: '',
  status: 'all',
  work: 'all',
  sort: 'work',
  compare: [],
  libraryScroll: 0,
};
let cleanup = [];

// ---------- 小工具 ----------
function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props ?? {})) {
    if (v == null || v === false) continue;
    if (k === 'class') el.className = v;
    else if (k === 'dataset') Object.assign(el.dataset, v);
    else if (k === 'style') el.style.cssText = v;
    else if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else if (v === true) el.setAttribute(k, '');
    else el.setAttribute(k, v);
  }
  for (const kid of kids.flat(Infinity)) {
    if (kid == null || kid === false) continue;
    el.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
  }
  return el;
}
const enc = encodeURIComponent;
const svgNS = 'http://www.w3.org/2000/svg';
function pix(d, cls = 'pix') {
  const s = document.createElementNS(svgNS, 'svg');
  s.setAttribute('viewBox', '0 0 8 8');
  s.setAttribute('class', cls);
  s.setAttribute('aria-hidden', 'true');
  s.setAttribute('shape-rendering', 'crispEdges');
  const p = document.createElementNS(svgNS, 'path');
  p.setAttribute('fill', 'currentColor');
  p.setAttribute('d', d);
  s.append(p);
  return s;
}
const ICON = {
  play: 'M2 1h1v6H2zM3 2h1v4H3zM4 3h1v2H4zM5 3h1v2H5z',
  pause: 'M2 1h2v6H2zM5 1h2v6H5z',
  stepBack: 'M1 1h1v6H1zM5 1h1v6H5zM4 2h1v4H4zM3 3h1v2H3z',
  stepFwd: 'M6 1h1v6H6zM2 1h1v6H2zM3 2h1v4H3zM4 3h1v2H4z',
  loop: 'M2 1h4v1H2zM1 2h1v3H1zM6 2h1v1H6zM5 1h1v3H5zM2 6h4v1H2zM6 3h1v3H6zM2 4h1v3H2zM1 5h1v1H1z',
  swap: 'M1 2h5v1H1zM5 1h1v1H5zM5 3h1v1H5zM2 5h5v1H2zM2 4h1v1H2zM2 6h1v1H2z',
  down: 'M3 0h2v4H3zM1 3h6v1H1zM2 4h4v1H2zM3 5h2v1H3zM0 7h8v1H0z',
  back: 'M3 1h1v1H3zM2 2h1v1H2zM1 3h6v2H1zM2 5h1v1H2zM3 6h1v1H3z',
  warn: 'M3 0h2v1H3zM3 1h2v4H3zM3 6h2v2H3z',
  check: 'M6 1h1v2H6zM5 3h1v1H5zM4 4h1v1H4zM1 4h1v1H1zM2 5h2v1H2zM3 6h1v1H3z',
  box: 'M1 1h6v1H1zM1 2h1v5H1zM6 2h1v5H6zM2 6h4v1H2zM3 3h2v1H3z',
  x: 'M1 1h2v1H1zM5 1h2v1H5zM2 2h1v1H2zM5 2h1v1H5zM3 3h2v2H3zM2 5h1v1H2zM5 5h1v1H5zM1 6h2v1H1zM5 6h2v1H5z',
  plus: 'M3 1h2v6H3zM1 3h6v2H1z',
  soundOn: 'M0 3h2v2H0zM2 2h1v4H2zM3 1h1v6H3zM5 3h1v2H5zM6 1h1v1H6zM7 2h1v4H7zM6 6h1v1H6z',
  soundOff: 'M0 3h2v2H0zM2 2h1v4H2zM3 1h1v6H3zM5 2h1v1H5zM7 2h1v1H7zM6 3h1v2H6zM5 5h1v1H5zM7 5h1v1H7z',
};
function fmtBytes(n) {
  if (n == null) return '—';
  if (n < 1024) return `${n} B`;
  if (n < 1048576) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1048576).toFixed(1)} MB`;
}
function fmtSec(s, digits = 1) {
  if (s == null || !Number.isFinite(s)) return '—';
  return `${s.toFixed(digits)}s`;
}
function fmtClock(t) {
  const m = Math.floor(t / 60);
  const s = t - m * 60;
  return `${String(m).padStart(2, '0')}:${s.toFixed(2).padStart(5, '0')}`;
}
function mediaUrl(e, name, download = false) {
  const f = e.files[name];
  const q = new URLSearchParams({ v: String(f?.mtimeMs ?? 0) });
  if (download) q.set('download', '1');
  return `media/${enc(e.key)}/${enc(name)}?${q}`;
}
const has = (e, name) => !!e.files?.[name]?.ok;
function toast(text) {
  toastEl.textContent = text;
  toastEl.classList.add('show');
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => toastEl.classList.remove('show'), 2600);
}
// 同一个 id 出现在多个目录时，用所在目录区分。
function whereOf(e) {
  const parent = e.rel === '.' ? '' : e.rel.split('/').slice(0, -1).join('/');
  return `${state.lib.roots.length > 1 ? `${state.lib.roots[e.rootIndex]?.input ?? e.rootIndex}/` : ''}${parent}` || '.';
}
function idLabel(e) {
  return e.dupId ? `${e.id} @ ${whereOf(e)}` : e.id;
}
function entryByKey(key) {
  return state.lib?.entries.find((e) => e.key === key) ?? null;
}

const STATE_LABEL = { preview: '离线预览', failed: '渲染失败', broken: '报告异常' };
function badges(e, { compact = false } = {}) {
  const out = [];
  if (e.state === 'broken') out.push(h('span', { class: 'tag tag-broken' }, pix(ICON.x), '报告异常'));
  else if (e.state === 'failed') out.push(h('span', { class: 'tag tag-failed' }, pix(ICON.x), '渲染失败'));
  if (e.verified) out.push(h('span', { class: 'tag tag-verified', title: `实机验证记录字段齐全，且与当前文件对应（${e.verification.coverage}）。记录为自述，哈希一致不证明真伪。` }, pix(ICON.check), '实机验证通过'));
  else if (e.verification?.present) out.push(h('span', { class: 'tag tag-stale', title: e.verification.reason ?? '' }, pix(ICON.warn), '验证不符'));
  if (e.hasPreview) out.push(h('span', { class: 'tag tag-preview', title: '有离线渲染的预览视频；预览不等于 Minecraft 里的实际效果' }, '有预览'));
  if (e.exported) out.push(h('span', { class: 'tag tag-exported', title: '有内容非空的安装包' }, pix(ICON.box), '已导出'));
  else if (e.packages?.some((n) => e.packageInfo?.[n]?.replayArchive)) out.push(h('span', { class: 'tag tag-failed', title: '登记的“安装包”其实是作品/重放归档，安装不了' }, pix(ICON.box), '不是安装包'));
  else if (e.packages?.length) out.push(h('span', { class: 'tag tag-failed', title: '安装包是空壳，不算已导出' }, pix(ICON.box), '空壳包'));
  const pres = presentationTag(e);
  if (pres) out.push(pres);
  if (e.acceptance?.present) out.push(acceptanceTag(e));
  const rp = replayTag(e);
  if (rp) out.push(rp);
  const au = audioTag(e);
  if (au) out.push(au);
  const warnCount = (e.reportWarnings?.length ?? 0) + (e.notes?.length ?? 0);
  if (warnCount && !compact) out.push(h('span', { class: 'tag tag-warn', title: '警告数' }, pix(ICON.warn), String(warnCount)));
  return out;
}

const REPLAY_TAG = {
  ok: ['tag-replay', '可独立重放', '便携包逐文件核对通过：解压“仅便携包”ZIP 后可直接 ./tickstage validate --strict'],
  'self-contained': ['tag-replay-plain', '场景自包含', '场景没有外部依赖，作品目录本身就能重放'],
  private: ['tag-stale', '便携包含本机路径', '便携包核对通过，但含本机绝对路径，默认不共享'],
  invalid: ['tag-failed', '重放包异常', '便携包缺件、被改动或越界，不能独立重放'],
  missing: ['tag-failed', '缺便携包', '场景依赖外部资源，但没有便携包，离开原仓库无法重放'],
  failed: ['tag-failed', '便携包生成失败', 'render 时便携包生成失败'],
  'needs-local': ['tag-stale', '声音需本机资源', '便携包核对通过，但声音用本机原版资源或来源无法核实：画面可重放，声音不能完整重放'],
};
const AUDIO_TAG = {
  original: ['tag-replay-plain', '原创声音'],
  'local-only': ['tag-stale', '本机试听'],
  unverified: ['tag-failed', '声音来源存疑'],
  'original-bad': ['tag-failed', '音轨与记录不符'],
};
function audioTag(e) {
  const t = AUDIO_TAG[e.audio?.state];
  return t ? h('span', { class: `tag ${t[0]}`, title: e.audio.label }, pix(e.audio.state === 'original' ? ICON.check : ICON.warn), t[1]) : null;
}
function replayTag(e) {
  const t = REPLAY_TAG[e.replay?.state];
  if (!t) return null;
  return h('span', { class: `tag ${t[0]}`, title: `${t[2]}${e.replay.label ? `（${e.replay.label}）` : ''}` }, pix(e.replay.state === 'ok' ? ICON.check : e.replay.state === 'self-contained' ? ICON.box : ICON.warn), t[1]);
}
const PRES_TAG = {
  'target-preview': ['tag-target', '按资源包渲染'],
  draft: ['tag-draft', '仅草稿'],
  'target-preview-unverified': ['tag-stale', '呈现存疑'],
  unknown: ['tag-stale', '呈现方式未知'],
};
function presentationTag(e) {
  const p = e.presentation;
  if (!p?.release && p?.mode === 'scene') return null;
  const t = PRES_TAG[p?.mode];
  return t ? h('span', { class: `tag ${t[0]}`, title: p.label }, t[1]) : null;
}
const OVERALL = {
  passed: '整体验收通过', pending_signoff: '待整体签收', failed: '有项未通过', partial: '部分已测', untested: '未实机验收', unbound: '验收不对应', unknown: '验收无法解读',
};
function acceptanceTag(e) {
  const a = e.acceptance;
  const n = a.counts ? `${a.counts.passed}/5` : '';
  return h('span', { class: `tag ${a.passed && e.verified ? 'tag-verified' : a.overall === 'failed' || a.overall === 'unbound' ? 'tag-failed' : 'tag-stale'}`, title: `当前实机验收：${OVERALL[a.overall] ?? a.overall}（五项中通过 ${a.counts?.passed ?? 0} 项）` },
    `验收 ${n}`.trim(), h('small', {}, ` ${OVERALL[a.overall] ?? a.overall}`));
}

// ---------- 数据 ----------
async function loadLibrary(refresh = false) {
  refreshBtn.classList.add('spinning');
  try {
    const res = await fetch(`api/library${refresh ? '?refresh=1' : ''}`, { cache: 'no-store' });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    state.lib = await res.json();
    const seen = new Map();
    for (const e of state.lib.entries) seen.set(e.id, (seen.get(e.id) ?? 0) + 1);
    for (const e of state.lib.entries) e.dupId = seen.get(e.id) > 1;
    state.loadError = null;
    state.compare = state.compare.filter((k) => entryByKey(k));
    if (state.work !== 'all' && !state.lib.entries.some((e) => e.work === state.work)) state.work = 'all';
  } catch (err) {
    state.loadError = err;
  } finally {
    refreshBtn.classList.remove('spinning');
  }
}

function matches(e) {
  if (state.status !== 'all') {
    const ok = {
      preview: e.hasPreview,
      verified: e.verified,
      mismatch: !e.verified && e.verification?.present,
      exported: e.exported,
      replay: e.replay?.state === 'ok' || e.replay?.state === 'self-contained',
      'replay-bad': ['invalid', 'missing', 'failed', 'private', 'needs-local'].includes(e.replay?.state),
      failed: e.state === 'failed',
      broken: e.state === 'broken',
    }[state.status];
    if (!ok) return false;
  }
  if (state.work !== 'all' && e.work !== state.work) return false;
  const q = state.q.trim().toLowerCase();
  if (!q) return true;
  const hay = [e.title, e.id, e.work, e.rel, e.seed, e.variant, e.effect, e.error, e.brokenReason, e.replay?.label, e.audio?.present ? e.audio.label : null, e.presentation?.release ? e.presentation.label : null, ...e.reportWarnings.map((w) => `${w.code ?? ''} ${w.message ?? ''}`), ...e.notes]
    .filter((x) => x != null).join(' ').toLowerCase();
  return q.split(/\s+/).every((part) => hay.includes(part));
}

// ---------- 路由 ----------
function parseHash() {
  const raw = location.hash.replace(/^#\/?/, '');
  const [kind, ...rest] = raw.split('/');
  if (kind === 'v' && rest[0]) return { name: 'detail', key: decodeURIComponent(rest[0]) };
  if (kind === 'c' && rest[0] && rest[1]) return { name: 'compare', a: decodeURIComponent(rest[0]), b: decodeURIComponent(rest[1]) };
  return { name: 'library' };
}
const hrefDetail = (key) => `#/v/${enc(key)}`;
const hrefCompare = (a, b) => `#/c/${enc(a)}/${enc(b)}`;

let lastRoute = 'library';
async function route() {
  for (const fn of cleanup) fn();
  cleanup = [];
  if (lastRoute === 'library') state.libraryScroll = window.scrollY;
  if (!state.lib && !state.loadError) {
    view.replaceChildren(h('div', { class: 'loading' }, h('span', { class: 'loading-pix' }), '正在扫描作品目录…'));
    await loadLibrary();
  }
  const r = parseHash();
  document.body.dataset.route = r.name;
  if (r.name === 'detail') renderDetail(r.key);
  else if (r.name === 'compare') renderCompare(r.a, r.b);
  else renderLibrary();
  renderTray();
  if (r.name === 'library') window.scrollTo(0, lastRoute === 'library' ? window.scrollY : state.libraryScroll);
  else window.scrollTo(0, 0);
  lastRoute = r.name;
}
window.addEventListener('hashchange', route);

// ---------- 作品库 ----------
function renderLibrary() {
  document.title = 'Tickstage 作品库';
  if (state.loadError) {
    view.replaceChildren(emptyState('连不上查看器服务', `确认终端里的 serve.mjs 还在运行，然后点右上角“刷新”。（${state.loadError.message}）`));
    return;
  }
  const lib = state.lib;
  const all = lib.entries;
  const counts = {
    all: all.length,
    preview: all.filter((e) => e.hasPreview).length,
    verified: all.filter((e) => e.verified).length,
    mismatch: all.filter((e) => !e.verified && e.verification?.present).length,
    exported: all.filter((e) => e.exported).length,
    replay: all.filter((e) => e.replay?.state === 'ok' || e.replay?.state === 'self-contained').length,
    'replay-bad': all.filter((e) => ['invalid', 'missing', 'failed', 'private', 'needs-local'].includes(e.replay?.state)).length,
    failed: all.filter((e) => e.state === 'failed').length,
    broken: all.filter((e) => e.state === 'broken').length,
  };
  const works = [...new Set(all.map((e) => e.work))].sort((a, b) => a.localeCompare(b, 'zh-CN'));
  const shown = all.filter(matches);

  const chips = [['all', '全部'], ['preview', '有预览'], ['exported', '已导出'], ['verified', '实机验证通过'], ['mismatch', '验证不符'], ['replay', '可重放'], ['replay-bad', '重放受阻'], ['failed', '渲染失败'], ['broken', '报告异常']]
    .filter(([k]) => k === 'all' || counts[k] > 0 || state.status === k)
    .map(([k, label]) => h('button', {
      class: `chip chip-${k}`, type: 'button', 'aria-pressed': String(state.status === k),
      onclick: () => { state.status = k; renderLibrary(); },
    }, h('span', { class: 'chip-pip' }), label, h('span', { class: 'chip-n' }, counts[k])));

  const workSel = h('select', { class: 'select', 'aria-label': '按作品筛选', onchange: (ev) => { state.work = ev.target.value; renderLibrary(); } },
    h('option', { value: 'all' }, `全部作品（${works.length}）`),
    works.map((w) => h('option', { value: w, selected: state.work === w }, `${w}（${all.filter((e) => e.work === w).length}）`)));
  const sortSel = h('select', { class: 'select', 'aria-label': '排列方式', onchange: (ev) => { state.sort = ev.target.value; renderLibrary(); } },
    [['work', '按作品分组'], ['recent', '最近渲染'], ['title', '按标题']].map(([v, l]) => h('option', { value: v, selected: state.sort === v }, l)));

  const rootsLine = h('p', { class: 'roots' }, lib.roots.map((r) => h('span', { class: r.ok ? 'root' : 'root root-bad', title: r.path },
    r.ok ? pix(ICON.box) : pix(ICON.warn), h('code', {}, r.input), r.ok ? ` · ${r.count} 个版本` : ` · ${r.problem}`)),
  h('span', { class: 'root-time' }, `扫描于 ${new Date(lib.scannedAt).toLocaleTimeString('zh-CN', { hour12: false })}`));

  const head = h('section', { class: 'lib-head' },
    h('div', { class: 'lib-title' },
      h('h1', {}, '作品', h('span', { class: 'count' }, all.length)),
      rootsLine),
    h('div', { class: 'filters' }, h('div', { class: 'chips', role: 'group', 'aria-label': '按状态筛选' }, chips), h('div', { class: 'selects' }, workSel, sortSel)));

  const body = [];
  for (const issue of lib.issues) body.push(h('p', { class: 'notice' }, pix(ICON.warn), issue));
  if (all.length === 0) {
    const good = lib.roots.filter((r) => r.ok);
    body.push(good.length === 0
      ? emptyState('目录不可用', lib.roots.map((r) => `${r.input}：${r.problem}。`).join(' ') + ' 换一个目录重新启动：node studio/web/serve.mjs <渲染产物目录>')
      : emptyState('这里还没有作品', `在 ${good.map((r) => r.input).join('、')} 下没有找到 report.json。用 CLI 渲染一个作品到这个目录后，点右上角“刷新”。`));
  } else if (shown.length === 0) {
    body.push(emptyState('没有符合条件的作品', '换个关键词，或者清除筛选。', h('button', {
      class: 'btn', type: 'button', onclick: () => { state.q = ''; searchEl.value = ''; state.status = 'all'; state.work = 'all'; renderLibrary(); },
    }, '清除筛选')));
  } else if (state.sort === 'work') {
    const groups = new Map();
    for (const e of shown) {
      if (!groups.has(e.work)) groups.set(e.work, []);
      groups.get(e.work).push(e);
    }
    const shelf = h('div', { class: 'shelves' });
    body.push(shelf);
    for (const [work, list] of [...groups].sort((a, b) => b[1].length - a[1].length || a[0].localeCompare(b[0], 'zh-CN'))) {
      shelf.append(h('section', { class: 'work', style: `--n:${list.length}` },
        h('header', { class: 'work-head' }, h('h2', {}, work), h('span', { class: 'work-n' }, `${list.length} 个版本`),
          list.length >= 2 && list.filter((e) => has(e, 'preview')).length >= 2
            ? h('a', { class: 'work-compare', href: hrefCompare(list.filter((e) => has(e, 'preview'))[0].key, list.filter((e) => has(e, 'preview'))[1].key) }, pix(ICON.swap), '比较前两版')
            : null),
        h('div', { class: 'grid' }, list.map(card))));
    }
  } else {
    const sorted = [...shown].sort(state.sort === 'recent'
      ? (a, b) => (b.files.report?.mtimeMs ?? 0) - (a.files.report?.mtimeMs ?? 0)
      : (a, b) => a.title.localeCompare(b.title, 'zh-CN'));
    body.push(h('div', { class: 'grid grid-flat' }, sorted.map(card)));
  }
  view.replaceChildren(head, ...body);
}

function emptyState(title, text, action) {
  return h('div', { class: 'empty' },
    h('div', { class: 'empty-art', 'aria-hidden': 'true' }, Array.from({ length: 12 }, (_, i) => h('i', { style: `--i:${i}` }))),
    h('h2', {}, title), h('p', {}, text), action ?? null);
}

function card(e) {
  const playable = has(e, 'preview');
  const ratio = e.width && e.height ? `${e.width} / ${e.height}` : '16 / 9';
  const media = h('a', { class: 'card-media', href: hrefDetail(e.key), style: `aspect-ratio:${ratio}`, 'aria-label': `打开 ${e.title}` });
  if (has(e, 'cover')) {
    const img = h('img', { src: mediaUrl(e, 'cover'), alt: '', loading: 'lazy', decoding: 'async' });
    img.addEventListener('error', () => img.replaceWith(placeholder('封面图读取失败')));
    media.append(img);
  } else if (e.state === 'broken') media.append(placeholder('report.json 无法解析', 'broken'));
  else if (e.state === 'failed') media.append(placeholder(e.error ?? '渲染失败，没有画面', 'failed'));
  else media.append(placeholder(playable ? '没有封面图' : '没有画面'));
  if (e.durationSec != null) media.append(h('span', { class: 'dur' }, fmtSec(e.durationSec), h('small', {}, ` ${e.durationTicks}t`)));
  if (playable && matchMedia('(hover: hover) and (pointer: fine)').matches) {
    let timer;
    let vid;
    media.addEventListener('pointerenter', () => {
      timer = setTimeout(() => {
        vid = h('video', { class: 'hover-vid', src: mediaUrl(e, 'preview'), muted: true, loop: true, playsinline: true, preload: 'auto' });
        vid.muted = true;
        vid.addEventListener('playing', () => media.classList.add('is-playing'));
        vid.addEventListener('error', () => vid?.remove());
        media.append(vid);
        vid.play().catch(() => {});
      }, 140);
    });
    media.addEventListener('pointerleave', () => {
      clearTimeout(timer);
      media.classList.remove('is-playing');
      if (vid) { vid.pause(); vid.removeAttribute('src'); vid.load(); vid.remove(); vid = null; }
    });
  }
  const inCompare = state.compare.includes(e.key);
  const meta = [idLabel(e), e.variant ? `变体 ${e.variant}` : null, e.seed != null ? `种子 ${e.seed}` : null].filter(Boolean).join(' · ');
  return h('article', { class: `card state-${e.state}${e.verified ? ' is-verified' : ''}` },
    media,
    h('div', { class: 'card-body' },
      h('div', { class: 'card-line' },
        h('a', { class: 'card-title', href: hrefDetail(e.key) }, e.title),
        playable ? h('button', {
          class: 'pick', type: 'button', 'aria-pressed': String(inCompare), title: inCompare ? '移出比较' : '加入比较', dataset: { key: e.key },
          'aria-label': `加入或移出比较：${e.title}`,
          onclick: () => toggleCompare(e.key),
        }, pix(inCompare ? ICON.check : ICON.plus)) : null),
      h('div', { class: 'card-meta' }, meta),
      h('div', { class: 'card-tags' }, badges(e))));
}

function placeholder(text, kind = 'none') {
  return h('div', { class: `ph ph-${kind}` }, h('span', {}, text));
}

function toggleCompare(key) {
  const i = state.compare.indexOf(key);
  if (i >= 0) state.compare.splice(i, 1);
  else {
    state.compare.push(key);
    if (state.compare.length > 2) state.compare.shift();
  }
  for (const btn of view.querySelectorAll('.pick')) {
    const on = state.compare.includes(btn.dataset.key);
    btn.setAttribute('aria-pressed', String(on));
    btn.title = on ? '移出比较' : '加入比较';
    btn.replaceChildren(pix(on ? ICON.check : ICON.plus));
  }
  renderTray();
}

function renderTray() {
  const r = parseHash();
  if (r.name !== 'library' || state.compare.length === 0) {
    tray.hidden = true;
    document.body.classList.remove('has-tray');
    return;
  }
  tray.hidden = false;
  document.body.classList.add('has-tray');
  const slots = [0, 1].map((i) => {
    const e = entryByKey(state.compare[i]);
    return e
      ? h('div', { class: 'slot' }, h('b', {}, i ? 'B' : 'A'),
        has(e, 'cover') ? h('img', { src: mediaUrl(e, 'cover'), alt: '' }) : null,
        h('span', {}, e.title, h('small', {}, e.id)),
        h('button', { class: 'slot-x', type: 'button', 'aria-label': `移出 ${e.title}`, onclick: () => toggleCompare(e.key) }, pix(ICON.x)))
      : h('div', { class: 'slot slot-empty' }, h('b', {}, i ? 'B' : 'A'), h('span', {}, '再选一个版本'));
  });
  const ready = state.compare.length === 2;
  tray.replaceChildren(h('div', { class: 'tray-inner' }, slots,
    h('a', { class: `btn btn-accent${ready ? '' : ' disabled'}`, href: ready ? hrefCompare(state.compare[0], state.compare[1]) : null, 'aria-disabled': String(!ready) }, pix(ICON.swap), '对齐比较')));
}

// ---------- 播放与同步 ----------
function videoEl(e, { label } = {}) {
  const v = h('video', { src: mediaUrl(e, 'preview'), preload: 'auto', playsinline: true, muted: true, poster: has(e, 'cover') ? mediaUrl(e, 'cover') : null });
  v.muted = true;
  const wrap = h('div', { class: 'screen', style: `aspect-ratio:${e.width && e.height ? `${e.width} / ${e.height}` : '16 / 9'}` }, v);
  if (label) wrap.append(h('span', { class: 'screen-label' }, h('b', {}, label), h('i', { class: 'ear', title: '正在试听这一版' }, pix(ICON.soundOn)), e.title, h('small', {}, idLabel(e))));
  v.addEventListener('error', () => {
    const code = v.error?.code;
    const why = code === 4 ? '浏览器无法解码这个视频（需要 H.264/MP4），或文件已损坏。' : code === 2 ? '读取视频时网络中断。' : '视频无法播放，可能已被删除或正在重新渲染。';
    wrap.classList.add('screen-error');
    wrap.append(h('div', { class: 'screen-msg' }, pix(ICON.warn), h('p', {}, why), h('a', { class: 'btn', href: mediaUrl(e, 'preview', true) }, pix(ICON.down), '下载视频')));
  });
  return { v, wrap };
}

function createTransport(videos, { fps = 30, frameRates = [], ticks = TPS, onTime, onPlayError } = {}) {
  const start = (v) => v.play().catch((err) => onPlayError?.(v, err));
  let rate = 1;
  let loop = true;
  let playing = false;
  let raf = 0;
  let t = 0;
  const dur = (v) => (Number.isFinite(v.duration) && v.duration > 0 ? v.duration : 0);
  const total = () => Math.max(0, ...videos.map(dur));
  const master = () => videos.reduce((a, b) => (dur(b) > dur(a) ? b : a));
  const frameCount = () => Math.max(1, Math.round(total() * fps));
  const threshold = () => Math.max(1.5 / fps, 0.08 * rate);

  // 多路画面按实际在屏的帧对齐（docs/gallery.md“同步”）。有声一路由浏览器按音频输出计时：开关声音时它的画面会整体错开一两帧，
  // 它的 currentTime 与在屏帧之间也有偏差，所以比 requestVideoFrameCallback 报告的在屏帧，不比 currentTime。
  // 有声一路（都静音时取主视频）作基准，不跳转也不变速，免得跳音、变调；其余静音的几路微调播放速度去追。
  // 静音一路改速度要滞后零点几秒才体现在画面上，所以每攒满一窗（至少 0.25 秒且覆盖两帧）才调一次，每次只补一半误差。
  // 只有偏出 0.3 秒量级（如一路卡顿缓冲）才直接跳转，同一路 1.5 秒内最多跳一次。
  // 只用于帧率相同的几路：帧率不同时帧格本身错开，实测追了反而更乱。
  const sameRate = videos.every((_, i) => (frameRates[i] || fps) === (frameRates[0] || fps));
  const byFrames = videos.length > 1 && sameRate && 'requestVideoFrameCallback' in HTMLVideoElement.prototype;
  const frame = 1 / (frameRates[0] || fps);
  const shown = videos.map(() => null);
  const seenAt = videos.map(() => 0);
  const jumpedAt = videos.map(() => -Infinity);
  let lags = [];
  let chasing = [];
  let anchor = -1;
  let holdUntil = 0;
  let alive = true;
  if (byFrames) {
    videos.forEach((v, i) => {
      const cb = (at, md) => {
        shown[i] = md.mediaTime;
        seenAt[i] = at;
        if (alive) v.requestVideoFrameCallback(cb);
      };
      v.requestVideoFrameCallback(cb);
    });
  }
  function resetAlign() {
    shown.fill(null);
    lags = videos.map(() => []);
    chasing = videos.map(() => false);
    anchor = -1;
  }
  function align(now) {
    const live = (v) => !v.paused && !v.seeking && v.readyState >= 3;
    const heard = videos.findIndex((v) => !v.muted && v.volume > 0 && live(v));
    const a = heard >= 0 ? heard : videos.indexOf(master());
    if (a !== anchor) {
      anchor = a;
      // 刚开声的一路接上音频输出后，画面会先错开、约 0.4 秒内自己回弹一部分；这时去追会追过头，先等它稳住。
      if (heard >= 0) holdUntil = now + 500;
      videos[a].playbackRate = rate;
      lags = videos.map(() => []);
    }
    // 有的浏览器画面不在视口里时不再报告新帧，旧记录不能当成偏差。
    const fresh = (k) => shown[k] != null && now - seenAt[k] < Math.max(300, ((3 * frame) / rate) * 1000);
    videos.forEach((v, i) => {
      if (i === a) return;
      if (now < holdUntil || !live(v) || !live(videos[a]) || !fresh(i) || !fresh(a)) {
        lags[i] = [];
        chasing[i] = false;
        if (v.playbackRate !== rate) v.playbackRate = rate;
        return;
      }
      const w = lags[i];
      w.push([now, shown[i] - shown[a]]);
      const span = Math.min(0.8, Math.max(0.25, (2 * frame) / rate));
      if (now - w[0][0] < span * 1000) return;
      const e = w.reduce((s, x) => s + x[1], 0) / w.length;
      lags[i] = [];
      if (Math.abs(e) > Math.max(threshold(), 0.3 * rate) && now - jumpedAt[i] > 1500) {
        jumpedAt[i] = now;
        chasing[i] = false;
        v.playbackRate = rate;
        v.currentTime = Math.max(0, v.currentTime - e);
        return;
      }
      // 平均偏差超过 0.3 帧（慢放时为 1.5 个 60 Hz 刷新）开始追，追到三分之一以内停。
      const on = Math.min(0.3 * frame, (1.5 / 60) * rate);
      if (Math.abs(e) > on) chasing[i] = true;
      else if (Math.abs(e) < on / 3) chasing[i] = false;
      const cap = Math.min(0.5, Math.max(0.1, 0.03 / rate));
      const want = chasing[i] ? rate * (1 + Math.max(-cap, Math.min(cap, (-0.5 * e) / (rate * span)))) : rate;
      const r = Math.round(want * 1000) / 1000;
      if (v.playbackRate !== r) v.playbackRate = r;
    });
  }

  const playBtn = h('button', { class: 'tbtn tbtn-play', type: 'button', 'aria-label': '播放', onclick: () => (playing ? pause() : play()) }, pix(ICON.play));
  const backBtn = h('button', { class: 'tbtn', type: 'button', 'aria-label': '上一帧', title: '上一帧（←）', onclick: () => step(-1) }, pix(ICON.stepBack));
  const fwdBtn = h('button', { class: 'tbtn', type: 'button', 'aria-label': '下一帧', title: '下一帧（→）', onclick: () => step(1) }, pix(ICON.stepFwd));
  const loopBtn = h('button', { class: 'tbtn', type: 'button', 'aria-pressed': 'true', 'aria-label': '循环播放', title: '循环', onclick: () => { loop = !loop; loopBtn.setAttribute('aria-pressed', String(loop)); } }, pix(ICON.loop));
  const clock = h('span', { class: 'clock' });
  const rates = h('div', { class: 'rates', role: 'group', 'aria-label': '播放速度' }, RATES.map((r) => h('button', {
    class: 'rate', type: 'button', 'aria-pressed': String(r === rate), onclick: () => setRate(r),
  }, r === 1 ? '1×' : `${r}×`)));
  const fill = h('div', { class: 'scrub-fill' });
  const head = h('div', { class: 'scrub-head' });
  const ruler = h('div', { class: 'ruler' });
  const scrub = h('div', { class: 'scrub', role: 'slider', tabindex: '0', 'aria-label': '时间轴', 'aria-valuemin': '0' }, ruler, fill, head);
  const marks = h('div', { class: 'scrub-ends' });
  const el = h('div', { class: 'transport' },
    h('div', { class: 'scrub-wrap' }, scrub, marks),
    h('div', { class: 'tbar' }, h('div', { class: 'tgroup' }, backBtn, playBtn, fwdBtn, loopBtn), clock, rates));

  function drawRuler() {
    const T = total();
    ruler.replaceChildren();
    marks.replaceChildren();
    if (!T) return;
    const totalTicks = T * ticks;
    const minorEvery = totalTicks > 600 ? 20 : 5;
    const labelEvery = T > 30 ? 10 : T > 12 ? 2 : 1;
    for (let k = 0; k <= totalTicks + 1e-6; k += minorEvery) {
      const sec = k / ticks;
      const major = k % ticks === 0;
      ruler.append(h('i', { class: major ? 'major' : '', style: `left:${(sec / T) * 100}%` }));
      if (major && Math.round(sec) % labelEvery === 0 && sec < T - 0.3) marks.append(h('span', { style: `left:${(sec / T) * 100}%` }, `${Math.round(sec)}s`));
    }
    marks.append(h('span', { class: 'end', style: 'left:100%' }, fmtSec(T, 2)));
    if (videos.length > 1) {
      videos.forEach((v, i) => {
        const d = dur(v);
        if (d && d < T - 0.5 / fps) ruler.append(h('b', { class: 'vend', style: `left:${(d / T) * 100}%`, title: `${'AB'[i]} 在 ${d.toFixed(2)}s 结束` }, `${'AB'[i]} 止`));
      });
    }
    scrub.setAttribute('aria-valuemax', T.toFixed(2));
  }

  function paint() {
    const T = total();
    const p = T ? Math.min(1, t / T) : 0;
    const w = scrub.clientWidth;
    const px = Math.round((p * w) / 4) * 4;
    fill.style.width = `${px}px`;
    head.style.left = `${p * 100}%`;
    const frame = Math.min(frameCount() - 1, Math.floor(t * fps + 1e-4));
    clock.replaceChildren(
      h('b', {}, fmtClock(t)),
      h('span', {}, `tick ${String(Math.floor(t * ticks + 1e-4)).padStart(3, '0')}`),
      h('span', {}, `帧 ${frame + 1}/${frameCount()}`));
    scrub.setAttribute('aria-valuenow', t.toFixed(2));
    scrub.setAttribute('aria-valuetext', `${t.toFixed(2)} 秒，第 ${frame + 1} 帧`);
    playBtn.replaceChildren(pix(playing ? ICON.pause : ICON.play));
    playBtn.setAttribute('aria-label', playing ? '暂停' : '播放');
    onTime?.(t, { playing, total: T });
  }

  function seek(nt) {
    resetAlign();
    t = Math.max(0, Math.min(nt, total()));
    for (const v of videos) {
      const d = dur(v);
      if (!d) continue;
      const target = Math.min(t, d - 0.5 / fps);
      if (Math.abs(v.currentTime - target) > 1e-4) v.currentTime = Math.max(0, target);
    }
    paint();
  }

  function play() {
    if (!total()) return;
    if (t >= total() - 1 / fps) seek(0);
    playing = true;
    resetAlign();
    for (const v of videos) {
      v.playbackRate = rate;
      if (t < dur(v) - 0.5 / fps) start(v);
    }
    cancelAnimationFrame(raf);
    raf = requestAnimationFrame(loopTick);
    paint();
  }

  function pause() {
    playing = false;
    cancelAnimationFrame(raf);
    for (const v of videos) {
      v.pause();
      v.playbackRate = rate;
    }
    seek(master().currentTime);
  }

  function step(dir) {
    if (playing) pause();
    const k = Math.max(0, Math.min(frameCount() - 1, Math.floor(t * fps + 1e-4) + dir));
    seek((k + 0.5) / fps);
  }

  function setRate(r) {
    rate = r;
    for (const v of videos) v.playbackRate = r;
    for (const b of rates.children) b.setAttribute('aria-pressed', String(b.textContent === (r === 1 ? '1×' : `${r}×`)));
  }

  // 主视频取最长的一条作走带时钟，其余跟随；短版播完停在末帧。
  // 不按在屏帧对齐时（帧率不同或浏览器不支持逐帧回调）用旧办法：currentTime 漂移超过阈值就跳转校正。
  function loopTick(now) {
    if (!playing) return;
    const m = master();
    t = m.currentTime;
    for (const v of videos) {
      if (v === m) continue;
      const d = dur(v);
      if (t < d - 0.5 / fps) {
        if (v.paused) start(v);
        if (!byFrames && Math.abs(v.currentTime - t) > threshold()) v.currentTime = t;
      } else if (!v.paused) {
        v.pause();
        v.currentTime = Math.max(0, d - 0.5 / fps);
      }
    }
    if (byFrames) align(now);
    if (m.ended || t >= dur(m) - 1e-3) {
      if (loop) {
        seek(0);
        for (const v of videos) start(v);
      } else {
        playing = false;
        for (const v of videos) v.pause();
        t = total();
        paint();
        return;
      }
    }
    paint();
    raf = requestAnimationFrame(loopTick);
  }

  let dragResume = false;
  function timeFromX(x) {
    const r = scrub.getBoundingClientRect();
    return ((x - r.left) / r.width) * total();
  }
  scrub.addEventListener('pointerdown', (ev) => {
    if (!total()) return;
    scrub.setPointerCapture(ev.pointerId);
    dragResume = playing;
    if (playing) pause();
    scrub.classList.add('dragging');
    seek(timeFromX(ev.clientX));
  });
  scrub.addEventListener('pointermove', (ev) => {
    if (scrub.hasPointerCapture(ev.pointerId)) seek(timeFromX(ev.clientX));
  });
  const endDrag = (ev) => {
    if (!scrub.hasPointerCapture(ev.pointerId)) return;
    scrub.releasePointerCapture(ev.pointerId);
    scrub.classList.remove('dragging');
    if (dragResume) play();
  };
  scrub.addEventListener('pointerup', endDrag);
  scrub.addEventListener('pointercancel', endDrag);

  function onKey(ev) {
    if (ev.target.closest?.('input, select, textarea')) return;
    if (ev.metaKey || ev.ctrlKey || ev.altKey) return;
    if (ev.key === ' ' || ev.key === 'k') {
      if (ev.target.closest?.('button, a') && ev.key === ' ') return;
      ev.preventDefault();
      playing ? pause() : play();
    } else if (ev.key === 'ArrowLeft' || ev.key === ',') {
      ev.preventDefault();
      ev.shiftKey ? (pause(), seek(t - 1)) : step(-1);
    } else if (ev.key === 'ArrowRight' || ev.key === '.') {
      ev.preventDefault();
      ev.shiftKey ? (pause(), seek(t + 1)) : step(1);
    } else if (ev.key === 'Home') {
      ev.preventDefault();
      pause();
      seek(0);
    } else if (ev.key === '[' || ev.key === ']') {
      const i = RATES.indexOf(rate) + (ev.key === ']' ? 1 : -1);
      if (RATES[i]) setRate(RATES[i]);
    }
  }
  document.addEventListener('keydown', onKey);

  let readyCount = 0;
  const onMeta = () => {
    readyCount++;
    drawRuler();
    paint();
  };
  for (const v of videos) {
    if (v.readyState >= 1) onMeta();
    else v.addEventListener('loadedmetadata', onMeta);
    v.addEventListener('seeked', () => { if (!playing) paint(); });
  }
  const ro = new ResizeObserver(() => paint());
  ro.observe(scrub);
  paint();

  return {
    el,
    api: { play, pause, step, seek, setRate, get time() { return t; }, get playing() { return playing; }, get total() { return total(); }, videos, ready: () => readyCount },
    destroy() {
      playing = false;
      alive = false;
      cancelAnimationFrame(raf);
      document.removeEventListener('keydown', onKey);
      ro.disconnect();
      for (const v of videos) { v.pause(); v.removeAttribute('src'); v.load(); }
    },
  };
}

// ---------- 试听 ----------
// 预览是否带音轨只信服务端核对出的 soundFiles；没有任何声音信号的旧作品为 false。
function previewHasSound(e) {
  return !!e.audio?.present && (e.audio.soundFiles ?? []).some((f) => f.name === 'preview' && f.kind !== 'audio');
}
const VOLUME_KEY = 'previewVolume';
function savedVolume() {
  const raw = sessionGet(VOLUME_KEY);
  const v = raw == null ? NaN : Number(raw);
  return Number.isFinite(v) ? Math.max(0, Math.min(1, v)) : 0.8;
}

// 每次进入详情或比较都从静音开始，只有点“开启声音 / 试听 A / 试听 B”或按 M 才出声。
// 比较时同一时刻最多一路有声：先静旧的再开新的，只改 muted，不碰播放、时间和主时钟。
// 只改页面里视频元素的音量，不改系统音量；真相以元素自身的 muted / volume 为准。
function createSound(sources, { fps = 30 } = {}) {
  const multi = sources.length > 1;
  const items = sources.map((s) => ({ ...s, can: previewHasSound(s.e), failed: false, ended: false, btn: null }));
  const usable = (k) => k >= 0 && items[k].can && !items[k].failed;
  let active = -1;
  let lastPick = -1;
  let volume = savedVolume();
  let note = '';
  let dragged = false;
  let destroyed = false;
  let fixedVolume = false;

  for (const it of items) {
    it.v.muted = true;
    it.v.defaultMuted = true;
    it.v.volume = 0.5;
    if (Math.abs(it.v.volume - 0.5) > 0.01) fixedVolume = true; // iOS 等平台的 volume 只读，只能用设备音量键
    it.v.volume = volume;
  }

  const status = h('span', { class: 'snd-status', role: 'status', 'aria-live': 'polite' });
  const valueOut = h('output', { class: 'snd-val', 'aria-hidden': 'true' });
  const slider = h('input', {
    class: 'snd-vol', type: 'range', min: '0', max: '100', step: '5', 'aria-label': '预览音量（只影响本页，不改系统音量）',
    oninput: () => setVolume(Number(slider.value) / 100),
    // 用指针拖完（在滑块外松手也算）就失焦，把空格、方向键还给走带；键盘聚焦时方向键照常调音量。
    onpointerdown: () => { dragged = true; },
    onchange: () => { if (dragged) slider.blur(); dragged = false; },
  });
  const volWrap = h('label', { class: 'snd-vol-wrap' }, h('span', { class: 'snd-cap' }, '音量'), slider, valueOut);
  const fixedNote = h('span', { class: 'snd-fixed' }, '这台设备不支持网页调音量，请用设备音量键');
  let toggle = null;
  let offBtn = null;
  let controls;
  if (multi) {
    offBtn = h('button', { class: 'rate snd-pick', type: 'button', onclick: () => pick(-1) }, pix(ICON.soundOff), '静音');
    for (const [k, it] of items.entries()) {
      it.btn = h('button', { class: 'rate snd-pick', type: 'button', onclick: () => pick(k) }, h('b', { class: `ab ab-${it.label.toLowerCase()}` }, it.label), '试听');
    }
    controls = h('div', { class: 'snd-picks', role: 'group', 'aria-label': '试听哪一版（同一时间只放一路）' }, offBtn, items.map((it) => it.btn));
  } else {
    toggle = h('button', { class: 'tbtn snd-btn', type: 'button', onclick: () => pick(active === 0 ? -1 : 0) });
    controls = toggle;
  }
  const any = items.some((it) => it.can);
  const el = h('div', { class: `tsound${any ? '' : ' tsound-none'}`, role: 'group', 'aria-label': '声音' },
    any ? [controls, volWrap, fixedNote] : pix(ICON.soundOff), status);

  function pick(k) {
    if (destroyed || (k >= 0 && !usable(k))) return;
    active = k;
    for (const [i, it] of items.entries()) if (i !== k) it.v.muted = true;
    if (k >= 0) {
      items[k].v.volume = volume;
      items[k].v.muted = false;
      lastPick = k;
    }
    note = '';
    paint();
  }

  function setVolume(x) {
    volume = Math.max(0, Math.min(1, x));
    sessionSet(VOLUME_KEY, String(volume));
    for (const it of items) it.v.volume = volume;
    paint();
  }

  function describe() {
    if (!any) return multi ? '两版预览都没有音轨，静音播放' : '这一版预览没有音轨（无声作品），静音播放';
    const lbl = (it) => (multi ? it.label : '视频');
    const extra = multi ? items.filter((it) => !it.can || it.failed).map((it) => `${it.label} ${it.failed ? '视频加载失败' : '没有音轨'}`) : [];
    let main;
    if (active < 0) {
      const ok = items.filter((it) => it.can && !it.failed);
      if (!ok.length) main = `${items.filter((it) => it.failed).map(lbl).join('、')}加载失败，无法试听`;
      else main = note || (multi ? (ok.length > 1 ? '静音中：选 A 或 B 试听，同一时间只放一路' : `静音中：可试听 ${ok[0].label}`) : '静音中：点“开启声音”试听');
    } else {
      const it = items[active];
      main = it.ended ? `正在听 ${it.label}：${it.label} 已播完，停在末帧；切到另一版可继续听`
        : `${multi ? `正在听 ${it.label}` : '声音已开'}${volume === 0 ? '，但音量为 0' : ''}`;
    }
    return [main, ...extra].join(' · ');
  }

  function paint() {
    const on = active >= 0;
    el.classList.toggle('is-on', on);
    if (toggle) {
      toggle.replaceChildren(pix(on ? ICON.soundOn : ICON.soundOff), h('span', {}, on ? '关闭声音' : '开启声音'));
      toggle.disabled = !usable(0);
      toggle.classList.toggle('on', on);
      toggle.title = usable(0) ? `${on ? '关闭' : '开启'}声音（M）` : items[0].failed ? '视频加载失败，无法试听' : '这一版没有音轨';
    }
    if (offBtn) {
      offBtn.setAttribute('aria-pressed', String(!on));
      offBtn.title = '全部静音（M）';
      for (const [k, it] of items.entries()) {
        it.btn.setAttribute('aria-pressed', String(active === k));
        it.btn.disabled = !usable(k);
        it.btn.setAttribute('aria-label', `试听 ${it.label}：${it.e.title}${it.failed ? '（视频加载失败）' : it.can ? '' : '（没有音轨）'}`);
        it.btn.title = it.failed ? `${it.label} 视频加载失败，无法试听` : it.can ? `只听 ${it.label}，另一版静音` : `${it.label} 没有音轨`;
      }
    }
    const pct = Math.round(volume * 100);
    slider.value = String(pct);
    slider.style.setProperty('--p', `${pct}%`);
    slider.setAttribute('aria-valuetext', `音量 ${pct}%`);
    valueOut.textContent = `${pct}%`;
    volWrap.hidden = fixedVolume;
    fixedNote.hidden = !fixedVolume;
    for (const [k, it] of items.entries()) it.wrap?.classList.toggle('is-audible', active === k);
    const text = describe();
    if (status.textContent !== text) status.textContent = text;
  }

  for (const [k, it] of items.entries()) {
    // 只有当前选中的一路可以有声；别处把元素取消静音也会被立刻改回。
    it.v.addEventListener('volumechange', () => {
      if (destroyed) return;
      if (!it.v.muted && k !== active) it.v.muted = true;
      else if (it.v.muted && k === active) { active = -1; paint(); }
    });
    it.v.addEventListener('error', () => {
      if (destroyed) return;
      it.failed = true;
      if (active === k) pick(-1);
      else paint();
    });
  }

  function onKey(ev) {
    if (ev.key !== 'm' && ev.key !== 'M') return;
    if (ev.target.closest?.('select, textarea, input:not([type="range"])') || ev.metaKey || ev.ctrlKey || ev.altKey) return;
    const next = active >= 0 ? -1 : usable(lastPick) ? lastPick : items.findIndex((_, k) => usable(k));
    if (next === active) return;
    ev.preventDefault();
    pick(next);
  }
  document.addEventListener('keydown', onKey);
  paint();

  return {
    el,
    // 走带每帧回调：标出已播完、停在末帧的短版。
    tick(t, { total = 0 } = {}) {
      let changed = false;
      for (const it of items) {
        const d = Number.isFinite(it.v.duration) ? it.v.duration : 0;
        const ended = multi && d > 0 && d < total - 0.5 / fps && t >= d - 0.5 / fps - 1e-3;
        if (ended !== it.ended) { it.ended = ended; changed = true; }
      }
      if (changed) paint();
    },
    // 浏览器拦下有声播放时退回静音继续播，不留一个“看似开声却没声”的状态。
    playBlocked(v, err) {
      if (destroyed || err?.name !== 'NotAllowedError' || v.muted) return;
      pick(-1);
      note = '浏览器拦下了有声播放，已改为静音；再点一次试听即可';
      paint();
      v.play().catch(() => {});
    },
    get active() { return active; },
    destroy() {
      destroyed = true;
      document.removeEventListener('keydown', onKey);
      for (const it of items) it.v.muted = true;
    },
  };
}

// 切到后台或离开页面时暂停，声音不会在看不见的标签页里继续响。
function pauseWhenHidden(api) {
  const onVis = () => { if (document.visibilityState === 'hidden' && api.playing) api.pause(); };
  const onHide = () => { if (api.playing) api.pause(); };
  document.addEventListener('visibilitychange', onVis);
  window.addEventListener('pagehide', onHide);
  return () => {
    document.removeEventListener('visibilitychange', onVis);
    window.removeEventListener('pagehide', onHide);
  };
}

// ---------- 详情 ----------
function renderDetail(key) {
  const e = entryByKey(key);
  if (!e) {
    view.replaceChildren(crumbs(), emptyState('找不到这个作品版本', '它可能已被移动、删除，或目录已重新整理。回到作品库点“刷新”再看看。', h('a', { class: 'btn', href: '#/' }, '回到作品库')));
    return;
  }
  document.title = `${e.title} · Tickstage 作品库`;
  const stageCol = h('div', { class: 'stage-col' });
  let keyEl = null;
  if (has(e, 'preview')) {
    const { v, wrap } = videoEl(e);
    let keys = null;
    const fps = e.fps ?? 30;
    const snd = createSound([{ v, e, wrap }], { fps });
    const tr = createTransport([v], { fps, onTime: (t, s) => { keys?.mark(t); snd.tick(t, s); }, onPlayError: snd.playBlocked });
    tr.el.append(snd.el);
    cleanup.push(snd.destroy, () => tr.destroy(), pauseWhenHidden(tr.api));
    window.__gallery = tr.api;
    if (has(e, 'filmstrip') && e.keyframeTicks) {
      keys = keyframeStrip(e, tr.api);
      keyEl = keys.el;
    }
    // 原生 append 会把 null 写成字面 "null"，条件节点先滤掉。
    stageCol.append(...[h('div', { class: 'stage' }, wrap), tr.el,
      e.audio?.notice ? h('p', { class: 'audio-notice', role: 'note' }, pix(ICON.warn), e.audio.notice) : null,
      h('p', { class: 'hint hint-keys' }, `空格 播放/暂停 · ←/→ 逐帧 · Shift+←/→ 跳 1 秒 · [ ] 调速${previewHasSound(e) ? ' · M 开关声音' : ''}`)].filter(Boolean));
  } else {
    stageCol.append(h('div', { class: 'stage' }, h('div', { class: 'screen screen-none', style: 'aspect-ratio:16 / 9' },
      e.state === 'broken' ? placeholder(e.brokenReason, 'broken')
        : e.state === 'failed' ? placeholder(e.error ?? '渲染失败，没有生成预览视频。', 'failed')
          : placeholder('没有找到预览视频'))));
  }
  if (has(e, 'filmstrip') || has(e, 'cover')) {
    stageCol.append(h('section', { class: 'strip' },
      h('h3', { class: 'label' }, '关键帧', keyEl ? h('span', { class: 'label-note' }, '点击跳转') : null),
      keyEl ?? (has(e, 'filmstrip')
        ? h('a', { class: 'strip-img', href: mediaUrl(e, 'filmstrip'), target: '_blank', rel: 'noopener', title: '在新标签页查看原图' }, h('img', { src: mediaUrl(e, 'filmstrip'), alt: '关键帧胶片条', loading: 'lazy' }))
        : h('p', { class: 'muted' }, '没有关键帧胶片条（filmstrip.png）。')),
      has(e, 'cover') ? h('div', { class: 'cover-row' }, h('span', { class: 'label' }, '封面'), h('img', { class: 'cover-thumb', src: mediaUrl(e, 'cover'), alt: '封面' })) : null));
  }

  const others = state.lib.entries.filter((x) => x.key !== e.key && has(x, 'preview'));
  others.sort((a, b) => (b.work === e.work) - (a.work === e.work) || a.title.localeCompare(b.title, 'zh-CN'));
  const compareSel = has(e, 'preview') && others.length
    ? h('label', { class: 'compare-with' }, h('span', { class: 'label' }, '与另一版比较'),
      h('select', { class: 'select', onchange: (ev) => { if (ev.target.value) location.hash = hrefCompare(e.key, ev.target.value); } },
        h('option', { value: '' }, '选择版本…'),
        others.map((o) => h('option', { value: o.key }, `${o.work === e.work ? '★ ' : ''}${o.title} · ${idLabel(o)}`))))
    : null;

  const info = h('aside', { class: 'info-col' },
    h('div', { class: 'info-head' },
      h('p', { class: 'eyebrow' }, e.work !== e.title ? e.work : '作品版本'),
      h('h1', {}, e.title),
      h('p', { class: 'mono id' }, idLabel(e)),
      h('div', { class: 'card-tags' }, badges(e, { compact: true }))),
    releaseBlock(e),
    verificationBlock(e),
    replayBlock(e),
    audioBlock(e),
    downloadsBlock(e),
    compareSel,
    warningsBlock(e),
    paramsBlock(e),
    kvBlock('创作参数', e.params),
    statsBlock(e),
    kvBlock('渲染', e.render, ['verified']),
    filesBlock(e));
  view.replaceChildren(crumbs(e), h('div', { class: 'detail' }, stageCol, info));
}

// 只有 report 给出 stats.filmstrip.ticks 时才按格切分：胶片条横向等分为 n 格，每格对应一个 tick。
function keyframeStrip(e, api) {
  const ticks = e.keyframeTicks;
  const cells = ticks.map((tk, i) => h('button', {
    class: 'key', type: 'button', 'aria-label': `跳到第 ${i + 1} 个关键帧（tick ${Math.round(tk)}）`,
    onclick: () => { api.pause(); api.seek(tk / TPS); },
  }, h('span', {}, `t${Math.round(tk)}`, h('small', {}, fmtSec(tk / TPS, 2)))));
  const img = h('img', { src: mediaUrl(e, 'filmstrip'), alt: '关键帧胶片条', loading: 'lazy' });
  const el = h('div', { class: 'keys', style: `--n:${ticks.length}` }, h('div', { class: 'keys-inner' }, img, h('div', { class: 'key-grid' }, cells)));
  let last = -2;
  return {
    el,
    mark(t) {
      const tick = t * TPS;
      let idx = -1;
      for (let i = 0; i < ticks.length; i++) if (tick + 0.5 >= ticks[i]) idx = i;
      if (idx === last) return;
      last = idx;
      cells.forEach((c, i) => c.classList.toggle('on', i === idx));
    },
  };
}

function flattenStats(obj, prefix = '', out = []) {
  for (const [k, v] of Object.entries(obj ?? {})) {
    const key = prefix ? `${prefix}.${k}` : k;
    if (v && typeof v === 'object' && !Array.isArray(v)) flattenStats(v, key, out);
    else out.push([key, v]);
  }
  return out;
}

function crumbs(e) {
  return h('nav', { class: 'crumbs' }, h('a', { href: '#/', class: 'back' }, pix(ICON.back), '作品库'),
    e ? h('span', { class: 'mono' }, e.rel === '.' ? e.dirName : e.rel) : null);
}

function verificationBlock(e) {
  if (e.state === 'broken') return h('section', { class: 'panel panel-broken' }, h('h3', { class: 'label' }, '报告异常'), h('p', {}, e.brokenReason));
  const v = e.verification;
  const shellPkgs = e.packages.filter((n) => e.packageInfo?.[n]?.shell);
  const facts = h('dl', { class: 'kv facts' },
    h('dt', {}, '有预览'), h('dd', {}, e.hasPreview ? '是（离线渲染）' : '否'),
    h('dt', {}, '已导出'), h('dd', {}, e.exported ? `是（${e.packages.filter((n) => !e.packageInfo?.[n]?.shell && !e.packageInfo?.[n]?.replayArchive).length} 个安装包）` : e.packages.some((n) => e.packageInfo?.[n]?.replayArchive) ? '否（登记的是作品/重放归档，不是安装包）' : shellPkgs.length ? '否（只有空壳包）' : '否'),
    h('dt', {}, '实机验证'), h('dd', { class: e.verified ? 'ok' : v.present ? 'bad' : '' }, e.verified ? '通过' : v.present ? '证据未通过核对' : '没有证据'));
  const lines = [facts];
  if (e.state === 'failed') {
    if (e.errorDetails.length) {
      lines.push(h('p', {}, `${e.error.split('：')[0]}，共 ${e.errorDetails.length} 个错误：`));
      lines.push(h('ul', { class: 'warns' }, e.errorDetails.map((d) => h('li', {}, d.code ? h('code', {}, d.code) : null, d.message, d.path ? h('small', { class: 'mono' }, ` @ ${d.path}`) : null))));
    } else {
      lines.push(h('p', {}, e.error ?? '渲染失败，没有生成预览。'));
    }
  } else if (!e.verified) {
    lines.push(h('p', {}, '只在离线渲染器里预览过，画面不等于 Minecraft 里的实际效果。'));
  }
  if (v.present) {
    const t = v.target ?? {};
    const row = (k, val) => [h('dt', {}, k), h('dd', {}, val || h('span', { class: 'miss' }, '缺失'))];
    lines.push(h('dl', { class: 'kv' },
      row('核对范围', v.coverage), row('验证范围', v.scope?.join('、')),
      row('目标环境', t.environment && t.version ? `${t.environment} ${t.version}` : t.environment || t.version),
      row('测试客户端', v.client), row('执行者', v.executor), row('记录方式', v.method), row('验证时间', v.at),
      v.expiresAt ? row('有效期至', v.expiresAt) : null, row('证据来源', v.source), v.note ? row('备注', v.note) : null));
    if (v.records?.length) {
      lines.push(h('ul', { class: 'records' }, v.records.map((r) => h('li', { class: r.ok ? 'ok' : 'bad' },
        pix(r.ok ? ICON.check : ICON.x), r.kind ? h('code', {}, r.kind) : null,
        r.ok && r.artifact ? h('a', { href: mediaUrl(e, r.artifact, true), download: '' }, r.file) : h('span', { class: 'mono' }, r.file ?? '?'),
        r.problem ? h('small', {}, ` ${r.problem}`) : null))));
    }
    const bad = (v.checks ?? []).filter((c) => !c.ok);
    if (bad.length) {
      lines.push(h('ul', { class: 'checks' }, bad.map((c) => h('li', {},
        h('p', { class: 'stale' }, pix(ICON.warn), h('span', {}, h('b', {}, `${c.label}：`), c.message)),
        c.expected != null || c.actual != null
          ? h('dl', { class: 'kv diff' }, h('dt', {}, '证据'), h('dd', {}, c.expected ?? '—'), h('dt', {}, '当前'), h('dd', {}, c.actual ?? '—'))
          : null))));
    } else {
      lines.push(h('p', { class: 'muted small' }, `${v.checks.length} 项核对全部通过。`));
    }
    lines.push(h('p', { class: 'muted small disclaimer' }, '证据是自述记录。查看器只核对字段是否齐全、是否与当前场景、安装包和记录文件对应；哈希一致只说明对应关系，不能证明记录真实。预览视频不算验证记录。'));
  }
  const cls = e.verified ? 'panel-verified' : e.state === 'failed' ? 'panel-failed' : v.present ? 'panel-mismatch' : 'panel-preview';
  const title = e.verified ? '实机验证通过' : e.state === 'failed' ? '渲染失败' : v.present ? '实机验证未通过核对' : '离线预览';
  return h('section', { class: `panel ${cls}` }, h('h3', { class: 'label' }, e.verified ? pix(ICON.check) : null, title), lines);
}

function downloadsBlock(e) {
  const okFiles = Object.values(e.files).filter((f) => f.ok);
  if (!okFiles.length) return null;
  const real = e.packages.filter((n) => !e.packageInfo?.[n]?.replayArchive);
  const pkgs = real.map((name) => h('a', { class: 'btn btn-accent', href: mediaUrl(e, name, true), download: '' }, pix(ICON.box),
    h('span', {}, '下载安装包', h('small', {}, `${e.files[name].rel.split('/').pop()} · ${fmtBytes(e.files[name].size)}${e.packageInfo?.[name]?.shell ? ' · 空壳' : ''}`))));
  const r = e.replay ?? {};
  const withPkg = r.state === 'ok' || r.state === 'needs-local';
  const blocked = e.audio?.blocked ?? [];
  const pkgNote = r.state === 'ok' ? ` + 便携包 ${r.fileCount} 个文件`
    : r.state === 'needs-local' ? ` + 便携包 ${r.fileCount} 个文件（声音需本机资源）`
      : r.state === 'private' ? ' · 不含便携包（含本机路径）'
        : ['invalid', 'missing', 'failed'].includes(r.state) ? ' · 不含便携包（核对未通过）' : '';
  const audioNote = blocked.length ? ` · 不含 ${blocked.map((b) => b.rel.split('/').pop()).join('、')}（${e.audio.state === 'local-only' ? '本机原版声音' : '声音未核实'}）` : '';
  return h('section', { class: 'downloads' },
    pkgs.length ? pkgs : h('p', { class: 'muted small' }, pix(ICON.box), '暂无安装包：这一版还没有导出。'),
    h('a', { class: 'btn', href: `bundle/${enc(e.key)}.zip`, download: '', dataset: { dl: 'bundle' } }, pix(ICON.down),
      h('span', {}, '下载作品', h('small', {}, `${okFiles.length - blocked.length} 个文件${pkgNote}${audioNote} · ZIP`))),
    r.state === 'ok' ? h('a', { class: 'btn', href: `portable/${enc(e.key)}.zip`, download: '', dataset: { dl: 'portable' } }, pix(ICON.down),
      h('span', {}, '仅下载便携包', h('small', {}, `${r.fileCount} 个文件 · 解压后可直接 validate --strict`)))
      : withPkg ? h('a', { class: 'btn btn-ghost', href: `portable/${enc(e.key)}.zip?audio-needs-local=1`, download: '', dataset: { dl: 'portable-needs-local' } }, pix(ICON.warn),
        h('span', {}, '下载便携包（不能完整重放）', h('small', {}, `${r.fileCount} 个文件 · 画面可重放，声音需本机资源`))) : null);
}

// 独立重放：便携包状态、丢件/篡改位置、本机路径和恢复提示。
function replayBlock(e) {
  const r = e.replay;
  if (!r || r.state === 'na' || !r.state) {
    return r?.label ? h('section', { class: 'panel panel-replay-na' }, h('h3', { class: 'label' }, '独立重放'), h('p', {}, r.label), hintList(r)) : null;
  }
  const good = r.state === 'ok' || r.state === 'self-contained';
  const lines = [h('p', { class: good ? 'replay-state ok' : 'replay-state bad' }, pix(good ? ICON.check : ICON.warn), r.label)];
  if (r.counts) {
    // bindsTo：origin = 首次渲染；package = 由便携包重渲（report.sceneSha256 记的是包内场景）
    const shaCell = (sha, bound, mark) => h('dd', { class: mark ? (bound ? 'ok' : 'bad') : '' }, sha
      ? h('span', { class: 'sha', title: sha }, `${sha.slice(0, 12)}…`, mark ? (bound ? ' = report.sceneSha256' : ' ≠ report.sceneSha256') : '')
      : '—');
    const unbound = !r.bindsTo && !!e.sceneSha256;
    lines.push(h('dl', { class: 'kv' },
      h('dt', {}, '资源 / 引用'), h('dd', {}, `${r.counts.assets} 个 / ${r.counts.references} 处 · ${fmtBytes(r.counts.bytes)}`),
      h('dt', {}, '包内文件'), h('dd', {}, `${r.counts.files} 个（只含清单登记的文件）`),
      h('dt', {}, '原始场景'), shaCell(r.originSceneSha256, r.bindsTo === 'origin', r.bindsTo === 'origin' || unbound),
      h('dt', {}, '包内场景'), shaCell(r.sceneSha256, r.bindsTo === 'package', r.bindsTo === 'package'),
      r.bindsTo === 'package' ? [h('dt', {}, '来历'), h('dd', {}, '本作品由便携包重渲，原始场景见 origin.scene.json')] : null));
  }
  if (r.problems?.length) {
    lines.push(h('ul', { class: 'checks replay-problems' }, r.problems.slice(0, 40).map((p) => h('li', {},
      h('p', { class: 'stale' }, pix(ICON.warn), h('span', {}, h('code', {}, p.code), ' ', h('b', { class: 'mono' }, p.path), '：', p.message)),
      p.expected != null || p.actual != null
        ? h('dl', { class: 'kv diff' }, h('dt', {}, '应为'), h('dd', {}, p.expected ?? '—'), h('dt', {}, '实际'), h('dd', {}, p.actual ?? '—'))
        : null))));
    if (r.problems.length > 40) lines.push(h('p', { class: 'muted small' }, `另有 ${r.problems.length - 40} 个问题未列出。`));
  }
  if (r.localPaths?.length) {
    lines.push(h('p', {}, `以下文件含本机绝对路径（只列位置，不回显路径）：`));
    lines.push(h('ul', { class: 'checks' }, r.localPaths.map((l) => h('li', {}, h('p', { class: 'stale' }, pix(ICON.warn), h('span', {}, h('b', { class: 'mono' }, l.file), l.line ? ` 第 ${l.line} 行` : '', '：', l.label))))));
    lines.push(h('a', { class: 'btn btn-ghost', href: `portable/${enc(e.key)}.zip?include-local-paths=1`, download: '', dataset: { dl: 'portable-local' } }, pix(ICON.warn),
      h('span', {}, '仍然下载便携包', h('small', {}, '含本机路径；确认可以外传再用'))));
  }
  lines.push(hintList(r));
  lines.push(h('p', { class: 'muted small disclaimer' }, '查看器按 docs/portable.md 的规则逐文件核对（路径、符号链接、摘要、清单外文件、场景推导、与 report 的绑定），下载时会重新核对。最终以接手方执行 ./studio validate --strict 为准。'));
  const cls = good ? 'panel-replay' : r.state === 'private' ? 'panel-mismatch' : 'panel-failed';
  return h('section', { class: `panel ${cls}`, dataset: { replay: r.state } }, h('h3', { class: 'label' }, '独立重放'), lines);
}

// 声音：来源标记逐项、成品与记录对应、被拦下的文件。
const AUDIO_PANEL = { original: 'panel-replay', 'local-only': 'panel-mismatch', unverified: 'panel-failed', 'original-bad': 'panel-failed' };
function audioBlock(e) {
  const a = e.audio;
  if (!a?.present) return null;
  const good = a.state === 'original';
  const lines = [h('p', { class: good ? 'replay-state ok' : 'replay-state bad' }, pix(good ? ICON.check : ICON.warn), a.label)];
  if (a.markers?.length) {
    lines.push(h('dl', { class: 'kv audio-markers' }, a.markers.map((m) => [
      h('dt', {}, m.source),
      h('dd', { class: m.says === 'original' ? 'ok' : 'bad' }, m.says === 'original' ? '原创' : m.says === 'local' ? '本机原版' : '无法判断', m.value != null ? h('small', { class: 'mono' }, ` ${String(m.value)}`) : null)])));
  }
  if (a.outputs?.length) {
    lines.push(h('ul', { class: 'checks' }, a.outputs.map((o) => h('li', {}, h('p', { class: o.ok ? 'ok' : 'stale' }, pix(o.ok ? ICON.check : ICON.warn),
      h('span', {}, `${o.label} `, h('b', { class: 'mono' }, o.file ?? '—'), o.ok ? '：与混音记录一致' : '：与混音记录不符或缺失'))))));
  }
  if (a.problems?.length) {
    lines.push(h('ul', { class: 'checks replay-problems' }, a.problems.slice(0, 30).map((p) => h('li', {},
      h('p', { class: 'stale' }, pix(ICON.warn), h('span', {}, h('code', {}, p.code), ' ', h('b', { class: 'mono' }, p.path), '：', p.message)),
      p.expected != null || p.actual != null ? h('dl', { class: 'kv diff' }, h('dt', {}, '应为'), h('dd', {}, p.expected ?? '—'), h('dt', {}, '实际'), h('dd', {}, p.actual ?? '—')) : null))));
  }
  if (a.blocked?.length) {
    lines.push(h('p', {}, '以下文件只能在本机试听，不进作品 ZIP，也不提供下载：'));
    lines.push(h('ul', { class: 'checks' }, a.blocked.map((b) => h('li', {}, h('p', { class: 'stale' }, pix(ICON.warn), h('span', {}, h('b', { class: 'mono' }, b.rel), '：', b.reason))))));
  }
  lines.push(h('p', { class: 'muted small disclaimer' }, '查看器交叉核对 report.audio、便携包清单、混音报告里的来源标记，并按 report.audio.outputs 的 sha256 核对成品视频与 WAV；下载时会重新核对。任何一处指向本机原版或互相矛盾，都按本机专用处理。'));
  return h('section', { class: `panel ${AUDIO_PANEL[a.state] ?? 'panel-failed'}`, dataset: { audio: a.state } }, h('h3', { class: 'label' }, '声音'), lines);
}

function hintList(r) {
  if (!r?.hints?.length) return null;
  return h('ul', { class: 'hints' }, r.hints.map((x) => h('li', {}, h('span', {}, x.text), x.command ? h('code', { class: 'cmd' }, x.command) : null)));
}

// 发布作品：呈现方式、有预览、已导出、当前实机验收与五项分项。
const OVERALL_LONG = {
  passed: '整体验收通过', pending_signoff: '各项通过，待整体签收', failed: '有项目未通过，未整体验收', partial: '部分已测，未整体验收',
  untested: '尚未实机验收', unbound: '验收记录不对应当前版本', unknown: '验收记录无法解读',
};
const DIM_STATUS = { passed: '通过', failed: '未通过', partial: '部分通过', untested: '未测', not_applicable: '不适用', expired: '已过期', stale: '记录作废', unknown: '无法识别', unbound: '不对应当前版本' };
function releaseBlock(e) {
  const p = e.presentation;
  const a = e.acceptance;
  if (!(p?.release || (p && p.mode !== 'scene') || a?.present)) return null;
  const presCls = p?.mode === 'target-preview' ? 'ok' : 'bad';
  const facts = h('dl', { class: 'kv facts' },
    h('dt', {}, '预览来源'), h('dd', { class: presCls }, p?.mode === 'target-preview' ? '按资源包渲染' : p?.mode === 'draft' ? '仅草稿' : p?.mode === 'scene' ? '场景渲染' : '未知 / 存疑'),
    h('dt', {}, '有预览'), h('dd', {}, e.hasPreview ? '是（离线渲染）' : '否'),
    h('dt', {}, '已导出'), h('dd', {}, e.exported ? '是' : '否'),
    h('dt', {}, '当前实机验收'), h('dd', { class: a?.passed && e.verified ? 'ok' : a?.present ? 'bad' : '' }, a?.present ? (OVERALL_LONG[a.overall] ?? a.overall) : '没有分项验收记录'));
  const lines = [facts, h('p', { class: 'small' }, p?.label ?? '')];
  if (p?.problems?.length) lines.push(h('ul', { class: 'checks' }, p.problems.map((x) => h('li', {}, h('p', { class: 'stale' }, pix(ICON.warn), h('span', {}, x))))));
  if (a?.present) {
    if (a.recognized) {
      lines.push(h('table', { class: 'dims' },
        h('thead', {}, h('tr', {}, h('th', {}, '项目'), h('th', {}, '状态'), h('th', {}, '说明'))),
        h('tbody', {}, a.dims.map((d) => h('tr', { class: `dim-${d.status}`, dataset: { dim: d.key } },
          h('th', {}, d.label),
          h('td', { class: 'dim-status' }, DIM_STATUS[d.status] ?? d.status, d.shown ? h('small', {}, `（记录为${DIM_STATUS[d.shown] ?? d.shown}）`) : null),
          h('td', {}, [d.why, d.note, d.scope?.length ? d.scope.join('；') : null, d.verifiedAt ? `验证于 ${d.verifiedAt}` : null].filter(Boolean).join(' · ') || '—'))))));
    }
    if (a.problems?.length) lines.push(h('ul', { class: 'checks' }, a.problems.map((x) => h('li', {}, h('p', { class: 'stale' }, pix(ICON.warn), h('span', {}, x))))));
    lines.push(h('p', { class: 'muted small disclaimer' }, `来自 ${a.file ?? 'acceptance.json'}。查看器只核对记录与当前安装包、场景、预览和记录文件是否对应，只会降级、不会把记录抬成通过；记录为自述，私有记录只核对不提供下载。`));
  }
  const cls = a?.passed && e.verified ? 'panel-verified' : p?.mode === 'target-preview' ? 'panel-preview' : 'panel-mismatch';
  return h('section', { class: `panel ${cls} panel-release` }, h('h3', { class: 'label' }, '发布与分项验收'), lines);
}

function warningsBlock(e) {
  const items = [
    ...e.reportWarnings.map((w) => h('li', {}, w.code ? h('code', {}, w.code) : null, w.message ?? JSON.stringify(w), w.path ? h('small', { class: 'mono' }, ` @ ${w.path}`) : null)),
    ...e.notes.map((n) => h('li', { class: 'note' }, h('code', {}, '查看器'), n)),
  ];
  if (!items.length) return h('section', { class: 'block' }, h('h3', { class: 'label' }, '警告'), h('p', { class: 'muted small' }, '没有警告。'));
  return h('section', { class: 'block' }, h('h3', { class: 'label' }, `警告 · ${items.length}`), h('ul', { class: 'warns' }, items));
}

function paramsBlock(e) {
  if (e.state === 'broken') return null;
  const sha = e.sceneSha256;
  const rows = [
    e.effect ? ['效果', e.effect] : null,
    e.variant ? ['变体', e.variant] : null,
    ['种子', e.seed ?? '—'],
    ['时长', e.durationTicks != null ? `${fmtSec(e.durationSec, 2)} · ${e.durationTicks} tick` : '—'],
    ['帧率', e.fps ? `${e.fps} fps` : '—'],
    ['分辨率', e.width && e.height ? `${e.width} × ${e.height}` : '—'],
    ['场景哈希', sha ? h('span', { class: 'sha', title: sha }, `${sha.slice(0, 12)}…`, e.sceneShaActual && e.sceneShaActual !== sha ? h('em', {}, ' 与 scene.json 不符') : null) : '—'],
    e.createdAt ? ['生成时间', e.createdAt] : null,
  ].filter(Boolean);
  return h('section', { class: 'block' }, h('h3', { class: 'label' }, '参数'), h('dl', { class: 'kv' }, rows.map(([k, v]) => [h('dt', {}, k), h('dd', {}, v)])));
}

function statValue(v) {
  if (v == null) return '—';
  if (typeof v === 'string' && /^[0-9a-f]{40,}$/i.test(v)) return `${v.slice(0, 12)}…`;
  if (Array.isArray(v)) return v.length <= 8 && v.every((x) => typeof x !== 'object') ? v.map(statValue).join(', ') : `${v.length} 项`;
  if (typeof v === 'number') return Number.isInteger(v) ? v.toLocaleString('zh-CN') : v.toFixed(3).replace(/\.?0+$/, '');
  if (typeof v === 'object') return JSON.stringify(v);
  return String(v);
}
function statsBlock(e) {
  const rows = flattenStats(e.stats);
  if (!rows.length) return null;
  return h('section', { class: 'block' }, h('h3', { class: 'label' }, '统计'),
    h('dl', { class: 'kv' }, rows.map(([k, v]) => [h('dt', { class: 'mono' }, k), h('dd', {}, statValue(v))])));
}

function kvBlock(title, obj, skip = []) {
  const rows = Object.entries(obj ?? {}).filter(([k]) => !skip.includes(k));
  if (!rows.length) return null;
  return h('section', { class: 'block' }, h('h3', { class: 'label' }, title),
    h('dl', { class: 'kv' }, rows.map(([k, v]) => [h('dt', { class: 'mono' }, k), h('dd', {}, statValue(v))])));
}

function filesBlock(e) {
  const list = Object.values(e.files);
  if (!list.length) return null;
  return h('section', { class: 'block' }, h('h3', { class: 'label' }, '文件'),
    h('ul', { class: 'files' }, list.map((f) => h('li', { class: f.ok ? '' : 'missing' },
      h('span', { class: 'fname' }, h('b', {}, f.name), h('small', { class: 'mono' }, f.rel)),
      f.ok && f.shareBlocked
        ? h('span', { class: 'fmiss', title: f.shareBlocked }, `${fmtBytes(f.size)} · 仅本机试听`)
        : f.ok
        ? h('a', { class: 'fdl', href: mediaUrl(e, f.name, true), download: '', title: '下载', 'aria-label': `下载 ${f.rel}` }, fmtBytes(f.size), pix(ICON.down))
        : h('span', { class: 'fmiss' }, f.problem === 'unsafe' ? '路径越界，已拒绝' : '缺失')))));
}

// ---------- 比较 ----------
function renderCompare(ka, kb) {
  const a = entryByKey(ka);
  const b = entryByKey(kb);
  document.title = '对齐比较 · Tickstage 作品库';
  if (!a || !b) {
    view.replaceChildren(crumbs(), emptyState('比较的版本不存在了', '其中一个版本可能已被移动或删除。回到作品库重新选择。', h('a', { class: 'btn', href: '#/' }, '回到作品库')));
    return;
  }
  const playable = state.lib.entries.filter((x) => has(x, 'preview'));
  const picker = (cur, other, side) => h('select', {
    class: 'select', 'aria-label': `版本 ${side}`,
    onchange: (ev) => { location.hash = side === 'A' ? hrefCompare(ev.target.value, other.key) : hrefCompare(other.key, ev.target.value); },
  }, groupOptions(playable, cur.key));

  const mode = sessionGet('compareMode') ?? 'side';
  const head = h('div', { class: 'cmp-head' },
    h('div', { class: 'cmp-pick' }, h('b', { class: 'ab ab-a' }, 'A'), picker(a, b, 'A')),
    h('a', { class: 'tbtn', href: hrefCompare(b.key, a.key), title: '交换 A/B', 'aria-label': '交换 A 和 B' }, pix(ICON.swap)),
    h('div', { class: 'cmp-pick' }, h('b', { class: 'ab ab-b' }, 'B'), picker(b, a, 'B')),
    h('div', { class: 'modes', role: 'group', 'aria-label': '比较方式' },
      [['side', '并排'], ['wipe', '划像']].map(([m, l]) => h('button', {
        class: 'rate', type: 'button', 'aria-pressed': String(mode === m), onclick: () => { sessionSet('compareMode', m); renderCompare(ka, kb); },
      }, l))));

  for (const fn of cleanup) fn();
  cleanup = [];
  const notes = [];
  let videos = [];
  let stage;
  let A;
  let B;
  if (!has(a, 'preview') || !has(b, 'preview')) {
    stage = emptyState('有一版没有预览视频', `${!has(a, 'preview') ? `A（${a.title}）` : ''}${!has(b, 'preview') ? ` B（${b.title}）` : ''} 缺少 preview.mp4，无法对齐比较。`);
  } else {
    A = videoEl(a, { label: 'A' });
    B = videoEl(b, { label: 'B' });
    videos = [A.v, B.v];
    if (mode === 'wipe') {
      B.wrap.classList.add('wipe-top');
      const handle = h('div', { class: 'wipe-handle', role: 'slider', tabindex: '0', 'aria-label': '划像位置', 'aria-valuemin': '0', 'aria-valuemax': '100' }, h('i'));
      const box = h('div', { class: 'wipe', style: `aspect-ratio:${a.width && a.height ? `${a.width} / ${a.height}` : '16 / 9'}` }, A.wrap, B.wrap, handle);
      const setPos = (p) => {
        p = Math.max(0, Math.min(100, p));
        box.style.setProperty('--wipe', `${p}%`);
        handle.setAttribute('aria-valuenow', String(Math.round(p)));
      };
      setPos(50);
      const fromX = (x) => { const r = box.getBoundingClientRect(); setPos(((x - r.left) / r.width) * 100); };
      box.addEventListener('pointerdown', (ev) => { box.setPointerCapture(ev.pointerId); fromX(ev.clientX); });
      box.addEventListener('pointermove', (ev) => { if (box.hasPointerCapture(ev.pointerId)) fromX(ev.clientX); });
      box.addEventListener('pointerup', (ev) => box.releasePointerCapture(ev.pointerId));
      handle.addEventListener('keydown', (ev) => {
        const cur = Number(handle.getAttribute('aria-valuenow'));
        if (ev.key === 'ArrowUp') { ev.preventDefault(); setPos(cur + 5); }
        if (ev.key === 'ArrowDown') { ev.preventDefault(); setPos(cur - 5); }
      });
      stage = h('div', { class: 'cmp-stage cmp-wipe' }, box, h('p', { class: 'hint' }, '拖动画面左右划动：左侧是 A，右侧是 B。'));
    } else {
      stage = h('div', { class: 'cmp-stage cmp-side' }, A.wrap, B.wrap);
    }
    if (a.fps && b.fps && a.fps !== b.fps) notes.push(`两版帧率不同（A ${a.fps} fps，B ${b.fps} fps），逐帧按 A 的帧率步进，B 显示最接近的帧。`);
    if (a.durationSec != null && b.durationSec != null && Math.abs(a.durationSec - b.durationSec) > 0.01) {
      const shorter = a.durationSec < b.durationSec ? 'A' : 'B';
      notes.push(`两版时长不同（A ${fmtSec(a.durationSec, 2)}，B ${fmtSec(b.durationSec, 2)}）。按绝对时间对齐，${shorter} 播完后停在最后一帧。`);
    }
    if (a.width && b.width && (a.width !== b.width || a.height !== b.height)) notes.push(`两版分辨率不同（A ${a.width}×${a.height}，B ${b.width}×${b.height}），画面按比例缩放显示。`);
  }
  const parts = [crumbs(), h('section', { class: 'cmp' }, head, stage)];
  if (videos.length) {
    const fps = a.fps ?? b.fps ?? 30;
    const snd = createSound([{ v: A.v, e: a, wrap: A.wrap, label: 'A' }, { v: B.v, e: b, wrap: B.wrap, label: 'B' }], { fps });
    const tr = createTransport(videos, { fps, frameRates: [a.fps, b.fps], onTime: snd.tick, onPlayError: snd.playBlocked });
    tr.el.append(snd.el);
    cleanup.push(snd.destroy, () => tr.destroy(), pauseWhenHidden(tr.api));
    window.__gallery = tr.api;
    const sound = previewHasSound(a) || previewHasSound(b);
    parts[1].append(tr.el, h('p', { class: 'hint hint-keys' }, `两版共用一条时间轴：空格 播放/暂停 · ←/→ 逐帧 · Shift+←/→ 跳 1 秒 · [ ] 调速${sound ? ' · M 开关声音' : ''}`));
    for (const [label, e] of [['A', a], ['B', b]]) {
      if (e.audio?.notice) parts[1].append(h('p', { class: 'audio-notice', role: 'note' }, pix(ICON.warn), `${label}：${e.audio.notice}`));
    }
  }
  for (const n of notes) parts[1].append(h('p', { class: 'notice' }, pix(ICON.warn), n));
  parts[1].append(diffTable(a, b));
  view.replaceChildren(...parts);
}

function groupOptions(list, selected) {
  const groups = new Map();
  for (const e of list) {
    if (!groups.has(e.work)) groups.set(e.work, []);
    groups.get(e.work).push(e);
  }
  return [...groups].map(([w, es]) => h('optgroup', { label: w }, es.map((e) => h('option', { value: e.key, selected: e.key === selected }, `${e.title} · ${idLabel(e)}`))));
}

function statusText(e) {
  return [
    e.state !== 'preview' ? STATE_LABEL[e.state] : null,
    e.verified ? '实机验证通过' : e.verification?.present ? '验证不符' : '未实机验证',
    e.hasPreview ? '有预览' : '无预览',
    e.exported ? '已导出' : e.packages?.length ? '空壳包' : null,
    e.presentation?.release ? (PRES_TAG[e.presentation.mode]?.[1] ?? '呈现方式未知') : null,
    REPLAY_TAG[e.replay?.state]?.[1] ?? null,
  ].filter(Boolean).join(' · ');
}

function diffTable(a, b) {
  const rows = [
    ['状态', statusText],
    ['ID', (e) => e.id],
    ['目录', (e) => (e.rel === '.' ? e.dirName : e.rel)],
    ['变体', (e) => e.variant ?? '—'],
    ['种子', (e) => e.seed ?? '—'],
    ['时长', (e) => (e.durationTicks != null ? `${fmtSec(e.durationSec, 2)} · ${e.durationTicks} tick` : '—')],
    ['帧率', (e) => (e.fps ? `${e.fps} fps` : '—')],
    ['分辨率', (e) => (e.width ? `${e.width}×${e.height}` : '—')],
    ['场景哈希', (e) => (e.sceneSha256 ? `${e.sceneSha256.slice(0, 12)}…` : '—')],
    ['警告', (e) => String(e.reportWarnings.length + e.notes.length)],
  ];
  const paramKeys = [...new Set([...Object.keys(a.params ?? {}), ...Object.keys(b.params ?? {})])];
  for (const k of paramKeys) rows.push([`参数 ${k}`, (e) => statValue(e.params?.[k])]);
  const statMap = (e) => new Map(flattenStats(e.stats).filter(([k]) => !/sha256|digest/i.test(k)));
  const sa = statMap(a);
  const sb = statMap(b);
  for (const k of new Set([...sa.keys(), ...sb.keys()])) rows.push([k, (e) => statValue((e === a ? sa : sb).get(k))]);
  const only = sessionGet('diffOnly') !== '0';
  const section = h('section', { class: `block diff${only ? ' only-diff' : ''}` });
  const toggle = h('button', {
    class: 'chip diff-toggle', type: 'button', 'aria-pressed': String(only),
    onclick: () => {
      const on = !section.classList.contains('only-diff');
      section.classList.toggle('only-diff', on);
      toggle.setAttribute('aria-pressed', String(on));
      sessionSet('diffOnly', on ? '1' : '0');
    },
  }, h('span', { class: 'chip-pip' }), '只看差异');
  const same = rows.filter(([, get]) => String(get(a)) === String(get(b))).length;
  const contentDiffs = rows.filter(([label, get]) => label !== 'ID' && label !== '目录' && String(get(a)) !== String(get(b))).length;
  section.append(
    h('div', { class: 'diff-head' }, h('h3', { class: 'label' }, '参数对照', h('span', { class: 'label-note' }, `${rows.length - same} 项不同 · ${same} 项相同`)), toggle),
    h('div', { class: 'diff-scroll' }, h('table', {},
      h('thead', {}, h('tr', {}, h('th', {}, ''), h('th', {}, h('b', { class: 'ab ab-a' }, 'A'), h('a', { href: hrefDetail(a.key) }, a.title)), h('th', {}, h('b', { class: 'ab ab-b' }, 'B'), h('a', { href: hrefDetail(b.key) }, b.title)))),
      h('tbody', {}, rows.map(([label, get]) => {
        const va = String(get(a));
        const vb = String(get(b));
        return h('tr', { class: va !== vb ? 'differs' : '' }, h('th', {}, label), h('td', {}, va), h('td', {}, vb));
      }))),
    contentDiffs === 0 ? h('p', { class: 'muted small same-all' }, '除 ID 和所在目录外，两版参数完全相同。') : null));
  return section;
}

function sessionGet(k) {
  try { return sessionStorage.getItem(k); } catch { return null; }
}
function sessionSet(k, v) {
  try { sessionStorage.setItem(k, v); } catch { /* 无存储时只影响记忆 */ }
}

// ---------- 全局交互 ----------
let searchTimer;
searchEl.addEventListener('input', () => {
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => {
    state.q = searchEl.value;
    if (parseHash().name !== 'library') location.hash = '#/';
    else renderLibrary();
  }, 120);
});
refreshBtn.addEventListener('click', async () => {
  const before = state.lib?.entries.length;
  await loadLibrary(true);
  await route();
  if (state.loadError) toast('刷新失败：连不上查看器服务');
  else toast(`已重新扫描：${state.lib.entries.length} 个版本${before != null && before !== state.lib.entries.length ? `（之前 ${before}）` : ''}`);
});
document.addEventListener('keydown', (ev) => {
  if (ev.key === '/' && !ev.target.closest?.('input, select, textarea')) {
    ev.preventDefault();
    searchEl.focus();
  } else if (ev.key === 'Escape' && parseHash().name !== 'library' && !ev.target.closest?.('input, select')) {
    location.hash = '#/';
  }
});
document.addEventListener('visibilitychange', async () => {
  if (document.visibilityState === 'visible' && parseHash().name === 'library' && state.lib) {
    await loadLibrary(true);
    renderLibrary();
    renderTray();
  }
});

route();
