import { fontPack } from './content/font-pack.ts';
import { dynamicFields } from './content/dynamic-style.ts';
import { textures } from './content/textures.ts';
import { checkShaders } from './content/shader.ts';
import { compileProps,type Props } from './content/props.ts';
import { compilePortals } from './content/portals.ts';
import { stageReferences,stagingReferences } from './content/references.ts';
import { compileTimelines, lanes } from './content/timeline.ts';
import { compileRules } from './content/rules.ts';
import { compilePlayers } from './content/players.ts';
import { compileModels } from './content/models.ts';
import { previewBounds } from './content/preview-layout.ts';
import { motionGuide } from './content/motion.ts';
import { compileArt, artGuide } from './content/art.ts';
import type { Art } from './content/art.ts';
import { CompileError } from './content/source.ts';
import { bundle, bundleGuide } from './content/bundle.ts';
import { deploy } from './content/deploy.ts';
import { lstatSync, readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { anchors, rarities, tooltipProvider, compileScreen, COMPONENTS, CSS_PROPERTIES } from './content/compiler.ts';
import type { Diagnostic, Screen, Provider } from './content/compiler.ts';
import { bindScreen, renderLayout } from './content-preview.ts';
import type { State } from './content-preview.ts';
import type { ToolDef, ToolEnv, ToolOutput } from './tools.ts';
import { EXIT, ToolError, keyOf, realish, sha256, writeAtomic, writeJson } from './util.ts';

const project = { type: 'string', minLength: 1, description: '含 src/screens、src/hud 或 src/tooltips 的内容工程，路径须位于工作区内' };
const screen = { type: 'string', description: 'Screen、Hud、Tooltip、WorldPanel、Radial、Toast 或 Overlay 的 id。仅有一个 Screen 时默认选择它' };
const state = {
  type: 'object', maxProperties: 128, additionalProperties: { type: ['string','boolean','number','array','object'], maxLength: 512, maxItems:256 },
  description: '预览数据，例 {"status":"LEGENDARY +10","progress":0.72,"canUpgrade":true}。状态名见 content_inspect 的 provider.states',
};
function schema(properties: Record<string, unknown>, required = ['project']) {
  return { type: 'object', additionalProperties: false, properties, required };
}

type View = { timeline?:string; tick?:number; guiScale?:number; sizes?:string; screen?: string; state?: State };
type Args = View & { project: string; preview?: View };
type Compiled = ReturnType<typeof compileScreen> & { screen: Screen; provider: Provider; entry: string };

function entries(root: string, allowEmpty:boolean) {
  const files: string[] = [];
  const src=lstatSync(path.join(root,'src'),{throwIfNoEntry:false});
  if (!src && allowEmpty) return files;
  if (!src?.isDirectory())
    throw new ToolError('missing_screens', '需要项目内普通目录 src', EXIT.INVALID);
  let count = 0;
  function walk(dir: string, depth: number) {
    if (depth > 16) throw new ToolError('content_limit', '内容目录最多嵌套 16 层', EXIT.INVALID);
    const entries=readdirSync(path.join(root,dir),{withFileTypes:true});
    for (const e of entries.sort((a,b)=>a.name<b.name?-1:a.name>b.name?1:0)) {
      if (e.name.startsWith('.')) continue;
      if (++count > 4096) throw new ToolError('content_limit', '内容目录最多 4096 项', EXIT.INVALID);
      const entry = dir + '/' + e.name;
      if (e.isDirectory()) walk(entry, depth + 1);
      else if (!e.isFile()) throw new ToolError('unsafe_entry', '不允许链接或特殊文件 ' + entry, EXIT.INVALID);
      else if (entry.endsWith('.tick')) files.push(entry);
    }
  }
  for (const dir of ['src/screens','src/hud','src/tooltips']) {
    const stat=lstatSync(path.join(root,dir),{throwIfNoEntry:false});
    if (!stat) continue;
    if (!stat.isDirectory()) throw new ToolError('unsafe_entry','需要普通目录 '+dir,EXIT.INVALID);
    walk(dir,0);
  }
  if (!files.length && !allowEmpty || files.length > 128) throw new ToolError('screen_count', '内容目录下应有 1–128 个 .tick 入口', EXIT.INVALID);
  return files;
}

type Vectors=import('./content/inline-svg.ts').Vectors;
type CachedEntry={result:ReturnType<typeof compileScreen>;vectors:Vectors;deps:Set<string>};
type Increment={autoPreview:boolean;rules:ReturnType<typeof compileRules>;old:Map<string,CachedEntry>;next:Map<string,CachedEntry>;changes:Set<string>;rebuilt:string[];ms:number};

function compileEntries(root:string, patterns?:string[], write=true,dev?:Increment,assets='assets') {
  const diagnostics: Diagnostic[] = [];
  const compiled: Compiled[] = [];
  const names = new Map<string, string>();
  let rules:ReturnType<typeof compileRules>=new Map();
  let timelines:ReturnType<typeof compileTimelines>=new Map();
  let props:Props=[];
  let portals:ReturnType<typeof compilePortals>=new Map();
  try { props=compileProps(root,assets); if (!patterns) checkShaders(root); rules=compileRules(root,dev?.rules,dev?.changes); timelines=compileTimelines(root); portals=compilePortals(root,timelines); }
  catch (e) {
    if (!(e instanceof CompileError)) throw e;
    return {compiled,diagnostics:[e.diagnostic],art:[] as Art[],rules,timelines,props,portals};
  }
  if(dev) dev.rules=rules;
  const hasProps=props.length>0 || !!lstatSync(path.join(root,'props.json'),{throwIfNoEntry:false}) ||
    !!lstatSync(path.join(root,'src/props.ts'),{throwIfNoEntry:false});
  const all=entries(root,hasProps || portals.size>0 || timelines.size>0 || !!dev?.old.size);
  if (patterns?.length===0 && !timelines.size && !portals.size && !hasProps) throw new ToolError("content_entry","需要界面、道具或时间轴入口",EXIT.INVALID);
  const selected=patterns ? [...new Set(patterns.flatMap(pattern=>{
    const matches=all.filter(entry=>path.matchesGlob(entry,pattern));
    if (!matches.length) throw new ToolError('content_entry','没有匹配的入口 '+pattern,EXIT.INVALID);
    return matches;
  }))].sort() : all;
  const vectors:import('./content/inline-svg.ts').Vectors=new Map();
  for (const entry of selected) {
    let cached=dev?.old.get(entry);
    if (cached?.result.screen && rules.get(cached.result.screen.provider)?.file &&
        !cached.deps.has(rules.get(cached.result.screen.provider)!.file)) cached=undefined;
    if (!cached || [...cached.deps].some(file=>dev!.changes.has(file))) {
      const start=performance.now(),deps=new Set<string>(),local:Vectors=new Map();
      const result=compileScreen(root,entry,rules,local,deps);
      cached={result,vectors:local,deps};
      if(dev) { dev.rebuilt.push(entry); dev.ms+=performance.now()-start; }
    }
    dev?.next.set(entry,cached);
    for (const [key,v] of cached.vectors) {
      if (!vectors.has(key) && vectors.size>=96) {
        diagnostics.push({...v.loc,code:'ART_SIZE',severity:'error',message:'内联 SVG 超出 96 项'});
        break;
      }
      vectors.set(key,v);
    }
    const {result}=cached;
    diagnostics.push(...result.diagnostics);
    if (!result.screen || !result.provider) {
      if (!result.diagnostics.some(d => d.severity === 'error'))
        throw new ToolError('missing_compilation', '未生成完整的屏幕定义 ' + entry, EXIT.RUNTIME);
      continue;
    }
    const id = result.screen.id;
    if (result.screen.matchRarity && compiled.some(c=>c.screen.matchRarity===result.screen!.matchRarity))
      diagnostics.push({code:'DUPLICATE_TOOLTIP',severity:'error',file:entry,line:1,column:1,message:'稀有度模板重复'});
    const normalized = id.toLowerCase();
    if (names.has(normalized)) {
      diagnostics.push({ code: 'DUPLICATE_SCREEN', severity: 'error', file: entry, line: 1, column: 1, node: id,
        message: '与 ' + names.get(normalized) + ' 的文件名冲突', hint: 'Screen id 必须唯一，避免只改大小写' });
    }
    names.set(normalized, entry);
    compiled.push({ ...result, screen: result.screen, provider: result.provider, entry });
  }
  let players:ReturnType<typeof compilePlayers>|undefined;
  let art:Art[]=[];
  try { art=compileArt(root,write,vectors); if (!patterns) { players=compilePlayers(root); art.push(...compileModels(root,write)); } }
  catch (e) {
    if (!(e instanceof CompileError)) throw e;
    diagnostics.push(e.diagnostic);
  }
  if (!patterns && !diagnostics.some(d=>d.severity==='error')) {
    const resolver=textures(path.join(root,'assets'),art);
    for (const c of compiled) for (const ref of c.assets??[]) {
      if (!ref.id || !(ref.background || ref.kind==='textures' && ref.id.startsWith('art/'))) continue;
      if (!resolver.has(ref.id)) diagnostics.push({...ref,severity:'error',code:'MISSING_ASSET',message:'缺少贴图 '+ref.id,
        hint:'检查 assets/textures 或 assets/art/art.json'});
    }
  }
  if (!patterns) stagingReferences(root,assets,players,timelines,diagnostics);
  stageReferences(timelines,new Set(compiled.filter(c=>c.screen.anchor).map(c=>c.screen.id)),rules,props,diagnostics);
  return { compiled, diagnostics, art, rules, timelines, players, props, portals };
}

function run(mode: 'check' | 'build' | 'inspect' | 'preview', args: Args, env: ToolEnv,dev?:Increment): ToolOutput {
  const root = realish(path.resolve(env.cwd, args.project));
  const {compiled,diagnostics,art,rules,timelines,players,props,portals}=compileEntries(root,undefined,mode==='preview'||mode==='build',dev);
  const screens = compiled.map(({ screen, entry }) => ({ id: screen.id, provider: screen.provider, entry,
    kind:screen.host?.kind??(screen.anchor?'hud':screen.matchRarity?'tooltip':'screen') }));
  const base = { timelines:[...timelines.keys()], screens, diagnostics, ...(art.length?{art}:{}), inGameVerified: false };
  if (diagnostics.some(d => d.severity === 'error')) return { exitCode: EXIT.INVALID, data: { ok: false, status: 'invalid', ...base } };
  const success = (extra: Record<string, unknown>): ToolOutput => ({ exitCode: EXIT.OK, data: { ok: true, ...base, ...extra } });
  if (mode==='preview' && args.timeline) {
    const timeline=timelines.get(args.timeline);
    if (!timeline) throw new ToolError('timeline_id','未知时间轴 '+args.timeline,EXIT.INVALID);
    const bytes=lanes(timeline,args.tick??0);
    const image='out/content-preview/'+timeline.id+'/'+sha256(bytes)+'.png';
    writeAtomic(path.join(root,image),bytes);
    return {...success({status:'previewed',image,timeline}),imageBytes:[bytes]};
  }
  if (mode === 'check') return success({ status: 'checked' });
  function select(view: View) {
    const defaults=compiled.filter(c=>!c.screen.anchor && !c.screen.matchRarity);
    const selected = view.screen === undefined && (compiled.length===1 || defaults.length===1) ? defaults[0] ?? compiled[0] : compiled.find(c => c.screen.id === view.screen);
    if (!selected) throw new ToolError('select_screen', '请指定有效的 screen id', EXIT.USAGE, { screens });
    return selected;
  }
  function preview(view: View) {
    const { screen, provider } = select(view);
    const bound = bindScreen(screen, provider.states, view.state ?? rules.get(screen.provider)?.preview as State ?? {});
    const resolver=textures(path.join(root,'assets'),art);
    const sizes=view.sizes?.split(',') ?? [];
    if (sizes.length>6 || sizes.some(s=>!/^\d{2,4}x\d{2,4}$/.test(s) || s.split('x').some(n=>+n<64 || +n>4096)))
      throw new ToolError('invalid_sizes','最多六组 64..4096 像素宽高，如 1280x720,1920x1080',EXIT.INVALID);
    const previews=sizes.map(size=>{
      const [width,height]=size.split('x').map(Number);
      const viewport={width,height,guiScale:view.guiScale};
      const bytes=renderLayout(bound,root,viewport,resolver);
      const image='out/content-preview/'+screen.id+'/'+sha256(bytes)+'.png';
      writeAtomic(path.join(root,image),bytes);
      return {width,height,image,bytes,guiScale:view.guiScale??3,bounds:previewBounds(bound,viewport)};
    });
    if (previews.length) return {image:previews[0].image,screen:bound,bytes:previews[0].bytes,previews};
    const bytes=renderLayout(bound,root,undefined,resolver);
    const image = `out/content-preview/${screen.id}/${sha256(bytes)}.png`;
    writeAtomic(path.join(root, image), bytes);
    return { image, screen: bound, bytes, previews };
  }
  if (mode === 'build') {
    const auto=dev?.autoPreview && !args.preview && (compiled.length===1 || compiled.filter(c=>!c.screen.anchor && !c.screen.matchRarity).length===1);
    const image = args.preview || auto ? preview(args.preview??{}).image : undefined;
    const revision = keyOf({ players,portals:[...portals.values()], ...(props.length?{props}:{}), timelines:[...timelines.values()], rules:[...rules.values()].map(r=>r.pack), ...(art.length?{art:art.map(a=>[a.id,a.sha256])}:{}), screens: compiled.map(c => c.screen), maps:compiled.map(c=>c.sourceMap) });
    const sourceMaps:string[]=[];
    const files = compiled.map(({ screen, sourceMap }) => {
      const file = `out/content/${revision}/${screen.id}.${screen.anchor?'hud':screen.matchRarity?'tooltip':'screen'}.json`;
      writeJson(path.join(root, file), screen);
      const map=file+'.map.json';
      writeJson(path.join(root,map),{sha256:sha256(JSON.stringify(screen,null,2)+'\n'),nodes:sourceMap});
      sourceMaps.push(map);
      return file;
    });
    const ruleFiles=[...rules.values()].map(({pack})=>{
      const file='out/content/'+revision+'/rules/'+pack.id+'.json';
      writeJson(path.join(root,file),pack);
      return file;
    });
    const propFiles:string[]=[];
    if (props.length) {
      const file='out/content/'+revision+'/props.json';
      writeJson(path.join(root,file),props);
      propFiles.push(file);
    }
    const playerFiles:string[]=[];
    if (dev && players) {
      const file='out/content/'+revision+'/dev.players.json';
      writeJson(path.join(root,file),players);
      playerFiles.push(file);
    }
    const portalFiles=[...portals.values()].map(p=>{
      const file='out/content/'+revision+'/portals/'+p.id+'.json';
      writeJson(path.join(root,file),p);
      return file;
    });
    const timelineFiles=[...timelines.values()].map(t=>{
      const file='out/content/'+revision+'/timelines/'+t.id+'.timeline.json';
      writeJson(path.join(root,file),t);
      return file;
    });
    return success({ status: 'built', revision, files, propFiles, ruleFiles, timelineFiles, portalFiles, sourceMaps, ...(playerFiles.length?{playerFiles}:{}), ...(image ? { image } : {}) });
  }
  if (mode === 'inspect') {
    const { screen, provider, sourceMap } = select(args);
    return success({ status: 'inspected', provider, sourceMap, screen });
  }
  const { image, screen, bytes, previews } = preview(args);
  return { ...success({ status: 'previewed', screen, image, previews:previews.map(({bytes,...p})=>p),
    note: '离线布局预览使用系统字体和空槽，无法验证游戏字体、物品、交互和服务端授权。' }), imageBytes: previews.length?previews.map(p=>p.bytes):[bytes] };
}

function guide() {
  return {
    setup: '在仓库根目录使用 Node.js 24+，运行 npm ci --prefix agent。命令示例在 Bash 或 zsh 下执行。',
    files: {
      'providers/forge.json': JSON.stringify({
        states: { status: 'string', canUpgrade: 'boolean', progress: 'number' },
        actions: ['forge.upgrade'], slots: { 0: false, 1: false },
      }, null, 2),
      'src/screens/Forge.tick': `<template>
  <Screen id="forge.main" provider="forge" title="Astral Forge" inventory-x="51" inventory-y="142">
    <ItemSlot id="weapon" index="0" label="Weapon" />
    <ItemSlot id="core" index="1" label="Core" />
    <Label id="status">{{status}}</Label>
    <Button id="upgrade" @click="upgrade" :enabled="canUpgrade">Forge</Button>
  </Screen>
</template>
<style scoped>
Screen { width: 264px; height: 228px; color: #FFCC66; }
#weapon { left: 71px; top: 42px; }
#core { left: 177px; top: 42px; color: #FF9955; }
#status { left: 16px; top: 92px; width: 148px; height: 14px; }
#upgrade { left: 176px; top: 89px; width: 72px; height: 23px; }
</style>
<script setup lang="ts">
const upgrade = useAction('forge.upgrade')
</script>
`,
    },
    state: { status: 'LEGENDARY +10', canUpgrade: true, progress: 0.72 },
    examples: {
      forge: {
        commands: [
          'node agent/src/cli.ts content_check --project examples/content/forge',
          'node agent/src/cli.ts content_inspect --project examples/content/forge --screen forge.main',
          'node agent/src/cli.ts content_preview --project examples/content/forge --input examples/content/forge/tests/ready.json',
          'node agent/src/cli.ts content_preview --project examples/content/forge --input examples/content/forge/tests/forged.json',
          'node agent/src/cli.ts content_build --project examples/content/forge',
          'node agent/src/content-dev.ts --project examples/content/forge --state-file tests/ready.json',
        ],
        watch: '监听命令只在本地工作。保存后重建所有屏幕并预览选中界面，成功后原子更新 out/content-dev/current.json，失败时保留旧版。Ctrl+C 退出。',
        starlight: [
          'w=$(mktemp -d)',
          'cp -R examples/content/forge/src examples/content/forge/providers examples/content/forge/tests "$w"',
          'git -C "$w" apply < examples/content/forge/variants/starlight.patch',
          'node agent/src/cli.ts content_preview --root "$w" --project . --input "$w/tests/ready.json"',
          'node agent/src/cli.ts content_build --root "$w" --project .',
        ],
      },
      market: {
        commands: ['node agent/src/cli.ts content_build --project examples/content/market',
          'node agent/src/cli.ts content_preview --project examples/content/market --input examples/content/market/tests/catalog.json'],
        previews: ['catalog','filtered','empty','unaffordable','purchased'],
        deployment: '复制 屏幕 JSON、blueprints、textures、sounds 到测试服对应目录，安装注册 market 的 TickstageForge 插件。',
      },
      expedition: {
        trust: '仅在确认可信后执行 stage make，它以本机权限运行 TypeScript。统一静态编译使用 content_bundle，详见 content_schema --topic bundle。需要安装本地 SDK 依赖并准备战斗编译后端。',
        commands: [
          'w=$(mktemp -d)',
          './stage init "$w"',
          'cp -R examples/content/expedition/src examples/content/expedition/providers examples/content/expedition/assets examples/content/expedition/tickstage.content.json "$w"',
          './stage make "$w/src/main.ts" --repro --check --targets studio-combat --emit',
          'node agent/src/cli.ts content_build --root "$w" --project .',
        ],
      },
    },
    note: '用宿主文件工具把 files 的字符串逐一写入空目录。预览传 state。运行需另装声明了 forge 契约的服务端插件。',
  };
}

export function validateBundle(root:string) {
  return bundle(root,(dir,patterns,assets)=>compileEntries(dir,patterns,false,undefined,assets),true);
}

const buildBundle:ToolDef['handler']=(args,env)=>bundle(realish(path.resolve(env.cwd,args.project)),(dir,patterns,assets)=>compileEntries(dir,patterns,true,undefined,assets));
const fileArg={type:'string',minLength:1};
export const CONTENT_TOOLS: ToolDef[] = [
  {
    name:'content_font_pack',title:'生成多字重字体资源包',writes:'outputs',
    description:'从本地 TTF 生成 Minecraft 资源包及客户端 SHA-256 白名单。',
    inputSchema:schema({out:fileArg,family:{type:'string',pattern:'^[a-z0-9_-]+:[a-z0-9_-]+$'},
      regular:fileArg,medium:fileArg,semibold:fileArg,bold:fileArg},['out','family','regular']),
    handler:fontPack,
  },
  {
    name:'content_validate',title:'校验 RPG 工程资源与引用',writes:'none',inputSchema:schema({project}),
    description:'校验内容、模型、贴图与玩法引用，不发布构建产物。',
    handler:(args,env)=>validateBundle(realish(path.resolve(env.cwd,args.project))),
  },
  {
    name:'content_bundle', title:'统一编译 RPG 工程', writes:'outputs', inputSchema:schema({project}),
    description:'读取 tickstage.content.json，静态编译界面、资源和声明式玩法，生成 dist/bundle 与能力降级报告。',
    handler:buildBundle,
  },
  {
    name:'content_deploy', title:'部署受管内容包', writes:'outputs', idempotent:false,
    inputSchema:schema({project,server:{type:'string',minLength:1},dryRun:{type:'boolean'},mctProject:{type:'string',minLength:1}},['project','server']),
    description:'校验并安装已构建的 dist/bundle，仅更新本项目未被修改的文件。dryRun 预演，mctProject 触发测试服重载。',
    handler:deploy,
  },
  {
    name: 'content_schema', title: '查询 .tick 组件和样式', writes: 'none',
    description: '查看屏幕模板支持的标签、属性、CSS 子集、类型契约和开发步骤。可指定单个 component 或使用 topic=guide 获取可运行的文件和预览状态。',
    inputSchema: schema({ topic: { enum: ['guide', 'schema','bundle','art','rules','motion','svg','props','timelines'] }, component: { enum: Object.keys(COMPONENTS) } }, []),
    handler: ({ topic, component }) => ({ exitCode: EXIT.OK, data: {
      ...(topic==='props'?{props:bundleGuide.props}:topic==='timelines'?{timelines:bundleGuide.timelines}:topic==='rules'?{rules:bundleGuide.rules}:topic === 'art' ? {art:artGuide} : topic === 'guide' ? guide() : topic === 'bundle' ? {bundle:bundleGuide} : {}),
      virtualList:'ScrollList virtual row-height="18" overscan="2" 使用一个带 :key 的 v-for 子节点，过滤请用 computed。',
      motion:motionGuide,svg:'Svg width/height 为烘焙像素，支持静态 prop、var(--token)、v-for 和 :属性',ok: true, version: 2, versions: [1,2], richExample: "examples/content/armory", components: component ? { [component]: COMPONENTS[component] } : COMPONENTS,
      themes:{names:['fantasy','pixel','modern'],usage:'在 tickstage.content.json 设置 theme，使用 theme/window、theme/panel、theme/slot、theme/rarity_frame、theme/btn_normal、theme/btn_hover 和 theme/btn_disabled。参考 expedition/src/components。',slice:'border-image-slice 支持一个或上右下左四个整数。background-repeat 支持 repeat 和 stretch。单控件超过 4096 块时退回拉伸。',text:'white-space: normal 启用换行，nowrap 可配 text-overflow: clip 或 ellipsis。guiScale 1–4 配合 sizes 输出预览 GUI 坐标。'},
      css: { properties: CSS_PROPERTIES, selectors: ['tag', '.class', '#id', ':root', '*', ':hover', ':active', ':disabled'],
        layout: ['flex','grid'], units: '整数 GUI px，子节点宽高可用 %，min/max-width/height 使用整数 px', color: '#RRGGBB 或 #AARRGGBB 背景和边框',
        gradient: 'background / border-gradient: linear-gradient(135deg, #112233, #445566, #778899)，两到三色，共用 CSS 角度 ±360deg',
        glass:'backdrop-filter: blur(0..32px)、hairline-width: 0..32px、inner-border-color、glow-color、glow-radius: 0..64px、iridescence: 0..1',
        typography:'font-size: (0,256]px、font-family: "minecraft:default"、letter-spacing: -8..64px、font-weight: normal/bold/100..900，步长 100，动态 fontWeight 同步 bold（600 起）',
        transform:'独立叶控件 scale(.25..4) 居中缩放并对尺寸取整，skew(10deg, -3deg) 转为剪切系数 ±0.8。按钮逆变换命中，包围盒防重叠。', keyframes: ['fade-in','slide-up','scale-in','pulse'],
        states: {hover:['background-image','background','color','border-color','transform: scale()'],active:'颜色和 scale',disabled:'opacity、background-image'},
        decoration:'border-gradient-end、corner-color、shadow-color 使用 #RRGGBB 或 #AARRGGBB。corner-size、shadow-spread 为 0..16px，shadow-offset-x/y 为 -16..16px。',
        sound:'hover-sound、click-sound 使用 sounds 资源名，带命名空间时加引号。none 表示静音。',
        transition:'all 160ms ease-in-out', animation:'fade-in 500ms ease-out', variables: 'var(--accent)' },
      rich: { root:'<Screen version="2" modal>', limits:{widgets:64, inputs:16, inputBytes:256, models:8},
        image:'assets/textures/<src>.png', model:'assets/blueprints/<model-id>.bbmodel',
        scroll:'content-height 单位为 px，子节点坐标相对内容区，禁止嵌套滚动区',
        deployment:'content_build 生成屏幕 JSON 和 out/art 和 out/theme 贴图。使用 content_bundle 打包屏幕、生成贴图和本地资源，再用 content_deploy 部署。' },
      reactive: {
        components:'const props = defineProps<{ title: string }>() 或 const { count = 1 } = defineProps<{ count?: number }>()。支持 withDefaults 和 :count 表达式。<slot/>、<slot name="header"/> 对应 <template #header>。局部状态按静态实例隔离，列表组件按调用点和稳定 key 隔离 ref。删除或 v-if 销毁，v-show 隐藏保留。上限 256 个有状态列表实例、1024 个局部值。示例见 examples/content/gallery。',
        example:'examples/content/market', script:["const tab = ref('all')","const visible = computed(() => items.filter(i => tab === 'all' || i.category === tab))","const buy = useAction('market.buy')"],
        states:{items:{type:'list',item:{type:'object',fields:{id:'string',category:'string',cost:'number'}}}},
        expressions:'只解析 AST。按声明顺序计算 computed，支持点访问、!、负号、算术、比较、&&、||、三目、lower/trim/contains/len、Math.min/max/floor/round、clamp、filter/find/count、includes/toLowerCase。列表最多 256 项，表达式深度 24，除零返回 0。',
        dynamicStyle:{fields:Object.keys(dynamicFields),syntax:':style="{ background: surface, color: accent }" 和 :class="{ dimmed: !show }"。按对象顺序合并当前 scoped 类，内联动态值最后覆盖。使用 computed 绑定主题。'},
        window:'v2 空标题加 background:transparent 或玻璃底板去框。Screen / Container 使用 anchor 和 safe-area 整数，Hud 保留原锚点。ItemSlot 可用玻璃与 hover 样式，槽位固定 18×18。Button toggle 配合 :active。',
        directives:[':class',':style','v-if','v-show','v-for="item in visible" :key="item.id"','v-model="query"',':text',':enabled',':disabled',':model',':texture',':progress',':active'],
        events:["@click=\"tab = 'blades'\"","@click=\"buy.execute({id: item.id}, {onSuccess: [audio.play('minecraft:entity.player.levelup'), effects.play('burst'), camera.shake(0.4), toast(), setRef(tab, 'all'), close()], onFailure: [toast()]})\""],
        feedback:'execute 的第二个参数或 useAction 的第二个参数声明 onSuccess/onFailure，支持调用数组和无参箭头函数。toast() 使用提供方的返回消息。setRef 仅接受 ref 名和同类型字面量。',
        layout:'循环支持 Panel、div、Button、Label、Image、ProgressBar、CooldownRing、ModelView，展开后最多 8 个模型。flex 和 grid 按编译尺寸重新排列。v-if 移除位置，v-show 保留位置。输入框绑定字符串 ref。',
        preview:'在 state 中同时传 provider 数据和可选 ref 覆盖值。真实扣费、库存与动作授权由服务器复核。',
      },
      hosts:{bit:19,entries:['WorldPanel','Radial','Toast','Overlay'],
        anchor:'WorldPanel 使用 anchor="x y z" 或 entity 加相对偏移。默认朝向相机，yaw 固定角度，interactive 启用准星点击。',
        input:'Radial 按住 V，释放确认，Esc 取消。Overlay 内可放一个 TimingBar，用 G 发起判定，key 可改为单个字母或数字。',
        lifetime:'ttl 单位为 tick，Toast 默认 80，按 priority 降序显示三个，dedupe 相同则替换。',
        example:'examples/content/expedition/src/screens/Board.tick',tests:['radialSelect','timingPress']},
      overlays:{entries:['src/hud','src/tooltips'],anchors,rarities,tooltipProvider,tooltipLimits:{stats:8,details:12,compareDepth:1},
        uniforms:{float:['uTime','uProgress','uIntensity','uHover','uPress'],vec2:['uResolution','uMouse'],vec4:['uColor'],sampler2D:['uTex']},
        shader:'声明 uTex 时处理输入纹理，未声明时叠加装饰层。uColor 读取组件文字颜色，uMouse 使用控件局部归一化坐标。',
        offsets:'相对锚点的有符号 GUI px，向右、向下为正',sizes:'1280x720,1920x1080'},
      entry: 'src/screens/**/*.tick', example: 'examples/content/forge',
      provider: { path: 'providers/<provider>.json', example: { states: { canUpgrade: 'boolean' }, actions: ['forge.upgrade'] } },
      bindings: { script: "const upgrade = useAction('forge.upgrade')", button: '<Button id="upgrade" @click="upgrade" :enabled="canUpgrade">Forge</Button>' },
      liveTest:{example:'examples/content/market/tests/market.test.json',selectors:'使用 #id，循环实例使用 #id:键长度:键。inventory.0 到 inventory.8 对应快捷栏。',
        setup:'将 content_build 的 sourceMaps 选配复制到 content 目录以定位源码。在隔离服开启 inspector.enabled，使用新角色并准备 20 个金锭。测试文件可包含控制台命令，请先核对内容。',
        command:'node agent/src/cli.ts content_test --project examples/content/market --test tests/market.test.json --mct-project <目录> --player <玩家>'},
      workflow: ['content_check', 'content_inspect', 'content_preview', 'content_build','content_test'],
    } }),
  },
  {
    name: 'content_check', title: '校验 .tick 内容工程', writes: 'none', inputSchema: schema({ project }),
    description: '检查所有屏幕、布局、组件依赖、动作及状态绑定，返回源文件位置和诊断，不运行项目脚本。',
    handler: (args, env) => run('check', args, env),
  },
  {
    name: 'content_inspect', title: '检查编译布局与绑定', writes: 'none', inputSchema: schema({ project, screen }),
    description: '按 screen id 查询编译后的组件坐标、状态引用、动作契约和源文件位置，非在线客户端。',
    handler: (args, env) => run('inspect', args, env),
  },
  {
    name: 'content_preview', title: '按状态预览 .tick 布局', writes: 'outputs', inputSchema: schema({ project, screen, state, timeline:{type:'string'},tick:{type:'number',minimum:0,maximum:72000},sizes:{type:'string'},guiScale:{type:'integer',minimum:1,maximum:4} }),
    description: '代入 state，返回绑定后布局和离线 PNG，输出到项目 out/content-preview。不运行游戏。',
    handler: (args, env) => run('preview', args, env),
  },
  {
    name: 'content_build', title: '构建 .tick 内容包', writes: 'outputs', inputSchema: schema({ project, bundle:{type:'boolean'}, preview: schema({ screen, state }, []) }),
    description: '全项目通过后输出 out/content/<revision>/*.{screen,hud,tooltip}.json。部署时复制 files，调试时可另复制 sourceMaps。工具不部署。',
    handler: (args, env) => args.bundle ? buildBundle(args,env) : run('build', args, env),
  },
];

// Per watcher, never shared with stateless CLI/MCP calls. Promote only successful builds.
export function devCompiler(root:string,env:ToolEnv,options:{preview?:boolean;delta?:boolean}={}) {
  let rules:ReturnType<typeof compileRules>=new Map();
  let cache=new Map<string,CachedEntry>(), hashes=new Map<string,string>(), base:string|undefined;
  const dirty=new Set<string>();
  return (changes:string[],preview?:View)=>{
    const start=performance.now();
    for(const file of changes) dirty.add(path.normalize(file));
    const full=[...dirty].some(f=>f==='*'||f==='tickstage.content.json');
    const dev:Increment={autoPreview:options.preview!==false,rules:full?new Map():rules,old:full?new Map():cache,next:new Map(),changes:dirty,rebuilt:[],ms:0};
    const {data}=run('build',{project:root,preview},env,dev);
    if(!data.ok) return data;
    const built=performance.now();
    const result={...data,rebuilt:dev.rebuilt,dependencies:Object.fromEntries([...dev.next].map(([k,v])=>[k,[...v.deps]])),
      timingMs:{entries:dev.ms,buildAndPreview:built-start,delta:0}};
    function accept() { rules=dev.rules; cache=dev.next; dirty.clear(); }
    if (options.delta===false) { accept(); return result; }
    const outputs=[...data.files,...data.propFiles,...(data.playerFiles??[]),...data.sourceMaps,...data.ruleFiles,...data.timelineFiles,...data.portalFiles,
      ...(data.art??[]).map((a:Art)=>a.file)];
    const next=new Map<string,string>(),files=[];
    for(const file of outputs) {
      const name=file.replace('out/content/'+data.revision+'/','');
      const bytes=readFileSync(path.join(root,file)),hash=sha256(bytes);
      next.set(name,hash);
      if(hashes.get(name)!==hash) files.push({name,sha256:hash,bytes:bytes.length,data:bytes.toString('base64')});
    }
    const removed=[...hashes.keys()].filter(k=>!next.has(k));
    const delta='out/content-dev/delta.json';
    writeJson(path.join(root,delta),{base:base??null,revision:data.revision,files,removed});
    accept(); hashes=next; base=data.revision;
    result.timingMs.delta=performance.now()-built;
    return {...result,delta,changed:files.map(({name,bytes})=>({name,bytes})),removed};
  };
}
