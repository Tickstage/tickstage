// 目标预览发布：作品库直接展示的预览视频、封面、胶片条，必须就是 scene.json（目标预览来源记录）登记的产物。
// 与 studio-release verify 的 preview_modified / cover_modified / filmstrip_modified 同口径，但由扫描主动核对，
// 不依赖有人运行 release refresh。只降级、不抬升：不符时视觉结论作废、整体不通过，其余分项原样保留。
// 逐帧列表（outputs.frames）没有对应的实物文件，不在核对范围内。

const TARGET_SCHEMA = 'mcmodels.target-preview-scene/1';
const OUTPUTS = [
  ['preview', '预览视频'],
  ['cover', '封面'],
  ['filmstrip', '胶片条'],
];
const SHA = /^[0-9a-f]{64}$/;
const str = (v) => (typeof v === 'string' && v.trim() ? v.trim() : null);
const sha = (v) => {
  const s = str(v)?.toLowerCase();
  return s && SHA.test(s) ? s : null;
};
const size = (v) => (Number.isSafeInteger(v) && v >= 0 ? v : null);
const short = (h) => (h ? `${h.slice(0, 12)}…` : '无');
const isObj = (v) => !!v && typeof v === 'object' && !Array.isArray(v);

/**
 * io：{ resolve(name, rel) → resolveFile 结果, hash(file) → sha256, readJson(abs) }，由 scan.mjs 注入。
 * release.json、acceptance.json、scene.json 一律按约定路径读取，不走 report.artifacts 的重定向。
 * 返回 { applicable:false } 或 { applicable:true, ok, items, problems }。
 */
export async function inspectTargetOutputs({ report, files, sceneShaActual }, io) {
  const load = async (name, rel) => {
    const f = await io.resolve(name, rel);
    if (!f.ok) return { file: f, doc: null };
    const doc = await io.readJson(f.abs).catch(() => null);
    return { file: f, doc: isObj(doc) ? doc : null };
  };
  const rel = await load('release', 'release.json');
  const acc = await load('acceptance', 'acceptance.json');
  const scene = await load('scene', 'scene.json');

  // 以磁盘事实判定是否为目标预览：任何一处声明都进入强制核验，单改 report 绕不过去。
  const claims = [
    str(scene.doc?.schema) === TARGET_SCHEMA && 'scene.json',
    str(rel.doc?.presentation?.mode) === 'target-preview' && 'release.json',
    str(acc.doc?.release?.presentation) === 'target-preview' && 'acceptance.json',
    (str(report?.presentation?.mode) === 'target-preview' || str(report?.render?.presentation) === 'target-preview') && 'report.json',
  ].filter(Boolean);
  if (!claims.length) return { applicable: false };

  const problems = [];
  const items = [];

  // 来源记录本身必须可信：约定路径的 scene.json 是目标预览记录，且实算哈希与发布绑定、report、验收记录一致。
  let outputs = null;
  if (!scene.file.ok) problems.push(scene.file.problem === 'unsafe' ? 'scene.json 指向作品目录之外，已拒绝。' : '缺少 scene.json（目标预览来源记录），无法核对预览产物。');
  else if (!scene.doc || str(scene.doc.schema) !== TARGET_SCHEMA) problems.push(`scene.json 不是目标预览来源记录（应为 ${TARGET_SCHEMA}），无法核对预览产物。`);
  else outputs = isObj(scene.doc.outputs) ? scene.doc.outputs : {};
  let sceneSha = null;
  if (scene.file.ok) {
    sceneSha = await io.hash(scene.file);
    const anchors = [
      ['release.json 的 binding.sceneSha256', sha(rel.doc?.binding?.sceneSha256)],
      ['report.sceneSha256', sha(report?.sceneSha256)],
      ['acceptance.json 的 release.sceneSha256', sha(acc.doc?.release?.sceneSha256)],
    ].filter(([, v]) => v);
    if (!anchors.length) problems.push('没有任何发布记录绑定 scene.json 的哈希，无法确认来源记录未被改动。');
    for (const [label, want] of anchors) {
      if (want !== sceneSha) problems.push(`scene.json 的实际 sha256（${short(sceneSha)}）与 ${label}（${short(want)}）不同，来源记录已被改动。`);
    }
    if (files.scene?.ok && files.scene.abs !== scene.file.abs) problems.push(`作品库读取的场景是 ${files.scene.rel}，不是目标预览来源记录 scene.json。`);
    else if (sceneShaActual && sceneShaActual !== sceneSha) problems.push('作品库读取的场景与 scene.json 不是同一份内容。');
  }
  if (!rel.file.ok) problems.push('缺少 release.json，无法用发布记录核对预览产物。');
  else if (!rel.doc) problems.push('release.json 无法解析，无法用发布记录核对预览产物。');
  const tp = isObj(rel.doc?.inputs?.targetPreview) ? rel.doc.inputs.targetPreview : null;
  if (rel.doc && !tp) problems.push('release.json 缺少 inputs.targetPreview，无法核对预览产物。');

  for (const [key, label] of OUTPUTS) {
    const out = isObj(outputs?.[key]) ? outputs[key] : null;
    const item = { key, label, file: str(out?.file), ok: false, code: null, problem: null, expected: { sha256: sha(out?.sha256), size: size(out?.size) }, actual: null };
    items.push(item);
    const fail = (code, msg) => {
      item.code = code;
      item.problem = msg;
      problems.push(msg);
    };
    if (!outputs) { fail('unverifiable', `${label}无法核对：没有可信的 scene.json.outputs。`); continue; }
    if (!out || !item.file || !item.expected.sha256) {
      fail('undeclared', `scene.json 没有登记${label}的${!out ? '产物' : !item.file ? '文件名' : '合法 sha256'}（outputs.${key}），无法核对。`);
      continue;
    }
    const tpSha = sha(tp?.[key]?.sha256);
    if (tp && tpSha !== item.expected.sha256) {
      fail('binding_mismatch', `${label} ${item.file}：scene.json 登记的 sha256（${short(item.expected.sha256)}）与 release.json 记录的（${short(tpSha)}）不同。`);
      continue;
    }
    const tpSize = size(tp?.[key]?.size);
    if (tpSize != null && item.expected.size != null && tpSize !== item.expected.size) {
      fail('binding_mismatch', `${label} ${item.file}：scene.json 登记的大小 ${item.expected.size} 字节与 release.json 记录的 ${tpSize} 字节不同。`);
      continue;
    }
    item.expected.size ??= tpSize;
    const f = await io.resolve(key, item.file);
    if (!f.ok) {
      fail(f.problem === 'unsafe' ? 'unsafe' : 'missing', f.problem === 'unsafe' ? `${label} ${item.file} 的路径越界，已拒绝。` : `${label} ${item.file} 不存在（scene.json 登记了它）。`);
      continue;
    }
    item.file = f.rel;
    item.actual = { size: f.size, sha256: null };
    if (item.expected.size != null && f.size !== item.expected.size) {
      fail('size_mismatch', `${label} ${f.rel} 的大小 ${f.size} 字节与登记的 ${item.expected.size} 字节不同，已被替换或改动。`);
      continue;
    }
    item.actual.sha256 = await io.hash(f);
    if (item.actual.sha256 !== item.expected.sha256) {
      fail('modified', `${label} ${f.rel} 的内容与 scene.json 登记的不同（登记 ${short(item.expected.sha256)}，实际 ${short(item.actual.sha256)}），已被替换或改动。`);
      continue;
    }
    // 作品库实际展示的是 files[key]（可被 report.artifacts 重定向），它必须就是核对过的这份文件。
    const shown = files[key];
    if (!shown?.ok) fail('not_shown', `作品库没有展示${label} ${f.rel}（report.json 的声明指向 ${JSON.stringify(shown?.rel ?? null)}）。`);
    else if (shown.abs !== f.abs) fail('display_mismatch', `作品库展示的${label}是 ${shown.rel}，不是 scene.json 登记的 ${f.rel}。`);
    else item.ok = true;
  }
  return { applicable: true, claims, ok: problems.length === 0, items, problems };
}

