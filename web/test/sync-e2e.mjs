#!/usr/bin/env node
// 试听同步回归：比较页两路在“有声一路换时钟”时的实际显示帧对齐。用 ffmpeg 合成不同片长、帧率、带正弦音轨的夹具，
// 在系统 Chrome 里用 requestVideoFrameCallback 记录两路每次呈现的帧，取两路呈现时刻的并集，
// 每个时刻比较两路“当前在屏”的帧号：取各帧中点（时间戳 + 半帧，各按自己的帧率），换算到较粗的帧格；同帧率时就是帧号差。不装音频探针，不改页面计时。
// 场景：静音/试听 A/试听 B/再静音 反复切换（切换后 1 秒内算瞬态，之后算持续）、20 秒以上持续有声、
// 0.5×/0.25×/0.1× 慢放带声、循环回绕、不同帧率、暂停与逐帧。
// 用法：node studio/web/test/sync-e2e.mjs <新的输出目录> [--rounds 4] [--headed] [--app <对照用 app.js>]
// 输出目录必须不存在或为空：夹具与 summary.json 写在里面，脚本不删除任何文件。
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const sha = (f) => crypto.createHash('sha256').update(fs.readFileSync(f)).digest('hex');
const WEB = path.resolve(here, '..');
const argv = process.argv.slice(2);
const ri = argv.indexOf('--rounds');
const ROUNDS = ri >= 0 ? Number(argv.splice(ri, 2)[1]) : 4;
// --headed：有头 Chrome（真实显示刷新与音频设备路径）；页面音量压到 3%，仍非零，不改变有声一路的计时方式。
const hi = argv.indexOf('--headed');
const HEADED = hi >= 0;
if (HEADED) argv.splice(hi, 1);
// --app <文件>：用另一份 app.js 替换页面脚本（只在浏览器里拦截替换，不改 public/），用来在同一套测量下对照改动前的版本。
const ai = argv.indexOf('--app');
const APP = ai >= 0 ? path.resolve(argv.splice(ai, 2)[1]) : null;
// --only <词>：只跑名称含该词的场景（调试用；正式记录跑全部）。
const oi = argv.indexOf('--only');
const ONLY = oi >= 0 ? argv.splice(oi, 2)[1] : null;
if (!argv[0]) {
  console.error('用法：node test/sync-e2e.mjs <新的输出目录>（必须指定，且不存在或为空）');
  process.exit(2);
}
const OUT = path.resolve(argv[0]);
if (fs.existsSync(OUT) && fs.readdirSync(OUT).length) {
  console.error(`输出目录已存在且不为空，不覆盖：${OUT}`);
  process.exit(2);
}
fs.mkdirSync(OUT, { recursive: true });
const FIX = path.join(OUT, 'fixtures');
fs.mkdirSync(FIX);

const { chromium } = await import('playwright-core');

// 浏览器给开关声音的一路换音频时钟，阶跃可能在切换当下，也可能晚一两秒（静音一路延后切到空输出），所以不按“切换后固定时长”
// 划分瞬态，而看偏差持续了多久：任何时刻帧差 ≤ max；帧差 ≥ 1 的连续时长 ≤ run1Ms；帧差 ≥ 2 的连续时长 ≤ run2Ms。
// 另记切换后 1 秒内外的最大帧差（transient / steady）和持续段平均时钟差，仅供参考。
const SETTLE_MS = 1000;
// max 取 3：有头 Chrome 实测出现过“上一阶段晚到的阶跃还没追平就又切换”叠成 3 帧（约 0.12 秒，0.33 秒内回到 1 帧以内）。
const LIMITS = { max: 3, run1Ms: 1500, run2Ms: 500 };

