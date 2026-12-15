#!/usr/bin/env node
// 试听回归：带真实音轨的浏览器交互测试。用 ffmpeg 合成可辨认的正弦音（A 440 Hz 6 秒、B 880 Hz 4 秒）、
// 无声旧作品和加载失败的作品，另把原创作品目录与本机原版样例原地只读起服务；在系统 Chrome 里接 AnalyserNode，
// 按实际输出的音频信号核对：默认静音、开声、音量比例、A/B 切换只放一路且不动时钟、短版播完、离开清理、悬停静音、下载规则不变。
// 用法：node studio/web/test/listen-e2e.mjs <新的输出目录> [--original <原创作品目录>] [--vanilla <本机原版样例目录>]
// 输出目录必须不存在或为空：夹具、截图、summary.json 都写在里面，脚本不删除任何文件。
// 本机原版样例只原地起服务、只在浏览器内存里播放；页面关闭缓存，不录像、不抓包、不复制。
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const WEB = path.resolve(here, '..');
const STUDIO = path.resolve(WEB, '..');
const argv = process.argv.slice(2);
const opt = (name, def) => {
  const i = argv.indexOf(name);
  if (i < 0) return def;
  const v = argv[i + 1];
  argv.splice(i, 2);
  return path.resolve(v);
};
const ORIGINAL = opt('--original', path.join(STUDIO, 'out/acceptance/calibration-02.YXB4s4/original'));
const VANILLA = opt('--vanilla', path.join(STUDIO, 'out/acceptance/calibration-02.YXB4s4/.qa/vanilla'));
if (!argv[0]) {
  console.error('用法：node test/listen-e2e.mjs <新的输出目录>（必须指定，且不存在或为空）');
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

// ---------- 夹具：可测音频信号 ----------
function ffmpeg(args) {
  execFileSync('ffmpeg', ['-v', 'error', '-y', ...args], { stdio: 'inherit' });
}
function makeWork(id, { title, work, seconds, tone, broken = false, wav = false }) {
  const dir = path.join(FIX, id);
  fs.mkdirSync(dir);
  const mp4 = path.join(dir, 'preview.mp4');
  const artifacts = { preview: 'preview.mp4' };
  if (broken) {
    fs.writeFileSync(mp4, 'not really a video');
  } else {
    const input = ['-f', 'lavfi', '-i', `testsrc2=size=640x360:rate=30:duration=${seconds}`];
    if (tone) input.push('-f', 'lavfi', '-i', `sine=frequency=${tone}:sample_rate=48000:duration=${seconds}`);
    ffmpeg([...input, '-c:v', 'libx264', '-pix_fmt', 'yuv420p', ...(tone ? ['-c:a', 'aac', '-b:a', '128k'] : ['-an']), '-movflags', '+faststart', mp4]);
    ffmpeg(['-ss', '1', '-i', mp4, '-frames:v', '1', path.join(dir, 'cover.png')]);
    artifacts.cover = 'cover.png';
  }
  if (wav) {
    ffmpeg(['-f', 'lavfi', '-i', `sine=frequency=${tone ?? 660}:sample_rate=48000:duration=1`, path.join(dir, 'preview.wav')]);
    artifacts.audio = 'preview.wav';
  }
  fs.writeFileSync(path.join(dir, 'report.json'), JSON.stringify({
    version: 1, id, title, work, seed: 1, fps: 30, width: 640, height: 360, durationTicks: Math.round(seconds * 20),
    sceneSha256: null, artifacts, warnings: [], status: 'preview', stats: {}, source: { effect: '试听夹具（测试生成）' },
  }, null, 2));
}
makeWork('tone-a', { title: 'A · 440Hz 正弦', work: '试听夹具', seconds: 6, tone: 440 });
makeWork('tone-b', { title: 'B · 880Hz 正弦', work: '试听夹具', seconds: 4, tone: 880 });
makeWork('silent-c', { title: '无声旧作品', work: '试听夹具', seconds: 4 });
makeWork('broken-d', { title: '音轨视频损坏', work: '试听夹具', seconds: 3, tone: 660, broken: true, wav: true });

// ---------- 服务：夹具 + 原创作品 + 本机原版样例（后两者原地只读） ----------
const roots = [FIX, ORIGINAL, VANILLA].filter((r) => fs.existsSync(r));
const haveOriginal = roots.includes(ORIGINAL);
const haveVanilla = roots.includes(VANILLA);
const rootIndex = (r) => roots.indexOf(r);
const server = await new Promise((resolve, reject) => {
  const child = spawn(process.execPath, [path.join(WEB, 'serve.mjs'), ...roots, '--port', '0'], { cwd: OUT, env: { ...process.env, INIT_CWD: '' } });
  let out = '';
  child.stderr.on('data', (c) => { out += c; });
  child.stdout.on('data', (c) => {
    out += c;
    const m = /http:\/\/127\.0\.0\.1:(\d+)\//.exec(out);
    if (m) resolve({ child, url: `http://127.0.0.1:${m[1]}/` });
  });
  child.on('exit', () => reject(new Error(out)));
});
const K = {
  a: '0:tone-a', b: '0:tone-b', silent: '0:silent-c', broken: '0:broken-d',
  ensemble: `${rootIndex(ORIGINAL)}:layers-ensemble`, star: `${rootIndex(ORIGINAL)}:layers-star-rite`, ring: `${rootIndex(VANILLA)}:minimal-ring`,
};
const detailUrl = (k) => `${server.url}#/v/${encodeURIComponent(k)}`;
const compareUrl = (a, b) => `${server.url}#/c/${encodeURIComponent(a)}/${encodeURIComponent(b)}`;

const browser = await chromium.launch({ channel: 'chrome' });
const chromeVersion = browser.version();
const results = [];
const measurements = {};
const shots = [];
const check = async (name, fn) => {
  try {
    await fn();
    results.push(['✔', name]);
  } catch (err) {
    results.push(['✘', name, err.message.split('\n')[0]]);
  }
};
const shot = async (page, name, opts = {}) => {
  await page.screenshot({ path: path.join(OUT, name), ...opts });
  shots.push(name);
};

// 每个页面关掉 HTTP 缓存：本机原版声音只在内存里播放，不落进浏览器缓存。
async function newPage(ctx, errors) {
  const page = await ctx.newPage();
  const cdp = await ctx.newCDPSession(page);
  await cdp.send('Network.enable');
  await cdp.send('Network.setCacheDisabled', { cacheDisabled: true });
  page.on('pageerror', (e) => errors.push(e.message));
  return page;
}

// 测试侧的音频探针：给页面里的视频各接一个 AnalyserNode（fftSize 2048 看频谱，256 看切换瞬间），再接到输出。
// createMediaElementSource 之后元素的 muted / volume 仍作用在送进图里的信号上（已用探针实测 0 / 0.088 / 0.022 线性）。
const installProbe = (page, selector = '.screen video') => page.evaluate(async (sel) => {
  const P = window.__probe ?? (window.__probe = { ctx: new AudioContext(), nodes: new Map() });
  await P.ctx.resume();
  for (const v of document.querySelectorAll(sel)) {
    if (P.nodes.has(v)) continue;
    const src = P.ctx.createMediaElementSource(v);
    const big = P.ctx.createAnalyser();
    big.fftSize = 2048;
    big.smoothingTimeConstant = 0;
    const small = P.ctx.createAnalyser();
    small.fftSize = 256;
    src.connect(big);
    src.connect(small);
    big.connect(P.ctx.destination);
    P.nodes.set(v, { big, small });
  }
  window.__rms = (an) => {
    const td = new Float32Array(an.fftSize);
    an.getFloatTimeDomainData(td);
    let s = 0;
    for (const x of td) s += x * x;
    return Math.sqrt(s / td.length);
  };
  return { state: P.ctx.state, sampleRate: P.ctx.sampleRate };
}, selector);

// 在 ms 毫秒内取 n 次快照；每路给出 RMS 最大/最小、440/880 Hz 附近的最高 dB、主峰频率，以及元素自身的 muted / volume。
const measure = (page, { ms = 360, n = 6, selector = '.screen video' } = {}) => page.evaluate(async ({ ms, n, sel }) => {
  const P = window.__probe;
  const vids = [...document.querySelectorAll(sel)];
  const acc = vids.map(() => ({ rmsMax: 0, rmsMin: Infinity, db440: -200, db880: -200, peakHz: 0, peakDb: -200 }));
  for (let i = 0; i < n; i++) {
    await new Promise((r) => setTimeout(r, ms / n));
    vids.forEach((v, k) => {
      const node = P.nodes.get(v);
      if (!node) return;
      const an = node.big;
      const rms = window.__rms(an);
      const fd = new Float32Array(an.frequencyBinCount);
      an.getFloatFrequencyData(fd);
      const hz = P.ctx.sampleRate / an.fftSize;
      const near = (f) => { const b = Math.round(f / hz); let m = -200; for (let j = b - 2; j <= b + 2; j++) m = Math.max(m, fd[j]); return m; };
      let peak = 1;
      for (let j = 2; j < fd.length; j++) if (fd[j] > fd[peak]) peak = j;
      const a = acc[k];
      a.rmsMax = Math.max(a.rmsMax, rms);
      a.rmsMin = Math.min(a.rmsMin, rms);
      a.db440 = Math.max(a.db440, near(440));
      a.db880 = Math.max(a.db880, near(880));
      if (fd[peak] > a.peakDb) { a.peakDb = Math.max(-200, fd[peak]); a.peakHz = Math.round(peak * hz); }
    });
  }
  return vids.map((v, k) => ({ ...acc[k], rmsMin: Number.isFinite(acc[k].rmsMin) ? acc[k].rmsMin : 0, muted: v.muted, volume: v.volume, paused: v.paused, t: v.currentTime }));
}, { ms, n, sel: selector });

const g = (page) => page.evaluate(() => {
  const x = window.__gallery;
  return { t: x.time, playing: x.playing, total: x.total, cts: x.videos.map((v) => v.currentTime), muted: x.videos.map((v) => v.muted), vols: x.videos.map((v) => v.volume), durs: x.videos.map((v) => v.duration) };
});
const statusText = (page) => page.locator('.snd-status').textContent();
const SILENT = 1e-4;
const LOUD = 0.01;
// 文本节点恰好是 "null" 的地方（原生 append(null) 的后果）。
const literalNulls = (page) => page.evaluate(() => {
  const w = document.createTreeWalker(document.getElementById('view'), NodeFilter.SHOW_TEXT);
  let n = 0;
  while (w.nextNode()) if (/^\s*(null|undefined)\s*$/.test(w.currentNode.textContent)) n++;
  return n;
});
const noOverflow = async (page) => {
  const over = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  assert.ok(over <= 0, `横向溢出 ${over}px`);
};

try {
  // ================= 桌面 =================
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
  const errors = [];
  const page = await newPage(ctx, errors);
  await page.goto(server.url);
  await page.waitForSelector('.card');
  await page.mouse.click(5, 5); // 用户激活：只为让测试里的 AudioContext 能启动

  await check('API：合成夹具的音轨被识别，无声旧作品没有声音信号', async () => {
    const entries = await page.evaluate(async () => (await (await fetch('api/library')).json()).entries);
    const by = (id) => entries.find((x) => x.id === id);
    assert.ok(by('tone-a').audio.soundFiles.some((f) => f.name === 'preview' && f.kind === 'video'), JSON.stringify(by('tone-a').audio.soundFiles));
    assert.equal(by('silent-c').audio.present, false);
    assert.equal(by('tone-a').audio.state, 'unverified');
  });

  // ---- 无声旧作品 ----
  await page.goto(detailUrl(K.silent));
  await page.waitForFunction(() => window.__gallery?.videos[0].readyState >= 2);
  await check('无声旧作品：不出试听按钮，只提示没有音轨；播放器下没有字面 null', async () => {
    assert.equal(await page.locator('.snd-btn').count(), 0);
    assert.match(await statusText(page), /没有音轨/);
    assert.equal(await literalNulls(page), 0);
    assert.equal(await page.locator('.audio-notice').count(), 0);
  });

  // ---- 单版详情：默认静音、开声、音量、M、Enter ----
  await page.goto(detailUrl(K.a));
  await page.waitForFunction(() => window.__gallery?.videos[0].readyState >= 2);
  await installProbe(page);
  await check('详情：进入时静音，按播放后仍静音（实际输出 RMS 为 0）', async () => {
    assert.equal(await literalNulls(page), 0);
    assert.match(await page.locator('.snd-btn').textContent(), /开启声音/);
    assert.match(await statusText(page), /静音中/);
    await page.click('.tbtn-play');
    await page.waitForTimeout(400);
    const [m] = await measure(page);
    measurements.detailMutedPlay = m;
    assert.equal(m.muted, true);
    assert.equal(m.paused, false);
    assert.ok(m.rmsMax < SILENT, `静音时 RMS ${m.rmsMax}`);
  });
  await check('详情：点“开启声音”后输出 440 Hz，状态与按钮文字同步', async () => {
    const t0 = (await g(page)).t;
    await page.click('.snd-btn');
    const [m] = await measure(page);
    measurements.detailOn = m;
    assert.equal(m.muted, false);
    assert.ok(m.rmsMax > LOUD, `开声 RMS ${m.rmsMax}`);
    assert.ok(Math.abs(m.peakHz - 440) < 30, `主峰 ${m.peakHz} Hz`);
    assert.match(await page.locator('.snd-btn').textContent(), /关闭声音/);
    assert.match(await statusText(page), /声音已开/);
    const s = await g(page);
    assert.ok(s.playing && s.t > t0, '开声不应打断播放或重置时间');
  });
  await check('详情：音量滑块 100% → 25%，实际输出幅度约为 1/4；不改系统音量，只改元素音量', async () => {
    await page.locator('.snd-vol').fill('100');
    const [hi] = await measure(page);
    await page.locator('.snd-vol').fill('25');
    const [lo] = await measure(page);
    measurements.volume = { hi, lo, ratio: lo.rmsMin / hi.rmsMin };
    assert.equal(hi.volume, 1);
    assert.equal(lo.volume, 0.25);
    const ratio = lo.rmsMin / hi.rmsMin;
    assert.ok(Math.abs(ratio - 0.25) < 0.04, `幅度比 ${ratio}`);
    assert.equal(await page.locator('.snd-vol').getAttribute('aria-valuetext'), '音量 25%');
    assert.match(await page.locator('.snd-val').textContent(), /25%/);
  });
  await check('详情：调完音量（焦点仍在滑块上）直接按 M 静音、再按恢复；Tab 聚焦按钮后回车也能切换', async () => {
    assert.equal(await page.evaluate(() => document.activeElement?.className), 'snd-vol');
    await page.keyboard.press('m');
    let [m] = await measure(page);
    assert.ok(m.muted && m.rmsMax < SILENT, `M 后 RMS ${m.rmsMax}`);
    await page.keyboard.press('m');
    [m] = await measure(page);
    assert.ok(!m.muted && m.rmsMax > LOUD * 0.25);
    await page.locator('.snd-btn').focus();
    await page.keyboard.press('Enter');
    [m] = await measure(page);
    assert.ok(m.muted && m.rmsMax < SILENT);
    await page.keyboard.press('Enter');
    [m] = await measure(page);
    assert.ok(!m.muted);
  });
  await check('详情：用鼠标拖动音量滑块并在滑块外松手后，空格仍控制播放（焦点还给走带）', async () => {
    const box = await page.locator('.snd-vol').boundingBox();
    const y = box.y + box.height / 2;
    await page.mouse.move(box.x + box.width * 0.3, y);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width * 0.8, y, { steps: 6 });
    await page.mouse.move(box.x + box.width * 0.8, y + 60, { steps: 2 });
    await page.mouse.up();
    const focus = await page.evaluate(() => document.activeElement?.className ?? '');
    const vol = (await g(page)).vols[0];
    const before = (await g(page)).playing;
    await page.keyboard.press(' ');
    const after = (await g(page)).playing;
    measurements.sliderDrag = { focus, vol, before, after };
    assert.notEqual(focus, 'snd-vol', '拖完后焦点仍在滑块上');
    assert.ok(vol > 0.6 && vol < 0.95, `拖动后音量 ${vol}`);
    assert.notEqual(after, before, '空格没有切换播放');
    if (!after) await page.click('.tbtn-play');
  });
  await page.locator('.snd-vol').fill('80');
  await page.evaluate(() => window.__gallery.seek(2.0));
  await page.waitForTimeout(300);
  await shot(page, 'listen-detail-desktop.png');
  await check('详情：切到后台时暂停，声音停止', async () => {
    await page.evaluate(() => {
      Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'hidden' });
      document.dispatchEvent(new Event('visibilitychange'));
    });
    const s = await g(page);
    const [m] = await measure(page);
    await page.evaluate(() => { delete document.visibilityState; });
    assert.equal(s.playing, false);
    assert.ok(m.paused && m.rmsMax < SILENT, `后台 RMS ${m.rmsMax}`);
    await page.click('.tbtn-play');
  });
  await check('详情：离开页面后旧视频暂停、释放、静音，不再出声', async () => {
    await page.evaluate(() => { window.__old = [...document.querySelectorAll('.screen video')]; });
    await page.click('.crumbs .back');
    await page.waitForSelector('.card');
    const old = await page.evaluate(async () => {
      await new Promise((r) => setTimeout(r, 300));
      return window.__old.map((v) => ({ paused: v.paused, src: v.getAttribute('src'), muted: v.muted, rms: window.__rms(window.__probe.nodes.get(v).big) }));
    });
    measurements.leftDetail = old;
    assert.deepEqual(old.map((o) => [o.paused, o.src, o.muted]), [[true, null, true]]);
    assert.ok(old[0].rms < SILENT);
  });
  await check('作品库：开过声音之后，悬停预览仍静音（实际输出为 0）', async () => {
    await page.locator('.card', { hasText: 'A · 440Hz' }).locator('.card-media').hover();
    await page.waitForSelector('.card-media.is-playing', { timeout: 5000 });
    await installProbe(page, '.hover-vid');
    const [m] = await measure(page, { selector: '.hover-vid' });
    measurements.hover = m;
    assert.equal(m.muted, true);
    assert.equal(m.paused, false);
    assert.ok(m.rmsMax < SILENT, `悬停 RMS ${m.rmsMax}`);
    await page.mouse.move(5, 5);
  });
  await check('再次进入详情：仍从静音开始，但记住了音量', async () => {
    await page.goto(detailUrl(K.a));
    await page.waitForFunction(() => window.__gallery?.videos[0].readyState >= 2);
    const s = await g(page);
    assert.deepEqual(s.muted, [true]);
    assert.equal(s.vols[0], 0.8);
    assert.match(await page.locator('.snd-btn').textContent(), /开启声音/);
  });
  await check('来源存疑的夹具：保留“只在本机试听”的提示，下载规则不变（403）', async () => {
    assert.match(await page.locator('.audio-notice').textContent(), /只在本机试听/);
    const st = await page.evaluate(async (k) => (await fetch(`media/${encodeURIComponent(k)}/preview?download=1`, { method: 'HEAD' })).status, K.a);
    assert.equal(st, 403);
    assert.match(await page.locator('.files').textContent(), /仅本机试听/);
  });

  // ---- 加载失败 ----
  await page.goto(detailUrl(K.broken));
  await check('加载失败：试听按钮禁用，说明视频加载失败', async () => {
    await page.waitForSelector('.screen-error .screen-msg', { timeout: 5000 });
    assert.ok(await page.locator('.snd-btn').isDisabled());
    assert.match(await statusText(page), /加载失败/);
    assert.equal(await literalNulls(page), 0);
  });

  // ---- 双版比稿 ----
  await page.goto(compareUrl(K.a, K.b));
  await page.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
  await installProbe(page);
  const pickBtn = (label) => page.locator('.snd-pick', { hasText: label });
  await check('比稿：进入时“静音”选中，播放后两路都没有输出', async () => {
    assert.equal(await pickBtn('静音').getAttribute('aria-pressed'), 'true');
    await page.evaluate(() => window.__gallery.seek(0.3));
    await page.click('.tbtn-play');
    await page.waitForTimeout(300);
    const m = await measure(page);
    measurements.compareMuted = m;
    assert.ok(m.every((x) => x.muted && x.rmsMax < SILENT), JSON.stringify(m.map((x) => x.rmsMax)));
  });
  await check('比稿：试听 A 只出 440 Hz，试听 B 只出 880 Hz；任何一帧最多一路未静音；切换不暂停、不跳转、不重置时钟', async () => {
    // 页面内逐帧监视：未静音元素个数、两路短窗口 RMS、时钟，以及两路的 seeking / pause / emptied 事件。
    await page.evaluate(() => {
      const vids = window.__gallery.videos;
      const W = (window.__watch = { frames: [], events: { seeking: 0, pause: 0, emptied: 0 }, stop: false });
      const count = (ev) => () => { W.events[ev]++; };
      W.off = vids.flatMap((v) => ['seeking', 'pause', 'emptied'].map((ev) => { const f = count(ev); v.addEventListener(ev, f); return () => v.removeEventListener(ev, f); }));
      const f = () => {
        W.frames.push({ at: performance.now(), t: window.__gallery.time, unmuted: vids.filter((v) => !v.muted).length, rms: vids.map((v) => window.__rms(window.__probe.nodes.get(v).small)) });
        if (!W.stop) requestAnimationFrame(f);
      };
      requestAnimationFrame(f);
    });
    const t0 = (await g(page)).t;
    await pickBtn('A').click();
    const a = await measure(page);
    await pickBtn('B').click();
    const b = await measure(page);
    await pickBtn('A').click();
    await page.waitForTimeout(250);
    const w = await page.evaluate(() => { const W = window.__watch; W.stop = true; W.off.forEach((f) => f()); return { frames: W.frames, events: W.events }; });
    const s = await g(page);
    measurements.compareSwitch = { a, b, events: w.events, frames: w.frames.length };
    assert.ok(!a[0].muted && a[1].muted && a[0].rmsMax > LOUD && a[1].rmsMax < SILENT, `A: ${JSON.stringify(a.map((x) => [x.muted, x.rmsMax]))}`);
    assert.ok(Math.abs(a[0].peakHz - 440) < 30 && a[0].db440 - a[0].db880 > 30, `A 频谱 ${a[0].peakHz} Hz`);
    assert.ok(b[0].muted && !b[1].muted && b[1].rmsMax > LOUD && b[0].rmsMax < SILENT, `B: ${JSON.stringify(b.map((x) => [x.muted, x.rmsMax]))}`);
    assert.ok(Math.abs(b[1].peakHz - 880) < 30 && b[1].db880 - b[1].db440 > 30, `B 频谱 ${b[1].peakHz} Hz`);
    assert.equal(Math.max(...w.frames.map((x) => x.unmuted)), 1, '某一帧两路同时未静音');
    const both = w.frames.filter((x) => x.rms[0] > 1e-3 && x.rms[1] > 1e-3).length;
    measurements.compareSwitch.bothAudibleFrames = both;
    assert.ok(both <= 1, `两路同时有输出的帧数 ${both}`);
    assert.deepEqual(w.events, { seeking: 0, pause: 0, emptied: 0 });
    const back = w.frames.filter((x, i) => i && x.t < w.frames[i - 1].t - 1e-3 && x.t > 0.2).length;
    assert.equal(back, 0, '时钟倒退');
    assert.ok(s.playing && s.t > t0 + 0.5, `t ${t0} → ${s.t}`);
    assert.ok(await page.locator('.cmp-side .screen').first().evaluate((n) => n.classList.contains('is-audible')));
  });
  await check('比稿：音量两路共用，切换后仍按同一音量', async () => {
    await page.locator('.snd-vol').fill('50');
    const s = await g(page);
    assert.deepEqual(s.vols, [0.5, 0.5]);
  });
  await page.evaluate(() => window.__gallery.seek(1.5));
  await page.waitForTimeout(350);
  await shot(page, 'listen-compare-desktop.png');

  // 同步只在不装探针的页面上量（探针会让元素音频改走 AudioContext），指标用 rVFC：同一个显示时刻两路实际显示的帧。
  const sp = await newPage(ctx, errors);
  await sp.goto(compareUrl(K.a, K.b));
  await sp.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
  await sp.mouse.click(5, 5);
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
  const spick = (label) => sp.locator('.snd-pick', { hasText: label });
  await check('比稿同步：播放中在静音 / A / B 之间切换（重复 4 轮），两路显示的帧差不超过 1 帧，且切换不触发跳转、暂停', async () => {
    await sp.evaluate(() => {
      const W = (window.__ev = { seeking: 0, pause: 0, emptied: 0 });
      for (const v of window.__gallery.videos) for (const ev of Object.keys(W)) v.addEventListener(ev, () => { W[ev]++; });
    });
    const rounds = [];
    const events = [];
    const pausedDiffs = [];
    for (let r = 0; r < 4; r++) {
      await sp.evaluate(() => window.__gallery.seek(0.2));
      await sp.waitForTimeout(200);
      await sp.evaluate(() => { for (const k of Object.keys(window.__ev)) window.__ev[k] = 0; });
      await sp.click('.tbtn-play');
      await sp.waitForTimeout(250);
      const w = { muted: await frameDiffs(500) };
      await spick('A').click();
      w.A = await frameDiffs(600);
      await spick('B').click();
      w.B = await frameDiffs(600);
      await spick('静音').click();
      w.mutedAgain = await frameDiffs(500);
      events.push(await sp.evaluate(() => ({ ...window.__ev })));
      const s = await g(sp);
      assert.ok(s.playing && s.t > 2, `t=${s.t}`);
      await sp.click('.tbtn-play');
      await sp.waitForTimeout(80);
      const paused = await g(sp);
      pausedDiffs.push(Math.abs(paused.cts[0] - paused.cts[1]));
      rounds.push(Object.fromEntries(Object.entries(w).map(([k, d]) => [k, d.length > 10 ? Math.max(...d) : null])));
    }
    measurements.syncSwitch = { maxFrameDiffPerRound: rounds, events, pausedDiffMax: Math.max(...pausedDiffs) };
    for (const e of events) assert.deepEqual(e, { seeking: 0, pause: 0, emptied: 0 });
    assert.ok(Math.max(...pausedDiffs) < 0.5 / 30, `暂停后差 ${Math.max(...pausedDiffs)}`);
    for (const w of rounds) for (const [k, d] of Object.entries(w)) assert.ok(d != null && d <= 1, `${k} 显示帧差 ${d}（各轮 ${JSON.stringify(rounds)}）`);
  });
  await check('比稿同步：带声起播（A、B 各 8 次）显示帧差不超过 1 帧；暂停后对齐到半帧以内', async () => {
    const dist = { A: [], B: [] };
    const pausedDiffs = [];
    for (const side of ['A', 'B']) {
      for (let i = 0; i < 8; i++) {
        await sp.evaluate(() => window.__gallery.seek(0.3));
        await spick(side).click();
        await sp.click('.tbtn-play');
        await sp.waitForTimeout(500);
        const d = await frameDiffs(450);
        dist[side].push(d.length ? Math.max(...d) : null);
        await sp.click('.tbtn-play');
        await sp.waitForTimeout(80);
        const p = await g(sp);
        pausedDiffs.push(Math.abs(p.cts[0] - p.cts[1]));
        await spick('静音').click();
      }
    }
    measurements.audibleStart = { maxFrameDiffPerRun: dist, pausedDiffMax: Math.max(...pausedDiffs) };
    for (const side of ['A', 'B']) {
      assert.ok(dist[side].every((x) => x != null), `${side} 有一次没量到帧`);
      assert.ok(Math.max(...dist[side]) <= 1, `${side} 显示帧差 ${dist[side]}`);
    }
    assert.ok(Math.max(...pausedDiffs) < 0.5 / 30, `暂停后差 ${Math.max(...pausedDiffs)}`);
  });
  await sp.close();
  await check('比稿：正在听的短版 B 播完后停在末帧、不再出声，提示可切到 A；不自动换源', async () => {
    await page.click('.tbtn-play'); // 暂停
    await pickBtn('B').click();
    await page.evaluate(() => window.__gallery.seek(3.3));
    await page.click('.tbtn-play');
    await page.waitForFunction(() => window.__gallery.time > 4.35, null, { timeout: 4000 });
    const m = await measure(page, { ms: 240, n: 4 });
    measurements.shortEnded = m;
    assert.ok(m[1].paused && !m[1].muted && m[1].rmsMax < SILENT, `B ${JSON.stringify(m[1])}`);
    assert.ok(m[0].muted && !m[0].paused && m[0].rmsMax < SILENT);
    assert.match(await statusText(page), /B 已播完/);
    await pickBtn('A').click();
    const a = await measure(page, { ms: 240, n: 4 });
    assert.ok(a[0].rmsMax > LOUD && Math.abs(a[0].peakHz - 440) < 30, `A ${a[0].rmsMax}`);
    assert.ok((await g(page)).t > 4.35);
    await page.click('.tbtn-play');
  });
  await check('比稿：切换并排/划像会重建播放器，重建后回到静音', async () => {
    await page.locator('.modes .rate', { hasText: '划像' }).click();
    await page.waitForSelector('.wipe');
    const s = await g(page);
    assert.deepEqual(s.muted, [true, true]);
    assert.equal(await pickBtn('静音').getAttribute('aria-pressed'), 'true');
    await page.locator('.modes .rate', { hasText: '并排' }).click();
    await page.waitForSelector('.cmp-side');
  });
  await check('比稿：离开时两路都暂停、释放、静音', async () => {
    await page.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
    await pickBtn('B').click();
    await page.click('.tbtn-play');
    await page.evaluate(() => { window.__old = [...document.querySelectorAll('.screen video')]; });
    await page.keyboard.press('Escape');
    await page.waitForSelector('.card');
    const old = await page.evaluate(() => window.__old.map((v) => [v.paused, v.getAttribute('src'), v.muted]));
    assert.deepEqual(old, [[true, null, true], [true, null, true]]);
  });
  await check('比稿：一版加载失败时它的试听项禁用，另一版照常', async () => {
    await page.goto(compareUrl(K.a, K.broken));
    await page.waitForSelector('.screen-error .screen-msg', { timeout: 5000 });
    assert.ok(await pickBtn('B').isDisabled());
    assert.ok(!(await pickBtn('A').isDisabled()));
    assert.match(await statusText(page), /B 视频加载失败/);
  });
  await check('比稿：一版是无声旧作品时只能试听另一版', async () => {
    await page.goto(compareUrl(K.silent, K.b));
    await page.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
    assert.ok(await pickBtn('A').isDisabled());
    assert.match(await statusText(page), /A 没有音轨/);
    await page.locator('body').press('m');
    assert.deepEqual((await g(page)).muted, [true, false]);
    await page.locator('body').press('m');
    assert.deepEqual((await g(page)).muted, [true, true]);
  });

  // ---- 真实作品（原地只读） ----
  if (haveOriginal) {
    await page.goto(detailUrl(K.ensemble));
    await page.waitForFunction(() => window.__gallery?.videos[0].readyState >= 2);
    await installProbe(page);
    await check('原创作品 layers-ensemble：标“原创声音”，默认静音，开声后有实际输出，下载规则不变（200）', async () => {
      assert.match(await page.locator('.info-head .card-tags').textContent(), /原创声音/);
      assert.equal(await literalNulls(page), 0);
      await page.click('.tbtn-play');
      const muted = await measure(page, { ms: 600, n: 6 });
      assert.ok(muted[0].muted && muted[0].rmsMax < SILENT);
      await page.click('.snd-btn');
      const on = await measure(page, { ms: 2400, n: 24 });
      measurements.original = { muted: muted[0], on: on[0] };
      assert.ok(!on[0].muted && on[0].rmsMax > 1e-3, `原创 RMS ${on[0].rmsMax}`);
      const st = await page.evaluate(async (k) => (await fetch(`media/${encodeURIComponent(k)}/preview?download=1`, { method: 'HEAD' })).status, K.ensemble);
      assert.equal(st, 200);
      await page.click('.tbtn-play');
    });
    const ticks = await page.locator('.key').count();
    if (ticks) await page.locator('.key').nth(Math.min(4, ticks - 1)).click();
    await page.waitForTimeout(400);
    await shot(page, 'real-original-detail.png');
    await shot(page, 'real-original-detail-full.png', { fullPage: true });
    await page.goto(compareUrl(K.ensemble, K.star));
    await page.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
    await installProbe(page);
    await check('原创双版比稿：试听 B 时只有 B 有输出', async () => {
      await page.click('.tbtn-play');
      await pickBtn('B').click();
      const m = await measure(page, { ms: 2000, n: 20 });
      measurements.originalCompare = m;
      assert.ok(m[0].muted && m[0].rmsMax < SILENT && !m[1].muted && m[1].rmsMax > 1e-3, JSON.stringify(m.map((x) => [x.muted, x.rmsMax])));
      await page.click('.tbtn-play');
    });
    await page.evaluate(() => window.__gallery.seek(window.__gallery.total * 0.6));
    await page.waitForTimeout(400);
    await shot(page, 'real-original-compare.png', { fullPage: true });
  } else {
    results.push(['✘', `缺少原创作品目录 ${path.relative(STUDIO, ORIGINAL)}`]);
  }
  if (haveVanilla) {
    await page.goto(detailUrl(K.ring));
    await page.waitForFunction(() => window.__gallery?.videos[0].readyState >= 2);
    await installProbe(page);
    await check('本机原版 minimal-ring：保留本机试听提示与限制，可主动试听，下载仍 403', async () => {
      assert.match(await page.locator('.info-head .card-tags').textContent(), /本机试听/);
      assert.match(await page.locator('.audio-notice').textContent(), /只能在本机试听；不可公开、分享/);
      assert.equal(await literalNulls(page), 0);
      assert.deepEqual((await g(page)).muted, [true]);
      await page.click('.tbtn-play');
      await page.click('.snd-btn');
      const m = await measure(page, { ms: 1500, n: 15 });
      measurements.localOnly = m[0];
      assert.ok(!m[0].muted && m[0].rmsMax > 1e-4, `本机原版 RMS ${m[0].rmsMax}`);
      await page.click('.tbtn-play');
      for (const name of ['preview', 'audio']) {
        const st = await page.evaluate(async ([k, n]) => (await fetch(`media/${encodeURIComponent(k)}/${n}?download=1`, { method: 'HEAD' })).status, [K.ring, name]);
        assert.equal(st, 403, `${name} 下载应为 403`);
      }
      assert.match(await page.locator('.files').textContent(), /仅本机试听/);
    });
    await page.evaluate(() => window.__gallery.seek(1.5));
    await page.waitForTimeout(300);
    await shot(page, 'real-local-only-detail.png');
  } else {
    results.push(['✘', `缺少本机原版样例目录 ${path.relative(STUDIO, VANILLA)}`]);
  }
  await check('有声播放被浏览器拦下时退回静音并提示（新页面、无真实点击；拦不下时如实记录）', async () => {
    const fresh = await newPage(ctx, errors);
    await fresh.goto(detailUrl(K.a));
    await fresh.waitForFunction(() => window.__gallery?.videos[0].readyState >= 2);
    const r = await fresh.evaluate(async () => {
      document.querySelector('.snd-btn').click(); // 脚本点击，不算用户激活
      window.__gallery.play();
      await new Promise((res) => setTimeout(res, 700));
      const v = window.__gallery.videos[0];
      return { activation: navigator.userActivation?.hasBeenActive ?? null, muted: v.muted, paused: v.paused, status: document.querySelector('.snd-status').textContent };
    });
    measurements.playBlocked = { ...r, triggered: /拦下/.test(r.status) };
    if (/拦下/.test(r.status)) assert.ok(r.muted && !r.paused, JSON.stringify(r));
    else assert.ok(r.muted ? /静音中/.test(r.status) : /声音已开/.test(r.status), `未被拦，但状态说明与实际不符 ${JSON.stringify(r)}`);
    await fresh.close();
  });
  await check('桌面：没有页面脚本错误', async () => assert.deepEqual(errors, []));
  await ctx.close();

  // ================= 手机 =================
  const m = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true });
  const merr = [];
  const mp = await newPage(m, merr);
  await mp.goto(detailUrl(K.a));
  await mp.waitForFunction(() => window.__gallery?.videos[0].readyState >= 2);
  await check('手机详情：无横向溢出，触控开声与播放，按钮不小于 40px', async () => {
    await noOverflow(mp);
    await mp.tap('.tbtn-play');
    await mp.tap('.snd-btn');
    await mp.waitForTimeout(300);
    const s = await g(mp);
    assert.deepEqual(s.muted, [false]);
    assert.ok(s.playing);
    const box = await mp.locator('.snd-btn').boundingBox();
    assert.ok(box.height >= 40, `按钮高 ${box.height}`);
    await mp.tap('.tbtn-play');
  });
  await mp.evaluate(() => window.__gallery.seek(2));
  await mp.waitForTimeout(300);
  await shot(mp, 'listen-mobile-detail.png');
  await mp.goto(compareUrl(K.a, K.b));
  await mp.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
  await check('手机比稿：无横向溢出，试听按钮在吸底走带里，可触控切换', async () => {
    await noOverflow(mp);
    await mp.tap('.snd-pick:has-text("B")');
    assert.deepEqual((await g(mp)).muted, [true, false]);
    const tb = await mp.locator('.transport').boundingBox();
    const sb = await mp.locator('.tsound').boundingBox();
    assert.ok(sb.y >= tb.y && sb.y + sb.height <= tb.y + tb.height + 1, '试听控件不在走带里');
  });
  await mp.evaluate(() => window.__gallery.seek(2.5));
  await mp.waitForTimeout(300);
  await shot(mp, 'listen-mobile-compare.png');
  if (haveOriginal) {
    await mp.goto(detailUrl(K.ensemble));
    await mp.waitForFunction(() => window.__gallery?.videos[0].readyState >= 2);
    await check('手机原创详情：无横向溢出，没有字面 null', async () => {
      await noOverflow(mp);
      assert.equal(await literalNulls(mp), 0);
    });
    await mp.evaluate(() => window.__gallery.seek(window.__gallery.total * 0.6));
    await mp.waitForTimeout(300);
    await shot(mp, 'real-original-mobile-detail.png');
    await shot(mp, 'real-original-mobile-detail-full.png', { fullPage: true });
    await mp.goto(compareUrl(K.ensemble, K.star));
    await mp.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
    await check('手机原创比稿：无横向溢出，试听 A 后只有 A 未静音', async () => {
      await noOverflow(mp);
      await mp.tap('.snd-pick:has-text("A")');
      assert.deepEqual((await g(mp)).muted, [false, true]);
    });
    await mp.evaluate(() => window.__gallery.seek(window.__gallery.total * 0.6));
    await mp.waitForTimeout(400);
    await shot(mp, 'real-original-mobile-compare.png');
  }
  await check('手机：没有页面脚本错误', async () => assert.deepEqual(merr, []));
  await m.close();

  // ================= 音量只读的设备（模拟 iOS：volume 写不进去） =================
  const ios = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true });
  await ios.addInitScript(() => {
    Object.defineProperty(HTMLMediaElement.prototype, 'volume', { configurable: true, get() { return 1; }, set() {} });
  });
  const ierr = [];
  const ip = await newPage(ios, ierr);
  await ip.goto(detailUrl(K.a));
  await ip.waitForSelector('.tsound');
  await check('音量只读的设备：隐藏音量滑块，提示用设备音量键；静音开关照常', async () => {
    assert.ok(!(await ip.locator('.snd-vol').isVisible()));
    assert.ok(await ip.locator('.snd-fixed').isVisible());
    await ip.tap('.snd-btn');
    assert.deepEqual((await g(ip)).muted, [false]);
    await noOverflow(ip);
  });
  await shot(ip, 'listen-mobile-fixed-volume.png');
  await check('音量只读的设备：没有页面脚本错误', async () => assert.deepEqual(ierr, []));
  await ios.close();
} finally {
  await browser.close();
  server.child.kill();
}

const passed = results.filter((r) => r[0] === '✔').length;
const summary = {
  finishedAt: new Date().toISOString(),
  chrome: chromeVersion,
  roots: roots.map((r) => (r.startsWith(OUT) ? `<out>/${path.relative(OUT, r)}` : path.relative(STUDIO, r))),
  fixtures: { 'tone-a': '440 Hz 正弦 6 秒（AAC）', 'tone-b': '880 Hz 正弦 4 秒（AAC）', 'silent-c': '无音轨 4 秒', 'broken-d': '视频损坏 + 1 秒 WAV' },
  results: results.map(([ok, name, why]) => ({ ok: ok === '✔', name, why: why ?? null })),
  measurements,
  screenshots: shots,
  passed,
  total: results.length,
};
fs.writeFileSync(path.join(OUT, 'summary.json'), `${JSON.stringify(summary, null, 2)}\n`);
for (const r of results) console.log(r.join('  '));
console.log(`\n输出目录：${OUT}`);
console.log(passed === results.length ? `全部 ${results.length} 项通过` : `${results.length - passed} 项失败`);
process.exit(passed === results.length ? 0 : 1);
