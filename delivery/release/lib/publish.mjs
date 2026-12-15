// release publish：核对输入 → 组装可安装 ZIP → 隐私闸门 → 写入新的版本目录（暂存后整体改名，绝不覆盖）。
import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import { inspectInputs, renderPluginConfig } from './inspect.mjs';
import { readZip, writeZip } from './zip.mjs';
import { emptyAcceptance, DIMENSIONS } from './acceptance.mjs';
import { PRESENTATION, normalizeParams, prepareTarget, renderTarget, targetScene } from './target.mjs';
import { Fatal, NAME, SEMVER, exists, parseJson, privacyHits, privacyPatterns, readFileOr, sha1, sha256, stableJson } from './util.mjs';

export const TOOL = { name: 'studio-release', version: '0.1.0' };

function dependencies(target, plugin) {
  const deps = [];
  if (target.minecraft) deps.push(`minecraft-java@${target.minecraft}`);
  if (target.serverApi) deps.push(`paper-api@${target.serverApi}`);
  if (target.java != null) deps.push(`java@${target.java}`);
  if (target.resourcePackFormat != null) deps.push(`resource-pack-format@${target.resourcePackFormat}`);
  if (target.playbackFormatVersion != null) deps.push(`studio-fx-playback@${target.playbackFormatVersion}`);
  if (plugin?.name && plugin?.version) deps.push(`${plugin.name}@${plugin.version}`);
  return [...new Set(deps)].sort();
}

function readme({ name, version, target, effects, plugin, rp, files, prefix }) {
  const fx = effects.map((e) => `- \`${e.namespace}:${e.id}@${e.version}\`${e.title ? ` ${e.title}` : ''}，${e.durationTicks} tick`).join('\n');
  return `# ${name} ${version}

由 ${TOOL.name} ${TOOL.version} 从 studio-fx 交付包生成。目录内只有安装需要的文件，不含构建机路径、日志或实机记录。

## 内容

${fx}

| 路径 | 用途 |
|---|---|
| \`server/plugins/\` | 复制到 Paper 服务器根目录的 \`plugins/\`（插件 ${plugin.name} ${plugin.version}、配置、播放文件） |
| \`${files.rp}\` | 客户端资源包，原样来自交付包 |
| \`bundle/manifest.json\` | 交付包清单：目标版本、所有文件哈希、能力报告 |
| \`release-manifest.json\` | 本安装包的组件、依赖与哈希 |
| \`SHA256SUMS\` | 包内每个文件的 sha256（\`shasum -a 256 -c SHA256SUMS\`） |

## 环境要求

- Minecraft Java ${target.minecraft}（协议 ${target.protocol ?? '?'}，资源包格式 ${target.resourcePackFormat}），Java ${target.java ?? '?'}
- 服务端：${target.server ?? 'paper'}，API ${target.serverApi ?? '?'}
- 插件要求：${target.playerPlugin}

## 安装

1. 在包目录内执行 \`shasum -a 256 -c SHA256SUMS\`，全部 OK 再继续。
2. 停服，备份现有 \`plugins/${plugin.name}/\`、插件 JAR 和 \`server.properties\` 的 resource-pack 行。
3. 把 \`server/plugins/\` 合并进服务器的 \`plugins/\`。\`config.yml\` 已填好资源包 SHA-1；若服务器已有其他 studio-fx 效果，它们必须来自同一个资源包，否则插件会按 SHA-1 拒绝加载。
4. 把 \`${files.rp}\` 放到 HTTPS 直链地址（不要覆盖旧 URL），在 \`server.properties\` 设置：
   - \`resource-pack=<你的 URL>\`
   - \`resource-pack-sha1=${rp.sha1}\`
   也可以在 \`plugins/${plugin.name}/config.yml\` 设置 \`send-on-join: true\` 和 \`url\`。
5. 启动服务器，执行 \`/sfx effects\` 与 \`/sfx info <id>\`，确认效果已加载、资源包 SHA-1 为 \`${rp.sha1.slice(0, 12)}…\`。

## 回退

\`/sfx stop all\` 或停服，恢复第 2 步的备份和旧的 resource-pack 行，再重启或 \`/sfx reload\`。播放文件与资源包必须成对回退。

## 验收状态

安装包本身不携带验收结论。是否经过实机验收、哪些维度（安装、播放、视觉一致性、性能、音效）已测，以发布目录的 \`acceptance.json\` 和作品库验证面板为准。

包内顶层目录：\`${prefix}/\`
`;
}