function summary(ti) {
  const bad = ti.items.filter((i) => !i.ok).map((i) => i.label);
  return bad.length ? `目标预览产物（${bad.join('、')}）与来源记录不符` : '目标预览来源记录不可信';
}

/** 视觉分项作废、按 readAcceptance 的同一规则重算整体；其余分项（安装、播放等）原样保留。 */
export function degradeAcceptance(acc, ti) {
  if (!ti?.applicable || ti.ok || !acc?.recognized) return;
  const why = `${summary(ti)}，视觉结论作废：${ti.problems.join('')}`;
  const dim = acc.dims.find((d) => d.key === 'visual');
  if (dim) {
    if (dim.status === 'untested' || dim.status === 'unbound') dim.why = [dim.why, why].filter(Boolean).join(' ');
    else {
      dim.shown = dim.status;
      dim.status = 'stale';
      dim.why = why;
    }
  }
  const st = acc.dims.map((x) => x.status);
  const allPassed = acc.dims.every((x) => x.status === 'passed' || (x.key === 'sound' && x.status === 'not_applicable'));
  if (!acc.bound) acc.overall = 'unbound';
  else if (allPassed && acc.recordedOverall === 'passed') acc.overall = 'passed';
  else if (allPassed) acc.overall = 'pending_signoff';
  else if (st.includes('failed')) acc.overall = 'failed';
  else if (st.every((x) => x === 'untested')) acc.overall = 'untested';
  else acc.overall = 'partial';
  acc.passed = acc.overall === 'passed';
  acc.problems.push(why);
  const lie = '验收记录自称整体通过，但逐项核对后并未全部通过，按未整体验收显示。';
  if (acc.recordedOverall === 'passed' && !acc.passed && !acc.problems.includes(lie)) acc.problems.push(lie);
  acc.counts = {
    passed: st.filter((x) => x === 'passed').length,
    failed: st.filter((x) => x === 'failed').length,
    untested: st.filter((x) => x === 'untested').length,
    other: st.filter((x) => !['passed', 'failed', 'untested', 'not_applicable'].includes(x)).length,
  };
}

/** 有实机验证证据时追加一条不通过的核对项，证据再完整也不能显示通过（没有 acceptance.json 时同样生效）。 */
export function degradeVerification(v, ti) {
  if (!ti?.applicable || ti.ok || !v?.present) return;
  const checks = Array.isArray(v.checks) ? v.checks : (v.checks = []);
  checks.push({
    key: 'targetOutputs', label: '目标预览产物', ok: false,
    message: `${summary(ti)}，视觉结论不适用于当前文件：${ti.problems.join('')}`,
    expected: 'scene.json 登记的预览视频、封面、胶片条', actual: `${ti.items.filter((i) => i.ok).length}/${ti.items.length} 项相符`,
  });
  const failed = checks.filter((c) => !c.ok);
  v.verified = false;
  v.reasons = failed.map((c) => c.message);
  v.reason = failed[0]?.message ?? null;
}

export function integrityNote(ti) {
  if (!ti?.applicable || ti.ok) return null;
  return `${summary(ti)}，视觉结论作废、整体不算通过：${ti.problems.join('')}`;
}