function makeWork(id, { seconds, fps, tone }) {
  const dir = path.join(FIX, id);
  fs.mkdirSync(dir);
  execFileSync('ffmpeg', ['-v', 'error', '-y',
    '-f', 'lavfi', '-i', `testsrc2=size=640x360:rate=${fps}:duration=${seconds}`,
    '-f', 'lavfi', '-i', `sine=frequency=${tone}:sample_rate=48000:duration=${seconds}`,
    '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-b:a', '128k', '-movflags', '+faststart', path.join(dir, 'preview.mp4')], { stdio: 'inherit' });
  fs.writeFileSync(path.join(dir, 'report.json'), JSON.stringify({
    version: 1, id, title: `${id} · ${fps}fps ${seconds}s ${tone}Hz`, work: '同步夹具', seed: 1, fps, width: 640, height: 360, durationTicks: Math.round(seconds * 20),
    sceneSha256: null, artifacts: { preview: 'preview.mp4' }, warnings: [], status: 'preview', stats: {}, source: { effect: '同步夹具（测试生成）' },
  }, null, 2));
}
const FIXTURES = {
  'a30-long': { seconds: 26, fps: 30, tone: 440 },
  'b30-short': { seconds: 10, fps: 30, tone: 880 },
  'b30-long': { seconds: 24, fps: 30, tone: 880 },
  'a24': { seconds: 10, fps: 24, tone: 440 },
  'b60': { seconds: 8, fps: 60, tone: 880 },
  'a25': { seconds: 9, fps: 25, tone: 440 },
  'b25': { seconds: 8, fps: 25, tone: 880 },
  // 与 listen-e2e 的 tone-a / tone-b 相同，用来按旧口径复现那两项同步检查。
  'la': { seconds: 6, fps: 30, tone: 440 },
  'lb': { seconds: 4, fps: 30, tone: 880 },
};
for (const [id, o] of Object.entries(FIXTURES)) makeWork(id, o);

const server = await new Promise((resolve, reject) => {
  const child = spawn(process.execPath, [path.join(WEB, 'serve.mjs'), FIX, '--port', '0'], { cwd: OUT, env: { ...process.env, INIT_CWD: '' } });
  let out = '';
  child.stderr.on('data', (c) => { out += c; });
  child.stdout.on('data', (c) => {
    out += c;
    const m = /http:\/\/127\.0\.0\.1:(\d+)\//.exec(out);
    if (m) resolve({ child, url: `http://127.0.0.1:${m[1]}/` });
  });
  child.on('exit', () => reject(new Error(out)));
});
const compareUrl = (a, b) => `${server.url}#/c/${encodeURIComponent(`0:${a}`)}/${encodeURIComponent(`0:${b}`)}`;

const browser = await chromium.launch({ channel: 'chrome', headless: !HEADED });
const chromeVersion = browser.version();
const results = [];
const measurements = {};
const check = async (name, fn) => {
  if (ONLY && !name.includes(ONLY)) return;
  try {
    await fn();
    results.push(['✔', name]);
  } catch (err) {
    results.push(['✘', name, err.message.split('\n')[0]]);
  }
};
const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
if (APP) await ctx.route(/\/app\.js(\?|$)/, (route) => route.fulfill({ path: APP, contentType: 'text/javascript; charset=utf-8' }));
const errors = [];

// 打开比较页并装记录器：每路每次呈现记 [expectedDisplayTime, mediaTime]；另逐帧记未静音路数、走带时钟和 seeking/pause/emptied 事件。
async function openPair(a, b) {
  const page = await ctx.newPage();
  page.on('pageerror', (e) => errors.push(e.message));
  await page.goto(compareUrl(a, b));
  await page.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
  await page.mouse.click(5, 5);
  if (HEADED) await page.locator('.snd-vol').fill('5');
  await page.evaluate((fps) => {
    const vids = window.__gallery.videos;
    const R = (window.__rec = { fps, shown: vids.map(() => []), ticks: [], marks: [], events: { seeking: 0, pause: 0, emptied: 0 }, rates: vids.map(() => new Set()) });
    vids.forEach((v, i) => {
      const cb = (now, md) => { R.shown[i].push([md.expectedDisplayTime, md.mediaTime]); v.requestVideoFrameCallback(cb); };
      v.requestVideoFrameCallback(cb);
      for (const ev of Object.keys(R.events)) v.addEventListener(ev, () => { R.events[ev]++; });
      v.addEventListener('ratechange', () => R.rates[i].add(v.playbackRate));
    });
    const f = () => {
      R.ticks.push([performance.now(), window.__gallery.time, vids.filter((v) => !v.muted).length, window.__gallery.playing]);
      requestAnimationFrame(f);
    };
    requestAnimationFrame(f);
    R.mark = (name) => R.marks.push([performance.now(), name]);
    R.resetEvents = () => { for (const k of Object.keys(R.events)) R.events[k] = 0; };
  }, [FIXTURES[a].fps, FIXTURES[b].fps]);
  return page;
}
const mark = (page, name) => page.evaluate((n) => window.__rec.mark(n), name);
const pick = (page, label) => page.locator('.snd-pick', { hasText: label }).click();

