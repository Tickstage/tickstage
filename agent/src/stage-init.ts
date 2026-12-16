import { cpSync, existsSync, mkdirSync, readdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { requireStage, directory } from './revisions.ts';
import { writeJson } from './util.ts';

const example = `import { model, project, tile } from '#stage'

const copper = tile('copper', [12, 12], (x, y) =>
  x === 0 || y === 0 ? '#ffcf81' : (x + y) % 5 ? '#b75628' : '#e88339')

const dial = model('dial', m => {
  const base = m.bone('base', { origin: [0, 0, 0] })
  for (let i = 0; i < 8; i++) {
    const angle = i * Math.PI / 4
    base.box('mark_' + i, {
      center: [10 * Math.cos(angle), 8, 10 * Math.sin(angle)],
      size: [3, i % 2 ? 6 : 10, 3], paint: i % 2 ? '#53dcca' : copper
    })
  }
  m.clip('turn', 40, { loop: true }).sample('base', 'rotation', [0, 40], 2,
    (_tick, u) => [0, 360 * u, 0])
}, { actions: { idle: 'turn' } })

export default project({
  id: 'first_light', models: [dial],
  fx: { orbit: { kind: 'model', bbmodel: 'models/dial.bbmodel',
    durationTicks: 40, play: [{ animation: 'turn', mode: 'loop' }] } }
})
`;

const guide = `# Tickstage

在 src/main.ts 开始创作，入口默认导出 project(...)。import 从 #stage 导入。
kit/ 是随工程保留的 SDK，接口可从 kit/index.ts 查看。自定义函数和组件放在 src/。
模型每格 16 单位，+Y 向上，默认朝 +Z。20 tick 为一秒。旋转用度数，动画写相对静止姿态的增量。
原始 bbmodel 放 assets/，在 models 中用 { id, bbmodel: 'name.bbmodel' } 引用。
手写 MM 配置请放 native/，独立于自动交付目录，切勿混装未核对的同名配置。

多机位预览用 --views front,side,top,orbit。自定义模型和特效镜头可以在 project({...}) 指定
preview: { shots: { hero: { camera: { eye: [1,3,6], target: [0,1,0], fov: 50 } } } }。
配合 --views hero。相机坐标用格。views.json 为常用参数起名，--view orbit 读取该文件，
--views orbit 则是内置环绕相机。单次最多 240 张静帧，视频使用第一个视角。
用 --against 加首版 revision 并指定相同镜头、时刻，读取 report 中的对照图与差异图。

在本目录执行以下命令（stage 指向引擎仓库的 stage 可执行文件）。

    stage make src/main.ts
    stage inspect . --view orbit
    stage inspect . --targets vanilla-fx,modelengine
    stage make src/main.ts --repro --check

make 会以本机用户权限执行代码，只运行可信作品。inspect 只读已构建的数据。
out/revisions/ 保存各版本的 project/。需要分享时可单独复制 project/，不要手改快照。
运行 stage --help 查看更多选项。
`;

export function init(root: string) {
  if (!existsSync(root)) mkdirSync(root, { recursive: true });
  requireStage(readdirSync(root).length === 0, 'not_empty', 'Choose an empty directory: ' + root);
  for (const part of ['src', 'assets', 'native']) directory(root, part);
  const sdk = path.resolve(import.meta.dirname, '../../sdk/src');
  cpSync(sdk, path.join(root, 'kit'), { recursive: true, errorOnExist: true, force: false });
  writeJson(path.join(root, 'package.json'), { private: true, type: 'module', imports: { '#stage': './kit/index.ts' } });
  writeJson(path.join(root, 'tsconfig.json'), {
    compilerOptions: { module: 'nodenext', target: 'es2023', noEmit: true, allowImportingTsExtensions: true,
      strict: true, erasableSyntaxOnly: true, verbatimModuleSyntax: true }, include: ['src', 'kit'],
  });
  writeJson(path.join(root, 'views.json'), { orbit: { fx: 'orbit', ticks: [0, 6, 12, 18, 24], views: ['front', 'top'] } });
  writeFileSync(path.join(root, 'src/main.ts'), example);
  writeFileSync(path.join(root, 'README.md'), guide);
  writeFileSync(path.join(root, '.gitignore'), 'out/\nnode_modules/\n');
  return { ok: true, root, entry: path.join(root, 'src/main.ts'), guide: path.join(root, 'README.md') };
}
