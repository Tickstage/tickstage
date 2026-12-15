#!/usr/bin/env node
// 浏览器端到端自测：生成夹具 → 启动查看器 → 用 Playwright Chromium跑交互、视频同步和手机布局，并截图。
// 用法：node studio/web/test/e2e.mjs [截图目录] [--real <真实渲染目录>]
// 需要 ffmpeg、zip、playwright-core 及配套 Chromium（在 web 下执行 npm ci 和 npx playwright-core install chromium）。--real 只读地对真实目录额外截图（real-*.png）。
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const argv = process.argv.slice(2);
const realIdx = argv.indexOf('--real');
const realDir = realIdx >= 0 ? path.resolve(argv[realIdx + 1]) : null;
if (realIdx >= 0) argv.splice(realIdx, 2);
const shots = path.resolve(argv[0] ?? path.join(here, 'evidence'));
fs.mkdirSync(shots, { recursive: true });

// 优先用 package-lock 锁定的本地 playwright-core；只有本地没装时才回退到全局安装（只读查找，不安装）。
async function loadPlaywright() {
  for (const name of ['playwright-core', 'playwright']) {
    try {
      return await import(name);
    } catch {}
  }
  // npm run --prefix 会把 npm_config_prefix 传给子进程，使 npm root -g 指向 studio/web/lib/node_modules，查全局前先去掉。
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^npm_config_(global_)?prefix$/i.test(k)));
  let globalRoot = null;
  try {
    globalRoot = execFileSync('npm', ['root', '-g'], { encoding: 'utf8', env }).trim();
  } catch {}
  for (const p of ['playwright-core', 'playwright', '@playwright/cli/node_modules/playwright-core', '@playwright/cli/node_modules/playwright']) {
    const dir = globalRoot && path.join(globalRoot, p);
    if (dir && fs.existsSync(dir)) return createRequire(path.join(dir, 'package.json'))(dir);
  }
  throw new Error('找不到 playwright-core。请在 studio/web 目录执行 npm ci（按 package-lock.json 安装 devDependency）后重试。');
}
const { chromium } = await loadPlaywright();

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'gallery-e2e-'));
const lib = path.join(tmp, 'renders');
execFileSync(process.execPath, [path.join(here, 'make-fixtures.mjs'), lib], { stdio: 'inherit' });
// 第二个根目录：一个视频损坏的作品，用来测试多目录和视频错误提示。
const bad = path.join(tmp, 'other', 'corrupt-video');
fs.mkdirSync(bad, { recursive: true });
fs.writeFileSync(path.join(bad, 'preview.mp4'), 'not really a video');
fs.writeFileSync(path.join(bad, 'report.json'), JSON.stringify({ version: 1, id: 'corrupt-video', title: '损坏视频', seed: 1, fps: 30, width: 1280, height: 720, durationTicks: 40, sceneSha256: null, artifacts: { preview: 'preview.mp4' }, warnings: [], status: 'preview', stats: {} }));
fs.mkdirSync(path.join(tmp, 'empty'));

function start(args) {
  const child = spawn(process.execPath, [path.join(here, '..', 'serve.mjs'), ...args, '--port', '0'], { cwd: tmp, env: { ...process.env, INIT_CWD: '' } });
  return new Promise((resolve, reject) => {
    let out = '';
    child.stderr.on('data', (c) => { out += c; });
    child.stdout.on('data', (c) => {
      out += c;
      const m = /http:\/\/127\.0\.0\.1:(\d+)\//.exec(out);
      if (m) resolve({ child, url: `http://127.0.0.1:${m[1]}/` });
    });
    child.on('exit', () => reject(new Error(out)));
  });
}

const main = await start(['renders', 'other']);
const empty = await start(['empty', 'does-not-exist']);
const browser = await chromium.launch();
const results = [];
const check = async (name, fn) => {
  try {
    await fn();
    results.push(['✔', name]);
  } catch (err) {
    results.push(['✘', name, err.message.split('\n')[0]]);
  }
};
const gallery = (page) => page.evaluate(() => {
  const g = window.__gallery;
  return { t: g.time, playing: g.playing, total: g.total, cts: g.videos.map((v) => v.currentTime), rates: g.videos.map((v) => v.playbackRate), durs: g.videos.map((v) => v.duration) };
});