// 把记录切成阶段：每个阶段从 mark 到下一个 mark；给出在屏帧差（A 帧号 − B 帧号，按较粗帧率）的瞬态/持续最值与直方图。
async function analyse(page) {
  const raw = await page.evaluate(() => {
    const R = window.__rec;
    return { shown: R.shown, ticks: R.ticks, marks: R.marks, events: R.events, rates: R.rates.map((s) => [...s].sort((x, y) => x - y)), fps: R.fps };
  });
  const coarse = Math.min(...raw.fps);
  const ev = [...raw.shown[0].map((x) => [x[0], 0, x[1]]), ...raw.shown[1].map((x) => [x[0], 1, x[1]])].sort((p, q) => p[0] - q[0]);
  const cur = [null, null];
  const diffs = [];
  for (let i = 0; i < ev.length; i++) {
    cur[ev[i][1]] = ev[i][2];
    if (i + 1 < ev.length && Math.abs(ev[i + 1][0] - ev[i][0]) < 1) continue;
    if (cur[0] != null && cur[1] != null) {
      const ca = cur[0] + 0.5 / raw.fps[0];
      const cb = cur[1] + 0.5 / raw.fps[1];
      diffs.push([ev[i][0], Math.floor(ca * coarse + 1e-3) - Math.floor(cb * coarse + 1e-3), ca - cb]);
    }
  }
  const phases = [];
  for (let k = 0; k < raw.marks.length; k++) {
    const [t0, name] = raw.marks[k];
    if (name === 'end') continue;
    const t1 = raw.marks[k + 1]?.[0] ?? Infinity;
    const seg = diffs.filter((d) => d[0] >= t0 && d[0] < t1);
    const tr = seg.filter((d) => d[0] < t0 + SETTLE_MS).map((d) => d[1]);
    const stSeg = seg.filter((d) => d[0] >= t0 + SETTLE_MS);
    const st = stSeg.map((d) => d[1]);
    // 持续段两路帧中点的平均差（毫秒）：去掉逐帧呈现抖动后的时钟偏差。
    const steadyMeanMs = stSeg.length ? Math.round((stSeg.reduce((s, d) => s + d[2], 0) / stSeg.length) * 10000) / 10 : null;
    const ab = (xs) => (xs.length ? Math.max(...xs.map(Math.abs)) : null);
    const settle = (() => { const last = seg.findLastIndex((d) => d[1] !== 0); return last < 0 ? 0 : Math.round(seg[last][0] - t0); })();
    const run = (k) => {
      let best = 0;
      let from = null;
      for (const d of seg) {
        if (Math.abs(d[1]) >= k) from ??= d[0];
        else if (from != null) { best = Math.max(best, d[0] - from); from = null; }
      }
      if (from != null) best = Math.max(best, seg[seg.length - 1][0] - from);
      return Math.round(best);
    };
    // 旧口径（listen-e2e）：起点后 500–950 ms，两路同一显示时刻（取整毫秒）配对，|帧时间差| × 30 取整。
    const other = new Map(raw.shown[1].map((x) => [Math.round(x[0]), x[1]]));
    const old = raw.shown[0].filter((x) => x[0] >= t0 + 500 && x[0] < Math.min(t1, t0 + 950)).map((x) => [x, other.get(Math.round(x[0]))]).filter(([, y]) => y != null).map(([x, y]) => Math.round(Math.abs(x[1] - y) * 30));
    phases.push({ name, n: seg.length, oldWindowMax: old.length ? Math.max(...old) : null, max: ab(seg.map((d) => d[1])), run1Ms: run(1), run2Ms: run(2), transient: ab(tr), steady: ab(st), steadyMeanMs, steadyNonZeroPct: st.length ? Math.round((st.filter((x) => x !== 0).length / st.length) * 1000) / 10 : null, lastNonZeroMs: settle, hist: seg.reduce((h, d) => { h[d[1]] = (h[d[1]] ?? 0) + 1; return h; }, {}) });
  }
  // 只看连续播放中相邻两帧（跳转、循环回绕之外）的时钟是否倒退。
  const back = raw.ticks.filter((x, i) => i && x[3] && raw.ticks[i - 1][3] && x[0] - raw.ticks[i - 1][0] < 100 && x[1] < raw.ticks[i - 1][1] - 1e-3 && x[1] > 0.2).length;
  return { phases, events: raw.events, rates: raw.rates, maxUnmuted: Math.max(0, ...raw.ticks.map((x) => x[2])), clockBack: back };
}
const worst = (ph) => ({
  max: Math.max(...ph.map((p) => p.max ?? 0)),
  run1Ms: Math.max(...ph.map((p) => p.run1Ms)),
  run2Ms: Math.max(...ph.map((p) => p.run2Ms)),
  transient: Math.max(...ph.map((p) => p.transient ?? 0)),
  steady: Math.max(...ph.map((p) => p.steady ?? 0)),
});
const assertPhases = (phases, label, lim = LIMITS) => {
  for (const p of phases) {
    assert.ok(p.n > 5, `${label} ${p.name} 没量到帧`);
    const why = `${label} ${p.name}：最大 ${p.max} 帧，≥1 帧持续 ${p.run1Ms} ms，≥2 帧持续 ${p.run2Ms} ms（${JSON.stringify(p.hist)}）`;
    assert.ok(p.max <= lim.max && (lim.run1Ms == null || p.run1Ms <= lim.run1Ms) && p.run2Ms <= lim.run2Ms, why);
  }
};
// 只有 30 fps 是同步目标（现有作品全是 30 fps）。另两组按实测界定：
// 25 fps 在 60 Hz 合成下每帧停 2 或 3 次刷新，两路节奏各自错开，有声时改动前后都实测到 2–3 帧；
// 24/60 帧率不同，帧格本身就错开，页面不做在屏帧追赶（走改动前的 currentTime 阈值路径，代码与改动前相同），
// 有头 Chrome 实测出现过 3 帧（75 ms），只核对 ≥2 帧不持续。run1Ms 为 null 表示不限。
const PAIR_LIMITS = { 'a24/b60': { max: 3, run1Ms: null, run2Ms: 500 }, 'a25/b25': { max: 3, run1Ms: null, run2Ms: 1000 } };