export async function publish(opts, { now = new Date() } = {}) {
  const targetMode = !!opts.targetPreview;
  if (!targetMode && !opts.report) {
    return { ok: false, errors: [{ code: 'missing_input', message: '缺少作品来源：用 --target-preview 让发布工具从交付包渲染目标预览，或用 --report 指定旧入口的作品目录。', path: 'report' }], warnings: [] };
  }
  const { iss, work, bundle, plugin, effect, deep } = await inspectInputs(opts);
  const params = targetMode ? normalizeParams(opts, iss) : null;
  if (!targetMode) for (const k of ['previewSize', 'previewFps', 'previewTime', 'previewTicks', 'previewEye', 'previewTarget', 'previewFov', 'anchorYaw', 'previewGamma', 'particleSeed', 'clientJar', 'studioFxPreview', 'keepWork']) {
    if (opts[k] != null && opts[k] !== false) iss.err('usage_conflict', `${k} 只用于 --target-preview。`, { path: k });
  }
  const prep = targetMode && bundle && effect && iss.ok ? await prepareTarget({ bundle, effect, params, toolPath: opts.studioFxPreview, clientJar: opts.clientJar }, iss) : null;
  const out = opts.out ? path.resolve(opts.out) : null;
  if (!out) iss.err('missing_input', '缺少输出根目录（--out）。', { path: 'out', hint: '例如 --out out/releases；每次发布写入 <out>/<name>/<version>/。' });
  const name = opts.name ?? (bundle?.effects.length === 1 ? bundle.effects[0].id : effect?.id);
  const version = opts.version ?? (bundle?.effects.length === 1 ? bundle.effects[0].version : null);
  if (bundle && (!name || !NAME.test(name))) iss.err('release_name', `发布名 ${JSON.stringify(name ?? null)} 无效：只允许小写字母、数字、- 和 _。`, { path: 'name', hint: '用 --name 指定。' });
  if (bundle && (!version || !SEMVER.test(version))) iss.err('release_version', `发布版本 ${JSON.stringify(version ?? null)} 不是语义版本（如 1.0.0、1.0.1-rc.1）。`, { path: 'version', hint: '用 --version 指定；交付包有多个效果时必须指定。' });
  if (!iss.ok) return { ok: false, errors: iss.errors, warnings: iss.warnings };

  const target = bundle.target;
  const prefix = `${name}-${version}`;
  const rp = bundle.resourcePack;
  const rpPath = `resourcepack/${prefix}-resourcepack.zip`;
  const jarName = /^[A-Za-z0-9._-]+\.jar$/.test(path.basename(opts.plugin)) ? path.basename(opts.plugin) : plugin.fileName;
  const pluginDir = `server/plugins/${plugin.name}`;
  const config = renderPluginConfig(plugin.config, rp.sha1);
  if (!config) {
    iss.err('plugin_config_unrecognized', '插件默认 config.yml 里找不到 resource-pack.sha1 的空值，无法生成服务端配置。', { path: 'plugin', hint: '确认插件是 StudioFxPlayer 0.1.x；配置格式变化时需要更新 release 工具。' });
    return { ok: false, errors: iss.errors, warnings: iss.warnings };
  }

  const files = [
    { role: 'resourcepack', path: rpPath, from: path.posix.basename(rp.rel), data: rp.buf },
    { role: 'plugin', path: `server/plugins/${jarName}`, from: path.basename(opts.plugin), data: plugin.buf },
    { role: 'plugin-config', path: `${pluginDir}/config.yml`, data: Buffer.from(config) },
    { role: 'bundle-manifest', path: 'bundle/manifest.json', data: bundle.manifestBuf },
    ...bundle.effects.map((e) => ({ role: 'playback', effect: `${e.namespace}:${e.id}@${e.version}`, path: `${pluginDir}/effects/${path.posix.basename(e.playback.rel)}`, from: path.posix.basename(e.playback.rel), data: e.playback.buf })),
  ];
  const deps = dependencies(target, plugin);
  const component = (f) => ({ role: f.role, ...(f.effect ? { effect: f.effect } : {}), path: f.path, ...(f.from ? { sourceName: f.from } : {}), size: f.data.length, sha1: sha1(f.data), sha256: sha256(f.data) });
  const effects = bundle.effects.map((e) => ({ namespace: e.namespace, id: e.id, version: e.version, title: e.title, durationTicks: e.durationTicks, sourceSha256: e.sourceSha256, previewSceneSha256: e.preview?.sha256 ?? null, playbackSha256: e.playback.sha256, hasOfflinePreview: e === effect }));
  const releaseManifest = {
    schema: 'mcmodels.release-package/1', name, version, generator: TOOL,
    target, dependencies: deps,
    serverProperties: { 'resource-pack-sha1': rp.sha1 },
    effects,
    components: files.map(component),
  };
  files.push({ role: 'release-manifest', path: 'release-manifest.json', data: Buffer.from(stableJson(releaseManifest)) });
  files.push({ role: 'readme', path: 'README.md', data: Buffer.from(readme({ name, version, target, effects: bundle.effects, plugin, rp, files: { rp: rpPath }, prefix })) });
  const sums = files.map((f) => `${sha256(f.data)}  ${f.path}`).sort((a, b) => a.slice(66).localeCompare(b.slice(66))).join('\n') + '\n';
  files.push({ role: 'checksums', path: 'SHA256SUMS', data: Buffer.from(sums) });

  // 隐私闸门：条目名、内容，以及嵌套的资源包/JAR 内每个条目。
  const pats = privacyPatterns();
  const leaks = [];
  for (const f of files) {
    const hits = new Set([...privacyHits(Buffer.from(f.path), pats), ...privacyHits(f.data, pats)]);
    if (/\.(zip|jar)$/.test(f.path)) for (const e of readZip(f.data)) for (const h of [...privacyHits(Buffer.from(e.name), pats), ...privacyHits(e.data, pats)]) hits.add(`${e.name}:${h}`);
    if (hits.size) leaks.push({ file: f.path, rules: [...hits] });
  }
  if (leaks.length) {
    for (const l of leaks) iss.err('private_data', `安装包文件 ${l.file} 含疑似本机或私人信息（${l.rules.join('、')}），拒绝打包。`, { path: l.file, hint: '在源头去掉本机路径/用户名后重新构建；不要把日志或本机记录放进交付包。' });
    return { ok: false, errors: iss.errors, warnings: iss.warnings };
  }

  const zip = writeZip(files.map((f) => ({ name: `${prefix}/${f.path}`, data: f.data })));
  // 回读：包内条目必须与核对过的组件逐字节一致。
  const back = new Map(readZip(zip).map((e) => [e.name, e.data]));
  for (const f of files) if (!back.get(`${prefix}/${f.path}`)?.equals(f.data)) throw new Fatal('package_readback', `安装包回读失败：${f.path}`);
  const zipSha = sha256(zip);
  const zipFile = `dist/${prefix}.zip`;
  const pkgManifest = {
    name, version, sha256: zipSha, dependencies: deps,
    schema: 'mcmodels.release-package-manifest/1',
    size: zip.length, sha1: sha1(zip),
    releaseManifestSha256: sha256(files.find((f) => f.role === 'release-manifest').data),
    components: releaseManifest.components.map(({ role, effect: e, path: p, sha256: s }) => ({ role, ...(e ? { effect: e } : {}), path: `${prefix}/${p}`, sha256: s })),
  };
  const pkgManifestBuf = Buffer.from(stableJson(pkgManifest));

  const rel = { out, name, version, dir: path.join(out, name, version) };
  const existing = await readFileOr(path.join(rel.dir, 'release.json'));
  if (existing || await exists(rel.dir)) {
    const prev = existing ? parseJson(existing) : null;
    const prevMode = prev?.presentation?.mode ?? PRESENTATION.legacy.mode;
    const sameWork = targetMode
      ? prevMode === PRESENTATION.target.mode && prev?.inputs?.targetPreview?.inputsKey === prep.inputsKey
      : prevMode === PRESENTATION.legacy.mode && prev?.inputs?.workReport?.sha256 === work.reportSha256 && prev?.inputs?.workReport?.preview?.sha256 === work.files.preview.sha256;
    if (prev?.package?.sha256 === zipSha && sameWork) {
      return { ok: true, unchanged: true, release: summary(rel, prev), errors: [], warnings: [...iss.warnings, { code: 'already_published', message: `${name} ${version} 已用相同内容发布过，未改动任何文件${targetMode ? '（目标预览输入相同：交付清单、预览工具二进制、渲染参数、客户端 jar 均未变，未重新渲染）' : ''}。` }] };
    }
    const why = prev?.package?.sha256 !== zipSha ? `已有安装包 ${prev?.package?.sha256?.slice(0, 12) ?? '未知'}…，本次 ${zipSha.slice(0, 12)}…`
      : prevMode !== (targetMode ? PRESENTATION.target.mode : PRESENTATION.legacy.mode) ? `安装包相同，但呈现方式不同（已有 ${prevMode}，本次 ${targetMode ? PRESENTATION.target.mode : PRESENTATION.legacy.mode}）`
        : targetMode ? '安装包相同，但目标预览的输入不同（预览工具、渲染参数或客户端 jar 变了）' : '安装包相同，但作品报告或离线预览不同';
    iss.err('version_exists', `${name} ${version} 已经发布过，且内容不同（${why}）。已发布版本不会被覆盖，预览变化必须用新版本号重新验收。`, { path: 'version', hint: '换一个新版本号（--version 1.0.1 等）再发布；旧版本目录和它的验收记录保持不变。' });
    return { ok: false, errors: iss.errors, warnings: iss.warnings };
  }
  if (targetMode) return publishTarget({ opts, iss, bundle, plugin, effect, deep, params, prep, rel, out, name, version, prefix, zip, zipSha, zipFile, pkgManifestBuf, releaseManifest, deps, pats, now });

  const createdAt = now.toISOString();
  const r = work.report;
  const report = {
    version: 1,
    id: `${name}@${version}`,
    title: `${effect.title ?? name} ${version}`,
    work: name,
    status: 'preview',
    createdAt,
    seed: r.seed ?? null,
    fps: r.fps, width: r.width, height: r.height, durationTicks: r.durationTicks,
    sceneSha256: work.sceneSha256,
    presentation: PRESENTATION.legacy,
    source: { kind: 'release', effect: `${effect.namespace}:${effect.id}@${effect.version}`, workId: r.id ?? null, release: `${name}@${version}` },
    render: r.render ?? null,
    stats: r.stats ?? null,
    warnings: [
      ...(Array.isArray(r.warnings) ? r.warnings : []),
      { code: 'legacy_sketch_preview', message: `${PRESENTATION.legacy.label}。要看真实模型请用 publish --target-preview 以新版本号发布。` },
      RELEASE_NOT_ACCEPTANCE,
    ],
    artifacts: {
      preview: 'preview.mp4', cover: 'cover.png', scene: 'scene.json',
      ...(work.files.filmstrip ? { filmstrip: 'filmstrip.png' } : {}),
      package: zipFile, release: 'release.json', acceptance: 'acceptance.json',
    },
    release: { name, version, packageSha256: zipSha },
  };
  for (const k of ['render', 'stats']) {
    if (report[k] && privacyHits(Buffer.from(JSON.stringify(report[k])), pats).length) {
      report[k] = null;
      iss.warn('report_field_dropped', `作品报告的 ${k} 含疑似本机信息，发布目录里已省略。`, { path: `report#/${k}` });
    }
  }
  const release = {
    schema: 'mcmodels.release/1', name, version, createdAt, tool: TOOL,
    presentation: PRESENTATION.legacy,
    inputs: {
      workReport: { id: r.id ?? null, dirName: path.basename(work.dir), sha256: work.reportSha256, sceneSha256: work.sceneSha256, preview: { sha256: work.files.preview.sha256, size: work.files.preview.size } },
      bundle: { dirName: path.basename(bundle.dir), manifestSha256: bundle.manifestSha256, generator: bundle.manifest.generator ?? null },
      plugin: { fileName: path.basename(opts.plugin), name: plugin.name, version: plugin.version, sha256: plugin.sha256 },
      ...(opts.source ? { source: { sha256: sha256(await readFileOr(path.resolve(opts.source))) } } : {}),
    },
    binding: {
      rule: 'report.sceneSha256 = scene.json 实算 = manifest.effects[].preview.sha256；播放文件 resourcePack 哈希 = 资源包实算；插件版本满足 target.playerPlugin',
      effect: `${effect.namespace}:${effect.id}@${effect.version}`,
      sceneSha256: work.sceneSha256,
      fxSourceSha256: effect.sourceSha256,
    },
    target,
    dependencies: deps,
    components: releaseManifest.components,
    package: { file: zipFile, sha256: zipSha, sha1: sha1(zip), size: zip.length, prefix, manifest: { file: `${zipFile}.manifest.json`, sha256: sha256(pkgManifestBuf) } },
    checks: { deepVerify: deep, warnings: iss.warnings },
  };
  const acceptance = emptyAcceptance({ name, version, packageSha256: zipSha, sceneSha256: work.sceneSha256, components: releaseManifest.components, sounds: hasSounds(bundle) }, createdAt);

  await writeVersion(rel, [
    ['scene.json', work.files.scene.buf],
    ['preview.mp4', work.files.preview.buf],
    ['cover.png', work.files.cover.buf],
    ...(work.files.filmstrip ? [['filmstrip.png', work.files.filmstrip.buf]] : []),
    [zipFile, zip],
    [`${zipFile}.manifest.json`, pkgManifestBuf],
    ['source/work-report.json', work.reportBuf],
    ['source/bundle-manifest.json', bundle.manifestBuf],
    ['release.json', Buffer.from(stableJson(release))],
    ['acceptance.json', Buffer.from(stableJson(acceptance))],
    ['report.json', Buffer.from(stableJson(report))],
  ]);
  return { ok: true, unchanged: false, release: summary(rel, release), errors: [], warnings: iss.warnings };
}