try {
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1, acceptDownloads: true });
  const page = await ctx.newPage();
  const ranges = [];
  page.on('response', (r) => { if (r.url().includes('/media/') && r.status() === 206) ranges.push(r.url()); });
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));

  await page.goto(main.url);
  await page.waitForSelector('.card');

  await check('H.264 可解码（Playwright Chromium）', async () => {
    const can = await page.evaluate(() => document.createElement('video').canPlayType('video/mp4; codecs="avc1.640028"'));
    assert.ok(can, '浏览器不支持 H.264');
  });
  await check('多目录扫描：8 + 1 个版本，按作品分组', async () => {
    assert.equal(await page.locator('.card').count(), 9);
    assert.ok((await page.locator('.work-head h2').allTextContents()).includes('霜花绽放'));
  });
  await page.waitForTimeout(600);
  await page.screenshot({ path: path.join(shots, 'library-desktop.png') });
  await page.screenshot({ path: path.join(shots, 'library-desktop-full.png'), fullPage: true });

  await check('搜索：标题、警告文本', async () => {
    await page.fill('#search', '铜钟');
    await page.waitForTimeout(250);
    assert.equal(await page.locator('.card').count(), 1);
    await page.fill('#search', '截断');
    await page.waitForTimeout(250);
    assert.equal(await page.locator('.card').count(), 1);
    await page.fill('#search', 'zzz-不存在');
    await page.waitForTimeout(250);
    assert.equal(await page.locator('.empty h2').textContent(), '没有符合条件的作品');
    await page.click('.empty .btn');
    assert.equal(await page.locator('.card').count(), 9);
  });
  await check('状态筛选：有预览 / 已导出 / 实机验证通过 / 验证不符 / 渲染失败 / 报告异常', async () => {
    const count = async (label) => {
      await page.locator('.chip', { hasText: label }).click();
      return page.locator('.card').count();
    };
    assert.equal(await count('实机验证通过'), 1);
    assert.equal(await count('验证不符'), 2);
    assert.equal(await count('已导出'), 2);
    assert.equal(await count('渲染失败'), 1);
    assert.equal(await count('报告异常'), 1);
    assert.equal(await count('有预览'), 7);
    await page.locator('.chip', { hasText: '全部' }).click();
  });
  await check('作品筛选', async () => {
    await page.selectOption('select[aria-label="按作品筛选"]', '霜花绽放');
    assert.equal(await page.locator('.card').count(), 3);
    await page.selectOption('select[aria-label="按作品筛选"]', 'all');
  });
  await check('同 id 的版本用所在目录区分', async () => {
    const metas = await page.locator('.card-meta').allTextContents();
    assert.ok(metas.some((m) => m.includes('frost-bloom-s7 @ renders/archive')), metas.join('|'));
    assert.ok(metas.some((m) => m.includes('frost-bloom-s7 @ renders/frost-bloom')), metas.join('|'));
  });
  await check('悬停播放预览', async () => {
    await page.locator('.card', { hasText: '灯笼漂流' }).locator('.card-media').hover();
    await page.waitForSelector('.card-media.is-playing', { timeout: 4000 });
    assert.ok(await page.locator('.hover-vid').evaluate((v) => v.muted && v.defaultMuted), '悬停预览必须静音');
    await page.mouse.move(5, 5);
  });

  // 详情
  await page.locator('.card-title', { hasText: '铜钟风暴' }).click();
  await page.waitForSelector('.screen video');
  await page.waitForFunction(() => window.__gallery?.videos[0].readyState >= 2);
  await check('详情：过期验证证据不显示通过，并给出原因和差异', async () => {
    assert.ok(await page.locator('.tag-preview').count());
    assert.equal(await page.locator('.tag-verified').count(), 0);
    const panel = await page.locator('.panel-mismatch').textContent();
    assert.match(panel, /实机验证未通过核对/);
    assert.match(panel, /另一版场景/);
    assert.match(panel, /证据[0-9a-f]{64}当前[0-9a-f]{64}/);
    assert.match(panel, /仅场景（没有安装包）/);
    assert.match(panel, /不能证明记录真实/);
    assert.match(await page.locator('.warns').textContent(), /fog_clipped/);
  });
  await check('详情：播放器下没有字面 null；无声作品只提示没有音轨、不出试听按钮', async () => {
    const nulls = await page.evaluate(() => {
      const w = document.createTreeWalker(document.getElementById('view'), NodeFilter.SHOW_TEXT);
      let n = 0;
      while (w.nextNode()) if (/^\s*(null|undefined)\s*$/.test(w.currentNode.textContent)) n++;
      return n;
    });
    assert.equal(nulls, 0);
    assert.match(await page.locator('.tsound').textContent(), /没有音轨/);
    assert.equal(await page.locator('.snd-btn').count(), 0);
    assert.deepEqual(await page.evaluate(() => window.__gallery.videos.map((v) => v.muted)), [true]);
  });
  await check('详情：播放、暂停', async () => {
    await page.click('.tbtn-play');
    await page.waitForTimeout(900);
    let s = await gallery(page);
    assert.ok(s.playing && s.cts[0] > 0.4, `currentTime=${s.cts[0]}`);
    await page.click('.tbtn-play');
    s = await gallery(page);
    assert.equal(s.playing, false);
  });
  await check('详情：逐帧（→ 前进一帧 = 1/30 秒）', async () => {
    await page.evaluate(() => window.__gallery.seek(1.0));
    await page.locator('body').press('ArrowRight');
    const a = await gallery(page);
    await page.locator('body').press('ArrowRight');
    const b = await gallery(page);
    assert.ok(Math.abs(b.t - a.t - 1 / 30) < 1e-3, `${a.t} → ${b.t}`);
    await page.locator('body').press('ArrowLeft');
    const c = await gallery(page);
    assert.ok(Math.abs(c.t - a.t) < 1e-3);
  });
  await check('详情：拖动时间轴跳转，视频走 Range 请求', async () => {
    const box = await page.locator('.scrub').boundingBox();
    await page.mouse.click(box.x + box.width * 0.75, box.y + box.height / 2);
    await page.waitForTimeout(300);
    const s = await gallery(page);
    assert.ok(Math.abs(s.t - s.total * 0.75) < 0.1, `t=${s.t}`);
    assert.ok(Math.abs(s.cts[0] - s.t) < 0.05);
    assert.ok(ranges.length > 0, '没有看到 206 响应');
  });
  await check('详情：点击关键帧跳到对应 tick，并随播放高亮', async () => {
    const ticks = await page.evaluate(async () => (await (await fetch('api/library')).json()).entries.find((x) => x.id === 'copper-bell-storm-s3').keyframeTicks);
    assert.equal(await page.locator('.key').count(), ticks.length);
    await page.locator('.key').nth(3).click();
    await page.waitForTimeout(200);
    const s = await gallery(page);
    assert.ok(Math.abs(s.t - ticks[3] / 20) < 0.02, `t=${s.t} 期望 ${ticks[3] / 20}`);
    assert.ok(await page.locator('.key').nth(3).evaluate((n) => n.classList.contains('on')));
  });
  await check('详情：创作参数、渲染信息、展开的统计', async () => {
    const text = await page.locator('.info-col').textContent();
    assert.match(text, /创作参数/);
    assert.match(text, /video\.codec/);
    assert.match(text, /离线 GPU 预览（测试夹具）/);
  });
  await check('详情：慢放', async () => {
    await page.locator('.rate', { hasText: '0.25×' }).click();
    assert.equal((await gallery(page)).rates[0], 0.25);
  });
  await page.evaluate(() => window.__gallery.seek(1.6));
  await page.waitForTimeout(400);
  await page.screenshot({ path: path.join(shots, 'detail-desktop.png') });

  await check('详情：作品 ZIP 与安装包下载', async () => {
    await page.goto(`${main.url}#/v/${encodeURIComponent('0:frost-bloom/frost-bloom-s7-cold')}`);
    await page.waitForSelector('.downloads');
    const panel = await page.locator('.panel-verified').textContent();
    assert.match(panel, /实机验证通过/);
    assert.match(panel, /场景 \+ 安装包 dist\/frost-bloom-s7-cold-pack\.zip/);
    assert.match(panel, /Minecraft Java 版 · 原版服务器 1\.21\.4/);
    assert.match(panel, /evidence\/run\.log/);
    assert.match(panel, /项核对全部通过/);
    const [dl] = await Promise.all([page.waitForEvent('download'), page.locator('.downloads .btn', { hasText: '下载安装包' }).click()]);
    assert.equal(dl.suggestedFilename(), 'frost-bloom-s7-cold-frost-bloom-s7-cold-pack.zip');
    const [zip] = await Promise.all([page.waitForEvent('download'), page.locator('.downloads .btn', { hasText: '下载作品' }).click()]);
    const zp = path.join(tmp, 'w.zip');
    await zip.saveAs(zp);
    execFileSync('unzip', ['-tq', zp]);
  });
  await page.waitForTimeout(500);
  await page.screenshot({ path: path.join(shots, 'detail-verified.png') });

  await check('详情：同名换版本、只有视频记录、缺 passed 的证据显示具体差异', async () => {
    await page.goto(`${main.url}#/v/${encodeURIComponent('0:ember-gate-s5')}`);
    await page.waitForSelector('.panel-mismatch');
    const panel = await page.locator('.panel-mismatch').textContent();
    assert.match(panel, /passed 必须是 true，当前为 缺失/);
    assert.match(panel, /同名但内容不同.*证据 1\.0\.0，当前 1\.1\.0/);
    assert.match(panel, /视频不是验证记录/);
    assert.match(panel, /已导出是（1 个安装包）/);
    assert.equal(await page.locator('.card-tags .tag-verified').count(), 0);
    assert.ok(await page.locator('.card-tags .tag-stale').count());
  });
  await page.waitForTimeout(300);
  await page.screenshot({ path: path.join(shots, 'detail-mismatch.png'), fullPage: true });

  await check('详情：缺文件、越界路径的提示', async () => {
    await page.goto(`${main.url}#/v/${encodeURIComponent('0:lantern-drift-s2')}`);
    await page.waitForSelector('.warns');
    const w = await page.locator('.warns').textContent();
    assert.match(w, /missing-strip\.png 不存在/);
    assert.match(w, /指向作品目录之外/);
    assert.match(await page.locator('.files').textContent(), /路径越界，已拒绝/);
    assert.match(await page.locator('.downloads').textContent(), /暂无安装包/);
    assert.match(await page.locator('.strip').textContent(), /没有关键帧胶片条/);
  });
  await check('详情：渲染失败与报告异常', async () => {
    await page.goto(`${main.url}#/v/${encodeURIComponent('0:nebula-rite-s9')}`);
    await page.waitForSelector('.panel-failed');
    assert.match(await page.locator('.panel-failed').textContent(), /render 阶段失败，共 1 个错误.*GPU 设备丢失/);
    assert.match(await page.locator('.panel-failed .warns').textContent(), /gpu_lost/);
    await page.screenshot({ path: path.join(shots, 'detail-failed.png') });
    await page.goto(`${main.url}#/v/${encodeURIComponent('0:broken-report')}`);
    await page.waitForSelector('.panel-broken');
    assert.match(await page.locator('.panel-broken').textContent(), /不是合法的 JSON/);
  });
  await check('详情：视频损坏时给出中文提示', async () => {
    await page.goto(`${main.url}#/v/${encodeURIComponent('1:corrupt-video')}`);
    await page.waitForSelector('.screen-error .screen-msg', { timeout: 5000 });
    assert.match(await page.locator('.screen-msg').textContent(), /无法解码|无法播放/);
  });
  await check('详情：不存在的版本', async () => {
    await page.goto(`${main.url}#/v/nope`);
    await page.waitForSelector('.empty');
    assert.match(await page.locator('.empty h2').textContent(), /找不到/);
  });

  // 比较：通过托盘选择两版
  await page.goto(main.url);
  await page.waitForSelector('.card');
  await check('托盘选两版进入比较', async () => {
    await page.locator('.card', { hasText: 'frost-bloom-s7-cold' }).locator('.pick').click();
    await page.locator('.card', { hasText: 'copper-bell-storm-s3' }).locator('.pick').click();
    await page.waitForSelector('#tray:not([hidden])');
    assert.equal(await page.locator('.card').count(), 9, '选择后卡片被重建');
    assert.equal(await page.locator('.pick[aria-pressed="true"]').count(), 2);
    await page.waitForTimeout(400);
    await page.screenshot({ path: path.join(shots, 'library-tray.png') });
    await page.locator('#tray .btn-accent').click();
    await page.waitForSelector('.cmp-side');
  });
  await page.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
  await check('比较：时长不同的提示', async () => {
    assert.match(await page.locator('.cmp .notice').first().textContent(), /时长不同/);
  });
  await check('比较：播放中逐帧采样漂移 < 1 帧，暂停后 < 半帧', async () => {
    await page.click('.tbtn-play');
    const maxDrift = await page.evaluate(async () => {
      const [a, b] = window.__gallery.videos;
      let max = 0;
      const t0 = performance.now();
      await new Promise((res) => {
        const f = () => {
          if (a.currentTime > 0.2 && a.currentTime < 2.8) max = Math.max(max, Math.abs(a.currentTime - b.currentTime));
          performance.now() - t0 < 1800 ? requestAnimationFrame(f) : res();
        };
        requestAnimationFrame(f);
      });
      return max;
    });
    let s = await gallery(page);
    assert.ok(s.playing);
    assert.ok(maxDrift < 1 / 30, `播放中最大漂移 ${(maxDrift * 30).toFixed(2)} 帧`);
    await page.click('.tbtn-play');
    await page.waitForTimeout(150);
    s = await gallery(page);
    assert.ok(Math.abs(s.cts[0] - s.cts[1]) < 0.5 / 30, `暂停后差 ${Math.abs(s.cts[0] - s.cts[1])}`);
  });
  await check('比较：逐帧两侧同步', async () => {
    for (let i = 0; i < 3; i++) await page.locator('body').press('ArrowRight');
    const s = await gallery(page);
    assert.ok(Math.abs(s.cts[0] - s.cts[1]) < 1e-3, `${s.cts}`);
  });
  await check('比较：慢放两侧同时生效', async () => {
    await page.locator('.rate', { hasText: '0.1×' }).click();
    const s = await gallery(page);
    assert.deepEqual(s.rates, [0.1, 0.1]);
    await page.locator('.rate', { hasText: '1×' }).last().click();
  });
  await check('比较：跳到短版结尾之后，短版停在末帧', async () => {
    await page.evaluate(() => window.__gallery.seek(4));
    await page.waitForTimeout(300);
    const s = await gallery(page);
    const long = s.durs[0] > s.durs[1] ? 0 : 1;
    const short = 1 - long;
    assert.ok(Math.abs(s.cts[long] - 4) < 0.02, `${s.cts}`);
    assert.ok(s.cts[short] > s.durs[short] - 0.05, `${s.cts} ${s.durs}`);
  });
  await check('比较：播放中短版到头后保持末帧，长版继续', async () => {
    await page.evaluate(() => window.__gallery.seek(2.5));
    await page.click('.tbtn-play');
    await page.waitForTimeout(1200);
    const s = await gallery(page);
    const long = s.durs[0] > s.durs[1] ? 0 : 1;
    assert.ok(s.cts[long] > 3.2, `${s.cts}`);
    assert.ok(s.cts[1 - long] >= s.durs[1 - long] - 0.05);
    await page.click('.tbtn-play');
  });
  await check('比较：参数对照高亮差异', async () => {
    assert.ok(await page.locator('.diff tr.differs').count() >= 3);
    assert.match(await page.locator('.diff').textContent(), /变体/);
  });
  await page.evaluate(() => window.__gallery.seek(1.2));
  await page.waitForTimeout(400);
  await page.screenshot({ path: path.join(shots, 'compare-side.png') });
  await check('比较：划像模式', async () => {
    await page.locator('.modes .rate', { hasText: '划像' }).click();
    await page.waitForSelector('.wipe');
    await page.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
    await page.evaluate(() => window.__gallery.seek(1.2));
    const box = await page.locator('.wipe').boundingBox();
    await page.mouse.click(box.x + box.width * 0.35, box.y + box.height / 2);
    const v = await page.locator('.wipe-handle').getAttribute('aria-valuenow');
    assert.ok(Math.abs(Number(v) - 35) <= 1, v);
    await page.waitForTimeout(400);
    await page.screenshot({ path: path.join(shots, 'compare-wipe.png') });
    await page.locator('.modes .rate', { hasText: '并排' }).click();
  });
  await check('刷新按钮重新扫描', async () => {
    await page.goto(main.url);
    await page.waitForSelector('.card');
    const extra = path.join(lib, 'late-arrival');
    fs.cpSync(path.join(lib, 'lantern-drift-s2'), extra, { recursive: true });
    const r = JSON.parse(fs.readFileSync(path.join(extra, 'report.json'), 'utf8'));
    r.id = 'late-arrival';
    r.title = '迟到的灯笼';
    fs.writeFileSync(path.join(extra, 'report.json'), JSON.stringify(r));
    await page.click('#refresh');
    await page.waitForSelector('.card:has-text("迟到的灯笼")');
    assert.match(await page.locator('#toast').textContent(), /已重新扫描：10 个版本/);
    fs.rmSync(extra, { recursive: true });
    await page.click('#refresh');
    await page.waitForFunction(() => document.querySelectorAll('.card').length === 9);
  });
  await check('比较：两版参数相同时给出说明', async () => {
    await page.goto(`${main.url}#/c/${encodeURIComponent('0:frost-bloom/frost-bloom-s7')}/${encodeURIComponent('0:archive/frost-bloom-s7')}`);
    await page.waitForSelector('.diff');
    assert.match(await page.locator('.same-all').textContent(), /两版参数完全相同/);
    assert.match(await page.locator('select[aria-label="版本 B"]').evaluate((s) => s.selectedOptions[0].textContent), /@ renders\/archive/);
  });
  await check('没有页面脚本错误', async () => assert.deepEqual(errors, []));
  await ctx.close();

  // 手机
  const m = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true });
  const mp = await m.newPage();
  const noOverflow = async (label) => {
    const w = await mp.evaluate(() => document.documentElement.scrollWidth);
    assert.ok(w <= 390, `${label} 横向溢出：${w}px`);
  };
  await mp.goto(main.url);
  await mp.waitForSelector('.card');
  await mp.waitForTimeout(600);
  await check('手机：作品库无横向溢出', () => noOverflow('作品库'));
  await mp.screenshot({ path: path.join(shots, 'mobile-library.png') });
  await mp.goto(`${main.url}#/v/${encodeURIComponent('0:frost-bloom/frost-bloom-s7')}`);
  await mp.waitForFunction(() => window.__gallery?.videos[0].readyState >= 2);
  await check('手机：详情无横向溢出，可触控播放', async () => {
    await noOverflow('详情');
    await mp.tap('.tbtn-play');
    await mp.waitForTimeout(700);
    assert.ok((await gallery(mp)).cts[0] > 0.2);
    await mp.tap('.tbtn-play');
  });
  await mp.evaluate(() => window.__gallery.seek(2));
  await mp.waitForTimeout(300);
  await mp.screenshot({ path: path.join(shots, 'mobile-detail.png') });
  await mp.screenshot({ path: path.join(shots, 'mobile-detail-full.png'), fullPage: true });
  await mp.goto(`${main.url}#/c/${encodeURIComponent('0:frost-bloom/frost-bloom-s7')}/${encodeURIComponent('0:frost-bloom/frost-bloom-s7-cold')}`);
  await mp.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
  await check('手机：比较上下排列、无横向溢出、逐帧同步', async () => {
    await noOverflow('比较');
    const [a, b] = await mp.locator('.cmp-side .screen').all();
    const ba = await a.boundingBox();
    const bb = await b.boundingBox();
    assert.ok(bb.y > ba.y + ba.height - 1, '未上下排列');
    await mp.tap('.tbtn[aria-label="下一帧"]');
    await mp.tap('.tbtn[aria-label="下一帧"]');
    const s = await gallery(mp);
    assert.ok(Math.abs(s.cts[0] - s.cts[1]) < 1e-3);
  });
  await mp.evaluate(() => window.__gallery.seek(2.5));
  await mp.waitForTimeout(300);
  await mp.screenshot({ path: path.join(shots, 'mobile-compare.png') });
  await m.close();

  // 交接：便携包与发布作品（真实产物的只读副本，放在本次临时目录里）
  const OUT = path.join(here, '..', '..', 'out');
  const handoff = path.join(tmp, 'handoff');
  const copies = [
    ['acceptance/gpu-02.7NjJlR/works/layers-ensemble', 'ok/layers-ensemble'],
    ['acceptance/gpu-02.7NjJlR/works/layers-ensemble', 'tampered/layers-ensemble'],
    ['acceptance/gpu-02.7NjJlR/works/layers-ensemble', 'rerendered/layers-ensemble'],
    ['acceptance/layers-01/layers-ensemble', 'legacy/layers-ensemble'],
    ['release-demo/releases/rune_crystal/1.0.0', 'releases/rune_crystal/1.0.0'],
    ['release-target-demo/releases/rune_crystal/1.0.0', 'releases-tp/rune_crystal/1.0.0'],
  ];
  const haveReal = copies.every(([src]) => fs.existsSync(path.join(OUT, src, 'report.json')));
  await check('交接夹具：真实作品副本齐全', async () => assert.ok(haveReal, '缺少 studio/out 下的真实作品，无法测试交接'));
  if (haveReal) {
    for (const [src, dst] of copies) fs.cpSync(path.join(OUT, src), path.join(handoff, dst), { recursive: true });
    const tm = path.join(handoff, 'tampered', 'layers-ensemble', 'portable');
    const mf = JSON.parse(fs.readFileSync(path.join(tm, 'portable.json'), 'utf8'));
    fs.appendFileSync(path.join(tm, mf.assets.find((a) => a.kind === 'file').path), ' ');
    fs.rmSync(path.join(tm, mf.assets.find((a) => a.kind === 'dir').path, 'pack.mcmeta'));
    // 由便携包重渲的作品形态（docs/portable.md §5）：report.sceneSha256 记包内场景，作品 scene.json 即包内场景。
    const rr = path.join(handoff, 'rerendered', 'layers-ensemble');
    const rrReport = JSON.parse(fs.readFileSync(path.join(rr, 'report.json'), 'utf8'));
    rrReport.sceneSha256 = rrReport.portable.sceneSha256;
    fs.writeFileSync(path.join(rr, 'report.json'), JSON.stringify(rrReport, null, 2));
    fs.copyFileSync(path.join(rr, 'portable', 'scene.json'), path.join(rr, 'scene.json'));
    const ho = await start(['handoff']);
    const hp = await browser.newPage({ viewport: { width: 1440, height: 900 }, acceptDownloads: true });
    const herr = [];
    hp.on('pageerror', (x) => herr.push(x.message));
    try {
      await hp.goto(ho.url);
      await hp.waitForSelector('.card');
      const cardTags = async (dir, id) => (await hp.locator('.card', { has: hp.locator('.card-meta', { hasText: `${id} @ ${dir}` }) }).locator('.card-tags').textContent());
      await check('交接：卡片标注独立重放、草稿/按资源包渲染与分项验收', async () => {
        assert.match(await cardTags('ok', 'layers-ensemble'), /可独立重放/);
        assert.match(await cardTags('tampered', 'layers-ensemble'), /重放包异常/);
        assert.match(await cardTags('legacy', 'layers-ensemble'), /缺便携包/);
        const rune = await hp.locator('.card', { has: hp.locator('.card-meta', { hasText: 'rune_crystal@1.0.0 @ releases/rune_crystal' }) }).locator('.card-tags').textContent();
        assert.match(rune, /仅草稿/);
        assert.match(rune, /验收 2\/5/);
        assert.match(rune, /已导出/);
        assert.doesNotMatch(rune, /实机验证通过/);
        const tp = await hp.locator('.card', { has: hp.locator('.card-meta', { hasText: 'rune_crystal@1.0.0 @ releases-tp/rune_crystal' }) }).locator('.card-tags').textContent();
        assert.match(tp, /按资源包渲染/);
        await hp.locator('.chip', { hasText: '重放受阻' }).click();
        assert.equal(await hp.locator('.card').count(), 2);
        await hp.locator('.chip', { hasText: '全部' }).click();
      });
      await hp.waitForTimeout(500);
      await hp.screenshot({ path: path.join(shots, 'handoff-library.png'), fullPage: true });
      const keyOf = (rel) => `0:${rel}`;
      await check('交接：可重放作品的详情给出包内容、绑定关系和“仅下载便携包”', async () => {
        await hp.goto(`${ho.url}#/v/${encodeURIComponent(keyOf('ok/layers-ensemble'))}`);
        await hp.waitForSelector('.panel-replay');
        const t = await hp.locator('.panel-replay').textContent();
        assert.match(t, /可独立重放（便携包已核对）/);
        assert.match(t, /8 个 \/ 9 处/);
        assert.match(t, /= report\.sceneSha256/);
        assert.match(t, /\.\/studio validate \.\/<解压出的目录> --strict/);
        assert.match(await hp.locator('.downloads').textContent(), /\+ 便携包 30 个文件/);
        const [dl] = await Promise.all([hp.waitForEvent('download'), hp.locator('.downloads .btn', { hasText: '仅下载便携包' }).click()]);
        assert.equal(dl.suggestedFilename(), 'layers-ensemble-portable.zip');
        const zp = path.join(tmp, 'p.zip');
        await dl.saveAs(zp);
        execFileSync('unzip', ['-tq', zp]);
        assert.equal(execFileSync('unzip', ['-Z1', zp], { encoding: 'utf8' }).trim().split('\n').length, 30);
        const [full] = await Promise.all([hp.waitForEvent('download'), hp.locator('.downloads .btn', { hasText: '下载作品' }).click()]);
        const fz = path.join(tmp, 'f.zip');
        await full.saveAs(fz);
        assert.equal(execFileSync('unzip', ['-Z1', fz], { encoding: 'utf8' }).trim().split('\n').filter((n) => n.includes('/portable/')).length, 30);
      });
      await hp.waitForTimeout(300);
      await hp.screenshot({ path: path.join(shots, 'handoff-detail-ok.png'), fullPage: true });
      await check('交接：被改动的便携包列出丢件/篡改位置与恢复命令，不提供便携包下载', async () => {
        await hp.goto(`${ho.url}#/v/${encodeURIComponent(keyOf('tampered/layers-ensemble'))}`);
        await hp.waitForSelector('.panel[data-replay="invalid"]');
        const t = await hp.locator('.panel[data-replay="invalid"]').textContent();
        assert.match(t, /portable_tampered\s*portable\/assets\/c77b4e324a5b-star_rite\.json/);
        assert.match(t, /portable_missing\s*portable\/assets\/4978873f6c62-crystal_ripple_pack\/pack\.mcmeta/);
        assert.match(t, /\.\/studio portable <作品目录> --out <新目录>/);
        assert.equal(await hp.locator('.downloads .btn', { hasText: '仅下载便携包' }).count(), 0);
        assert.match(await hp.locator('.downloads').textContent(), /不含便携包（核对未通过）/);
      });
      await hp.screenshot({ path: path.join(shots, 'handoff-detail-tampered.png'), fullPage: true });
      await check('交接：由便携包重渲的作品绑定包内场景，仍可独立重放', async () => {
        await hp.goto(`${ho.url}#/v/${encodeURIComponent(keyOf('rerendered/layers-ensemble'))}`);
        await hp.waitForSelector('.panel[data-replay="ok"]');
        const t = await hp.locator('.panel[data-replay="ok"]').textContent();
        assert.match(t, /包内场景9b1b0f5f1888…\s*= report\.sceneSha256/);
        assert.match(t, /由便携包重渲/);
        assert.doesNotMatch(t, /≠ report\.sceneSha256/);
        await hp.locator('.panel[data-replay="ok"]').scrollIntoViewIfNeeded();
        await hp.locator('.panel[data-replay="ok"]').screenshot({ path: path.join(shots, 'handoff-detail-rerendered.png') });
      });
      await check('交接：旧作品缺便携包时提示补包', async () => {
        await hp.goto(`${ho.url}#/v/${encodeURIComponent(keyOf('legacy/layers-ensemble'))}`);
        await hp.waitForSelector('.panel[data-replay="missing"]');
        assert.match(await hp.locator('.panel[data-replay="missing"]').textContent(), /report\.dependencies 登记了 9 个外部依赖/);
      });
      await check('交接：旧发布作品显示仅草稿与五项验收，不显示实机通过', async () => {
        await hp.goto(`${ho.url}#/v/${encodeURIComponent(keyOf('releases/rune_crystal/1.0.0'))}`);
        await hp.waitForSelector('.panel-release');
        const t = await hp.locator('.panel-release').textContent();
        assert.match(t, /预览来源仅草稿/);
        assert.match(t, /已导出是/);
        assert.match(t, /当前实机验收有项目未通过，未整体验收/);
        const rows = await hp.locator('.dims tbody tr').evaluateAll((trs) => trs.map((tr) => [tr.querySelector('th').textContent, tr.querySelector('.dim-status').textContent]));
        assert.deepEqual(rows, [['安装', '通过'], ['播放', '通过'], ['视觉', '未通过'], ['性能', '未测'], ['音效', '未测']]);
        assert.equal(await hp.locator('.tag-verified').count(), 0);
        assert.match(await hp.locator('.panel-mismatch').first().textContent(), /分项验收/);
      });
      await hp.screenshot({ path: path.join(shots, 'handoff-release-draft.png'), fullPage: true });
      await check('交接：目标预览发布显示按资源包渲染，且说明 scene.json 不可重放', async () => {
        await hp.goto(`${ho.url}#/v/${encodeURIComponent(keyOf('releases-tp/rune_crystal/1.0.0'))}`);
        await hp.waitForSelector('.panel-release');
        assert.match(await hp.locator('.panel-release').textContent(), /预览来源按资源包渲染/);
        assert.match(await hp.locator('.panel-replay-na').textContent(), /不是可重放的 studio 场景/);
      });
      await hp.screenshot({ path: path.join(shots, 'handoff-release-target.png'), fullPage: true });
      const hm = await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true });
      await hm.goto(`${ho.url}#/v/${encodeURIComponent(keyOf('tampered/layers-ensemble'))}`);
      await hm.waitForSelector('.panel[data-replay="invalid"]');
      await check('交接：手机详情无横向溢出', async () => {
        const over = await hm.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
        assert.ok(over <= 0, `横向溢出 ${over}px`);
      });
      await hm.screenshot({ path: path.join(shots, 'handoff-mobile-tampered.png'), fullPage: true });
      await hm.close();
      await check('交接页面无脚本错误', async () => assert.deepEqual(herr, []));
    } finally {
      await hp.close();
      ho.child.kill();
    }
  }

  // 空库与目录不存在
  const e = await browser.newPage({ viewport: { width: 1024, height: 640 } });
  await e.goto(empty.url);
  await check('空库与缺失目录的提示', async () => {
    await e.waitForSelector('.empty');
    assert.match(await e.locator('.empty h2').textContent(), /这里还没有作品/);
    assert.match(await e.locator('.roots').textContent(), /目录不存在/);
  });
  await e.screenshot({ path: path.join(shots, 'empty.png') });

  if (realDir) {
    const real = await start([realDir]);
    try {
      const rp = await browser.newPage({ viewport: { width: 1440, height: 900 } });
      const rerr = [];
      rp.on('pageerror', (x) => rerr.push(x.message));
      await rp.goto(real.url);
      await rp.waitForSelector('.card, .empty');
      await rp.waitForTimeout(800);
      await rp.screenshot({ path: path.join(shots, 'real-library.png') });
      const entries = await rp.evaluate(async () => (await (await fetch('api/library')).json()).entries);
      const playable = entries.filter((x) => x.files.preview?.ok);
      const withKeys = playable.find((x) => x.keyframeTicks) ?? playable[0];
      if (withKeys) {
        await rp.goto(`${real.url}#/v/${encodeURIComponent(withKeys.key)}`);
        await rp.waitForFunction(() => window.__gallery?.videos[0].readyState >= 2);
        if (withKeys.keyframeTicks) await rp.locator('.key').nth(Math.min(4, withKeys.keyframeTicks.length - 1)).click();
        await rp.waitForTimeout(400);
        await rp.screenshot({ path: path.join(shots, 'real-detail.png') });
        await rp.screenshot({ path: path.join(shots, 'real-detail-full.png'), fullPage: true });
      }
      const byWork = Object.values(Object.groupBy(playable, (x) => x.work)).find((g) => g.length >= 2);
      if (byWork) {
        await rp.goto(`${real.url}#/c/${encodeURIComponent(byWork[0].key)}/${encodeURIComponent(byWork[1].key)}`);
        await rp.waitForFunction(() => window.__gallery?.videos.every((v) => v.readyState >= 2));
        await rp.evaluate(() => window.__gallery.seek(window.__gallery.total * 0.6));
        await rp.waitForTimeout(400);
        await rp.screenshot({ path: path.join(shots, 'real-compare.png'), fullPage: true });
      }
      const failedOne = entries.find((x) => x.state === 'failed');
      if (failedOne) {
        await rp.goto(`${real.url}#/v/${encodeURIComponent(failedOne.key)}`);
        await rp.waitForSelector('.panel-failed');
        await rp.screenshot({ path: path.join(shots, 'real-failed.png') });
      }
      await check(`真实目录 ${realDir}：${entries.length} 个版本，页面无脚本错误`, async () => assert.deepEqual(rerr, []));
    } finally {
      real.child.kill();
    }
  }
} finally {
  await browser.close();
  main.child.kill();
  empty.child.kill();
  fs.rmSync(tmp, { recursive: true, force: true });
}

for (const r of results) console.log(r.join('  '));
console.log(`\n截图目录：${shots}`);
const failed = results.filter((r) => r[0] === '✘').length;
console.log(failed ? `${failed} 项失败` : `全部 ${results.length} 项通过`);
process.exit(failed ? 1 : 0);