try {
  // ---- 1. 同帧率、不同片长：反复切换 ----
  await check(`切换 ${ROUNDS} 轮（30fps，26s / 10s）：帧差 ≤ ${LIMITS.max}，≥1 帧不超过 ${LIMITS.run1Ms} ms、≥2 帧不超过 ${LIMITS.run2Ms} ms；不跳转、不暂停、不重置时钟、最多一路有声`, async () => {
    const page = await openPair('a30-long', 'b30-short');
    const rounds = [];
    const paused = [];
    for (let r = 0; r < ROUNDS; r++) {
      await page.evaluate(() => window.__gallery.seek(0.3));
      await page.waitForTimeout(250);
      await page.evaluate(() => window.__rec.resetEvents());
      await page.click('.tbtn-play');
      await mark(page, 'muted');
      await page.waitForTimeout(1600);
      await pick(page, 'A');
      await mark(page, 'A');
      await page.waitForTimeout(2500);
      await pick(page, 'B');
      await mark(page, 'B');
      await page.waitForTimeout(2500);
      await pick(page, '静音');
      await mark(page, 'mutedAgain');
      await page.waitForTimeout(1800);
      await mark(page, 'end');
      const s = await page.evaluate(() => ({ t: window.__gallery.time, playing: window.__gallery.playing, ev: { ...window.__rec.events } }));
      rounds.push(s);
      await page.click('.tbtn-play');
      await page.waitForTimeout(120);
      paused.push(await page.evaluate(() => { const [a, b] = window.__gallery.videos; return Math.abs(a.currentTime - b.currentTime); }));
    }
    const res = await analyse(page);
    await page.close();
    measurements.switching = { ...res, pausedDiffMax: Math.max(...paused), worst: worst(res.phases) };
    for (const s of rounds) {
      assert.ok(s.playing && s.t > 7.5, `t=${s.t}`);
      assert.deepEqual(s.ev, { seeking: 0, pause: 0, emptied: 0 });
    }
    assert.equal(res.maxUnmuted, 1, '某一帧两路同时未静音');
    assert.equal(res.clockBack, 0, '时钟倒退');
    assert.ok(Math.max(...paused) < 0.5 / 30, `暂停后差 ${Math.max(...paused)}`);
    assertPhases(res.phases, '切换');
  });

  // ---- 1b. 带声起播：先选好试听哪一版再按播放 ----
  await check(`带声起播（30fps，A、B 各 6 次，每次看 3 秒）：帧差 ≤ ${LIMITS.max}，≥1 帧不超过 ${LIMITS.run1Ms} ms、≥2 帧不超过 ${LIMITS.run2Ms} ms`, async () => {
    const page = await openPair('a30-long', 'b30-short');
    for (const side of ['A', 'B']) {
      for (let r = 0; r < 6; r++) {
        await page.evaluate(() => window.__gallery.seek(0.3));
        await page.waitForTimeout(200);
        await pick(page, side);
        await page.click('.tbtn-play');
        await mark(page, `start-${side}`);
        await page.waitForTimeout(3000);
        await mark(page, 'end');
        await page.click('.tbtn-play');
        await pick(page, '静音');
        await page.waitForTimeout(150);
      }
    }
    const res = await analyse(page);
    await page.close();
    measurements.audibleStart = { ...res, worst: worst(res.phases) };
    assertPhases(res.phases, '带声起播');
  });

  // ---- 2. 长时间有声：A 12 秒、B 10 秒，看是否随时间累积 ----
  await check(`持续有声 22 秒（30fps，26s / 24s）：偏差不持续，后段（各自开声 5–6 秒后）不累积（最大 1 帧，≥1 帧不超过 ${LIMITS.run1Ms} ms）`, async () => {
    const page = await openPair('a30-long', 'b30-long');
    await page.evaluate(() => window.__gallery.seek(0.5));
    await page.waitForTimeout(250);
    await pick(page, 'A');
    await page.click('.tbtn-play');
    await mark(page, 'A-start');
    await page.waitForTimeout(6000);
    await mark(page, 'A-late');
    await page.waitForTimeout(6000);
    await pick(page, 'B');
    await mark(page, 'B');
    await page.waitForTimeout(5000);
    await mark(page, 'B-late');
    await page.waitForTimeout(5000);
    await mark(page, 'end');
    const res = await analyse(page);
    await page.click('.tbtn-play');
    await page.close();
    measurements.longAudible = { ...res, worst: worst(res.phases) };
    assertPhases(res.phases, '持续有声');
    // 后段也可能遇到浏览器延后几秒才做的换时钟（实测开声约 6 秒后出现过一次 1 帧、533 ms 即拉回），只要求不出现 2 帧、不累积。
    for (const p of res.phases.filter((x) => /late/.test(x.name))) assert.ok(p.max <= 1 && p.run1Ms <= LIMITS.run1Ms, `${p.name} 后段帧差 ${p.max}，≥1 帧持续 ${p.run1Ms} ms（${JSON.stringify(p.hist)}）`);
  });

  // ---- 3. 慢放带声 ----
  await check(`慢放 0.5× / 0.25× / 0.1× 带声（30fps）：帧差 ≤ ${LIMITS.max}，偏差不持续；暂停后速度复原`, async () => {
    const page = await openPair('a30-long', 'b30-long');
    const out = {};
    for (const [rate, label, ms] of [[0.5, '0.5×', 3500], [0.25, '0.25×', 3500], [0.1, '0.1×', 4000]]) {
      await page.locator('.rates .rate', { hasText: label }).click();
      await page.evaluate(() => window.__gallery.seek(1.0));
      await page.waitForTimeout(200);
      await pick(page, 'A');
      await page.click('.tbtn-play');
      await mark(page, `${rate}-A`);
      await page.waitForTimeout(ms);
      await pick(page, 'B');
      await mark(page, `${rate}-B`);
      await page.waitForTimeout(ms);
      await mark(page, 'end');
      await page.click('.tbtn-play');
      await pick(page, '静音');
      const rates = await page.evaluate(() => window.__gallery.videos.map((v) => v.playbackRate));
      out[label] = rates;
      assert.deepEqual(rates, [rate, rate], `暂停后速度应回到 ${rate}`);
    }
    const res = await analyse(page);
    await page.close();
    measurements.slow = { ...res, pausedRates: out, worst: worst(res.phases) };
    assertPhases(res.phases, '慢放');
  });

  // ---- 4. 循环回绕（有声） ----
  await check(`循环回绕带声（30fps，26s / 10s）：回绕后偏差不持续，有声一路不变`, async () => {
    const page = await openPair('a30-long', 'b30-short');
    await pick(page, 'B');
    await page.evaluate(() => window.__gallery.seek(window.__gallery.total - 1.2));
    await page.waitForTimeout(250);
    await page.click('.tbtn-play');
    await page.waitForFunction(() => window.__gallery.playing && window.__gallery.time < 1, null, { timeout: 5000 });
    await mark(page, 'wrapped');
    await page.waitForTimeout(3500);
    await mark(page, 'end');
    const st = await page.evaluate(() => ({ muted: window.__gallery.videos.map((v) => v.muted), playing: window.__gallery.playing, t: window.__gallery.time }));
    const res = await analyse(page);
    await page.click('.tbtn-play');
    await page.close();
    measurements.loop = { ...res, after: st, worst: worst(res.phases) };
    assert.deepEqual(st.muted, [true, false]);
    assert.ok(st.playing && st.t > 2, JSON.stringify(st));
    assertPhases(res.phases, '循环');
  });

  // ---- 5. 其他帧率：24/60 混合、25/25 ----
  for (const [a, b] of [['a24', 'b60'], ['a25', 'b25']]) {
    const lim = PAIR_LIMITS[`${a}/${b}`];
    await check(`帧率 ${FIXTURES[a].fps}/${FIXTURES[b].fps} fps 切换 2 轮（按实测界定）：按较粗帧格帧差 ≤ ${lim.max}，≥2 帧不超过 ${lim.run2Ms} ms`, async () => {
      const page = await openPair(a, b);
      for (let r = 0; r < 2; r++) {
        await page.evaluate(() => window.__gallery.seek(0.2));
        await page.waitForTimeout(200);
        await page.click('.tbtn-play');
        await mark(page, 'muted');
        await page.waitForTimeout(1300);
        await pick(page, 'A');
        await mark(page, 'A');
        await page.waitForTimeout(1800);
        await pick(page, 'B');
        await mark(page, 'B');
        await page.waitForTimeout(1800);
        await mark(page, 'end');
        await page.click('.tbtn-play');
        await pick(page, '静音');
      }
      const res = await analyse(page);
      await page.close();
      measurements[`fps-${a}-${b}`] = { ...res, worst: worst(res.phases) };
      assertPhases(res.phases, `${a}/${b}`, lim);
    });
  }

  // ---- 5b. 画面滚出视口 ----
  await check('有声播放时画面滚出视口 5 秒：不误变速、不误跳转；滚回后两路帧差 ≤ 1', async () => {
    const page = await openPair('a30-long', 'b30-long');
    await page.evaluate(() => window.__gallery.seek(0.5));
    await pick(page, 'B');
    await page.click('.tbtn-play');
    await page.waitForTimeout(2500);
    const hide = await page.evaluate(async () => {
      const vids = window.__gallery.videos;
      const seen = { rates: vids.map(() => new Set()), seeking: 0 };
      const offs = vids.flatMap((v, i) => {
        const r = () => seen.rates[i].add(v.playbackRate);
        const s = () => { seen.seeking++; };
        v.addEventListener('ratechange', r);
        v.addEventListener('seeking', s);
        return [() => v.removeEventListener('ratechange', r), () => v.removeEventListener('seeking', s)];
      });
      document.querySelector('.cmp-stage').style.marginBottom = '3000px';
      window.scrollTo(0, document.documentElement.scrollHeight);
      await new Promise((r) => setTimeout(r, 5000));
      const visible = [...document.querySelectorAll('.screen')].some((n) => { const b = n.getBoundingClientRect(); return b.bottom > 0 && b.top < innerHeight; });
      window.scrollTo(0, 0);
      offs.forEach((f) => f());
      return { rates: seen.rates.map((x) => [...x]), seeking: seen.seeking, visible };
    });
    await mark(page, 'back');
    await page.waitForTimeout(2000);
    await mark(page, 'end');
    const res = await analyse(page);
    await page.click('.tbtn-play');
    await page.close();
    measurements.offscreen = { hide, ...res, worst: worst(res.phases) };
    assert.equal(hide.visible, false, '画面没有滚出视口');
    assert.equal(hide.seeking, 0, `滚出视口期间跳转 ${hide.seeking} 次`);
    assert.ok(hide.rates.every((r) => r.every((x) => Math.abs(x - 1) <= 0.1)), `滚出视口期间速度 ${JSON.stringify(hide.rates)}`);
    assertPhases(res.phases, '滚回', { max: 1, run1Ms: LIMITS.run1Ms, run2Ms: 0 });
  });

  // ---- 6. 暂停与逐帧 ----
  await check('暂停与逐帧（带声播放后）：暂停后两路 currentTime 差 < 半帧，逐帧 ±1/±3 两路停在同一帧、速度回到选定值', async () => {
    const page = await openPair('a30-long', 'b30-short');
    const fails = [];
    const samples = [];
    for (const side of ['A', 'B']) {
      await pick(page, side);
      await page.evaluate(() => window.__gallery.seek(1.0));
      await page.click('.tbtn-play');
      await page.waitForTimeout(1400);
      await page.click('.tbtn-play');
      await page.waitForTimeout(150);
      for (const keys of [['ArrowRight'], ['ArrowLeft'], ['ArrowRight', 'ArrowRight', 'ArrowRight'], ['ArrowLeft', 'ArrowLeft', 'ArrowLeft']]) {
        const before = await page.evaluate(() => Math.floor(window.__gallery.time * 30 + 1e-4));
        for (const k of keys) await page.locator('body').press(k);
        await page.waitForFunction(() => window.__gallery.videos.every((v) => !v.seeking));
        const s = await page.evaluate(() => ({ t: window.__gallery.time, cts: window.__gallery.videos.map((v) => v.currentTime), rates: window.__gallery.videos.map((v) => v.playbackRate) }));
        const want = before + (keys[0] === 'ArrowRight' ? 1 : -1) * keys.length;
        const frames = s.cts.map((c) => Math.floor(c * 30 + 1e-4));
        samples.push({ side, keys: keys.length, dir: keys[0], want, frames, rates: s.rates });
        if (frames.some((f) => f !== want) || s.rates.some((r) => r !== 1)) fails.push({ side, want, frames, rates: s.rates });
      }
      const p = await page.evaluate(() => { const [a, b] = window.__gallery.videos; return Math.abs(a.currentTime - b.currentTime); });
      if (p >= 0.5 / 30) fails.push({ side, pausedDiff: p });
    }
    await page.close();
    measurements.pauseStep = { samples };
    assert.deepEqual(fails, []);
  });

  // ---- 7. 旧口径复现：listen-e2e 里两项同步检查的同一夹具、同一步骤、同一算法（同毫秒配对、点击后立即量） ----
  await check('旧口径复现（listen-e2e 同步两项）：切换 4 轮各窗帧差 ≤ 1、带声起播 A/B 各 8 次帧差 ≤ 1、暂停后差 < 半帧', async () => {
    const sp = await ctx.newPage();
    sp.on('pageerror', (e) => errors.push(e.message));
    await sp.goto(compareUrl('la', 'lb'));
    await sp.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
    await sp.mouse.click(5, 5);
    if (HEADED) await sp.locator('.snd-vol').fill('5');
    const frameDiffs = (ms) => sp.evaluate(async (ms) => {
      const vids = window.__gallery.videos;
      const rec = vids.map(() => new Map());
      let stop = false;
      vids.forEach((v, i) => {
        const cb = (now, md) => { rec[i].set(Math.round(md.expectedDisplayTime), md.mediaTime); if (!stop) v.requestVideoFrameCallback(cb); };
        v.requestVideoFrameCallback(cb);
      });
      await new Promise((r) => setTimeout(r, ms));
      stop = true;
      const out = [];
      for (const [k, m0] of rec[0]) { const m1 = rec[1].get(k); if (m1 != null) out.push(Math.round(Math.abs(m0 - m1) * 30)); }
      return out;
    }, ms);
    const spick = (label) => sp.locator('.snd-pick', { hasText: label }).click();
    const rounds = [];
    const pausedDiffs = [];
    for (let r = 0; r < 4; r++) {
      await sp.evaluate(() => window.__gallery.seek(0.2));
      await sp.waitForTimeout(200);
      await sp.click('.tbtn-play');
      await sp.waitForTimeout(250);
      const w = { muted: await frameDiffs(500) };
      await spick('A');
      w.A = await frameDiffs(600);
      await spick('B');
      w.B = await frameDiffs(600);
      await spick('静音');
      w.mutedAgain = await frameDiffs(500);
      await sp.click('.tbtn-play');
      await sp.waitForTimeout(80);
      const p = await sp.evaluate(() => window.__gallery.videos.map((v) => v.currentTime));
      pausedDiffs.push(Math.abs(p[0] - p[1]));
      rounds.push(Object.fromEntries(Object.entries(w).map(([k, d]) => [k, d.length > 10 ? Math.max(...d) : null])));
    }
    const dist = { A: [], B: [] };
    for (const side of ['A', 'B']) {
      for (let i = 0; i < 8; i++) {
        await sp.evaluate(() => window.__gallery.seek(0.3));
        await spick(side);
        await sp.click('.tbtn-play');
        await sp.waitForTimeout(500);
        const d = await frameDiffs(450);
        dist[side].push(d.length ? Math.max(...d) : null);
        await sp.click('.tbtn-play');
        await sp.waitForTimeout(80);
        const p = await sp.evaluate(() => window.__gallery.videos.map((v) => v.currentTime));
        pausedDiffs.push(Math.abs(p[0] - p[1]));
        await spick('静音');
      }
    }
    await sp.close();
    measurements.oldMetric = { syncSwitch: rounds, audibleStart: dist, pausedDiffMax: Math.max(...pausedDiffs) };
    const bad = [...rounds.flatMap((w) => Object.values(w)), ...dist.A, ...dist.B].filter((d) => d == null || d > 1);
    assert.ok(Math.max(...pausedDiffs) < 0.5 / 30, `暂停后差 ${Math.max(...pausedDiffs)}`);
    assert.equal(bad.length, 0, `切换 ${JSON.stringify(rounds)}；起播 ${JSON.stringify(dist)}`);
  });

  await check('没有页面脚本错误', async () => assert.deepEqual(errors, []));
} finally {
  await browser.close();
  server.child.kill();
}