const RELEASE_NOT_ACCEPTANCE = { code: 'release_not_acceptance', message: '发布只证明文件之间的哈希、版本与依赖关系一致；实机验收结论见 acceptance.json 与验证面板。' };
const hasSounds = (bundle) => bundle.effects.some((e) => e.sounds.length) || bundle.customSounds.length > 0;

// 暂存目录写完后整体改名为版本目录；任何文件都用 wx 写，绝不覆盖。
async function writeVersion(rel, entries) {
  const parent = path.dirname(rel.dir);
  await fs.mkdir(parent, { recursive: true });
  const stage = path.join(parent, `.staging-${rel.version}-${crypto.randomBytes(4).toString('hex')}`);
  try {
    for (const [p, d] of entries) {
      await fs.mkdir(path.dirname(path.join(stage, p)), { recursive: true });
      await fs.writeFile(path.join(stage, p), d, { flag: 'wx' });
    }
    if (await exists(rel.dir)) throw new Fatal('version_exists', `${rel.name} ${rel.version} 在写入过程中被另一次发布占用。`);
    await fs.rename(stage, rel.dir);
  } catch (e) {
    await fs.rm(stage, { recursive: true, force: true });
    throw e;
  }
}

// 目标预览发布：渲染 → 回核 → 生成如实的 scene.json / 封面 / 单行胶片条 → 隐私扫描版本目录全部文本 → 写入。
async function publishTarget({ opts, iss, bundle, plugin, effect, deep, params, prep, rel, out, name, version, prefix, zip, zipSha, zipFile, pkgManifestBuf, releaseManifest, deps, pats, now }) {
  const workParent = path.join(out, name);
  await fs.mkdir(workParent, { recursive: true });
  const rendered = await renderTarget({ bundle, effect, prep, params, workParent, keepWork: !!opts.keepWork }, iss);
  if (!rendered) return { ok: false, errors: iss.errors, warnings: iss.warnings };
  const sceneDoc = targetScene({ bundle, effect, prep, params, out: rendered, plugin });
  const sceneBuf = Buffer.from(stableJson(sceneDoc));
  const sceneSha = sha256(sceneBuf);
  const createdAt = now.toISOString();
  const r = rendered.rep.render;
  const fx = `${effect.namespace}:${effect.id}@${effect.version}`;
  const o = sceneDoc.outputs;
  const triangles = Object.values(sceneDoc.models).reduce((s, m) => s + m.triangles, 0);
  const report = {
    version: 1,
    id: `${name}@${version}`,
    title: `${effect.title ?? name} ${version}`,
    work: name,
    status: 'preview',
    createdAt,
    seed: null,
    fps: r.video.fps, width: r.size[0], height: r.size[1], durationTicks: effect.durationTicks,
    sceneSha256: sceneSha,
    presentation: PRESENTATION.target,
    source: { kind: 'release-target-preview', effect: fx, workId: null, release: `${name}@${version}` },
    render: {
      presentation: PRESENTATION.target.mode,
      engine: 'studio-fx-preview', toolSha256: prep.tool.sha256, adapter: rendered.adapter,
      models: 'resource-pack', faithfulModels: true, legacySketchUsed: false,
      time: r.time, fovY: r.camera?.fovY ?? null, cameraAuto: !!r.camera?.auto,
      particleSprites: prep.jar ? 'client-jar' : 'none', audio: 'none',
      verified: false,
      note: '离线目标预览：真实资源包模型 + 播放文件时间线；未与 Minecraft 实机逐像素比对',
    },
    stats: {
      filmstrip: { ticks: o.filmstrip.ticks, thumbHeight: o.filmstrip.thumbHeight, sha256: o.filmstrip.sha256, layout: 'single-row' },
      cover: { tick: o.cover.fromFrame, sha256: o.cover.sha256, triangles: rendered.frames[rendered.coverIndex].triangles, particles: rendered.frames[rendered.coverIndex].particles },
      video: { frames: o.preview.frames, fps: o.preview.fps, codec: o.preview.codec, sha256: o.preview.sha256, coversTicks: o.preview.coversTicks },
      models: { count: Object.keys(sceneDoc.models).length, triangles },
      particles: { events: sceneDoc.particles.events, kinds: sceneDoc.particles.kinds.length },
      sounds: { events: sceneDoc.sounds.events, rendered: false },
      degradations: rendered.degradations.length,
    },
    warnings: [
      ...rendered.degradations.map(({ code, message }) => ({ code, message })),
      RELEASE_NOT_ACCEPTANCE,
    ],
    artifacts: {
      preview: 'preview.mp4', cover: 'cover.png', filmstrip: 'filmstrip.png', scene: 'scene.json',
      package: zipFile, release: 'release.json', acceptance: 'acceptance.json',
    },
    release: { name, version, packageSha256: zipSha },
  };
  const release = {
    schema: 'mcmodels.release/1', name, version, createdAt, tool: TOOL,
    presentation: PRESENTATION.target,
    inputs: {
      targetPreview: {
        inputsKey: prep.inputsKey, inputs: prep.inputs,
        tool: { name: prep.tool.name, sha256: prep.tool.sha256, size: prep.tool.size },
        clientJar: prep.jar ? { fileName: prep.jar.fileName, sha256: prep.jar.sha256, size: prep.jar.size } : null,
        sceneSha256: sceneSha,
        preview: { sha256: o.preview.sha256, size: o.preview.size },
        cover: { sha256: o.cover.sha256 },
        filmstrip: { sha256: o.filmstrip.sha256 },
        toolReport: { file: 'source/target-preview-tool-report.json', sha256: sha256(rendered.toolReport) },
      },
      bundle: { dirName: path.basename(bundle.dir), manifestSha256: bundle.manifestSha256, generator: bundle.manifest.generator ?? null },
      plugin: { fileName: path.basename(opts.plugin), name: plugin.name, version: plugin.version, sha256: plugin.sha256 },
      ...(opts.source ? { source: { sha256: sha256(await readFileOr(path.resolve(opts.source))) } } : {}),
    },
    binding: {
      rule: 'scene.json（目标预览来源记录）登记的交付清单/资源包/播放文件哈希 = 本版本已核对并打包的字节；preview.mp4/cover.png/filmstrip.png 哈希 = scene.json.outputs；report.sceneSha256 = scene.json 实算；旧草图 preview/*.scene.json 未参与渲染',
      effect: fx,
      sceneSha256: sceneSha,
      previewSha256: o.preview.sha256,
      legacySketchSha256: effect.preview?.sha256 ?? null,
      fxSourceSha256: effect.sourceSha256,
    },
    target: bundle.target,
    dependencies: deps,
    components: releaseManifest.components,
    package: { file: zipFile, sha256: zipSha, sha1: sha1(zip), size: zip.length, prefix, manifest: { file: `${zipFile}.manifest.json`, sha256: sha256(pkgManifestBuf) } },
    checks: { deepVerify: deep, warnings: iss.warnings },
  };
  const acceptance = emptyAcceptance({
    name, version, packageSha256: zipSha, sceneSha256: sceneSha, components: releaseManifest.components, sounds: hasSounds(bundle),
    presentation: PRESENTATION.target.mode, previewSha256: o.preview.sha256, legacySketchSha256: effect.preview?.sha256 ?? null,
  }, createdAt);

  const entries = [
    ['scene.json', sceneBuf],
    ['preview.mp4', rendered.preview],
    ['cover.png', rendered.cover],
    ['filmstrip.png', rendered.filmstrip],
    [zipFile, zip],
    [`${zipFile}.manifest.json`, pkgManifestBuf],
    ['source/target-preview-tool-report.json', rendered.toolReport],
    ['source/bundle-manifest.json', bundle.manifestBuf],
    ['release.json', Buffer.from(stableJson(release))],
    ['acceptance.json', Buffer.from(stableJson(acceptance))],
    ['report.json', Buffer.from(stableJson(report))],
  ];
  // 隐私闸门扩展到版本目录里的所有文本文件（作品库可下载其中的白名单文件）。
  const leaks = entries.filter(([p]) => /\.(json|md|txt)$/.test(p)).map(([p, d]) => [p, privacyHits(d, pats)]).filter(([, h]) => h.length);
  if (leaks.length) {
    for (const [p, h] of leaks) iss.err('private_data', `版本目录文件 ${p} 含疑似本机或私人信息（${h.join('、')}），拒绝写入。`, { path: p });
    return { ok: false, errors: iss.errors, warnings: iss.warnings };
  }
  await writeVersion(rel, entries);
  return { ok: true, unchanged: false, release: summary(rel, release), errors: [], warnings: iss.warnings };
}

function summary(rel, release) {
  return {
    name: rel.name, version: rel.version, dir: rel.dir,
    presentation: release.presentation?.mode ?? PRESENTATION.legacy.mode,
    package: release.package?.file ?? null, packageSha256: release.package?.sha256 ?? null,
    packageManifest: release.package?.manifest?.file ?? null,
    dependencies: release.dependencies ?? [],
    effect: release.binding?.effect ?? null, sceneSha256: release.binding?.sceneSha256 ?? null,
    ...(release.binding?.previewSha256 ? { previewSha256: release.binding.previewSha256 } : {}),
    acceptance: 'acceptance.json', requiredDimensions: DIMENSIONS,
  };
}
