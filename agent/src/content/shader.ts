import { lstatSync,readdirSync } from 'node:fs';
import path from 'node:path';
import { fail,projectReader } from './source.ts';

export function validateShader(file:string,source:string) {
  const invalid=(at:number,reason:string):never=>{
    const prefix=source.slice(0,at);
    fail({file,line:prefix.split('\n').length,column:at-prefix.lastIndexOf('\n')},'GLSL_INVALID',reason);
  };
  if (Buffer.byteLength(source)>16384) invalid(0,'着色器超过 16 KiB');
  const code=source.replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g,s=>s.replace(/[^\n]/g,' '))
    .replace(/^[ \t]*#version[ \t]+(?:150|330)(?:[ \t]+core)?[ \t]*\r?$/gm,s=>' '.repeat(s.length));
  const banned=/#|\\|\b(?:for|while|do|discard|buffer|shared|layout|atomic\w*|image\w*|[iu]image\w*|barrier|memoryBarrier\w*|gl_FragDepth|gl_SampleMask|subroutine|coherent|volatile)\b/.exec(code);
  if (banned) invalid(banned.index,'禁用的 GLSL 标记 '+banned[0]);
  for (const m of code.matchAll(/\buniform\b/g)) {
    if (!/^uniform\s+(?:float\s+u(?:Time|Progress|Intensity|Hover|Press)|vec2\s+u(?:Resolution|Mouse)|vec4\s+uColor|sampler2D\s+uTex)\s*;/.test(code.slice(m.index)))
      invalid(m.index,'uniform 名称或类型未授权');
  }
  if (!/\bvoid\s+main\s*\(\s*(?:void)?\s*\)/.test(code)) invalid(0,'缺少 main');
}

export function checkShaders(root:string,assets='assets') {
  const entry={file:'tickstage.content.json',line:1,column:1};
  const folder=path.join(root,assets,'shaders');
  const dir=lstatSync(folder,{throwIfNoEntry:false});
  if (!dir) return;
  if (!dir.isDirectory()) fail(entry,'GLSL_INVALID','着色器目录不能是链接');
  const files=readdirSync(folder).sort();
  if (files.length>64) fail(entry,'GLSL_INVALID','着色器数量超过 64');
  const read=projectReader(root);
  for (const name of files) {
    const file=assets+'/shaders/'+name,at={file,line:1,column:1};
    if (!/^[a-zA-Z_][\w.-]{0,47}\.fsh$/.test(name)) fail(at,'GLSL_INVALID','着色器文件名无效');
    if (lstatSync(path.join(folder,name)).size>16384) fail(at,'GLSL_INVALID','着色器超过 16 KiB');
    validateShader(file,read(file,entry).text);
  }
}