const passed = results.filter((r) => r[0] === '✔').length;
const summary = {
  finishedAt: new Date().toISOString(),
  chrome: chromeVersion,
  headless: !HEADED,
  app: { file: APP ?? path.join(WEB, 'public/app.js'), sha256: sha(APP ?? path.join(WEB, 'public/app.js')) },
  test: { file: fileURLToPath(import.meta.url), sha256: sha(fileURLToPath(import.meta.url)) },
  rounds: ROUNDS,
  only: ONLY,
  limits: { ...LIMITS, settleMs: SETTLE_MS, pairs: PAIR_LIMITS },
  fixtures: FIXTURES,
  results: results.map(([ok, name, why]) => ({ ok: ok === '✔', name, why: why ?? null })),
  measurements,
  passed,
  total: results.length,
};
fs.writeFileSync(path.join(OUT, 'summary.json'), `${JSON.stringify(summary, null, 2)}\n`);
for (const r of results) console.log(r.join('  '));
for (const [k, m] of Object.entries(measurements)) if (m.phases) console.log(k, JSON.stringify(m.worst), m.phases.map((p) => `${p.name}:${p.max}/${p.run1Ms}/${p.run2Ms}(${p.steadyMeanMs ?? '-'}ms${k === 'audibleStart' ? ` 旧口径${p.oldWindowMax}` : ''})`).join(' '));
console.log(`\n输出目录：${OUT}`);
console.log(passed === results.length ? `全部 ${results.length} 项通过` : `${results.length - passed} 项失败`);
process.exit(passed === results.length ? 0 : 1);
