import path from 'node:path';
import { readFileSync,statSync } from 'node:fs';
import type { ToolDef } from '../tools.ts';
import { EXIT,isInside,realish,sha256,ToolError,writeAtomic,writeJson } from '../util.ts';

export const fontPack:ToolDef['handler']=(args,env)=>{
  function local(file:string) {
    const abs=realish(path.resolve(env.cwd,file));
    if (env.mcp && !env.ws.roots.some(root=>isInside(abs,root))) throw new ToolError('outside_workspace','字体和输出目录须在工作区内');
    return abs;
  }
  const out=local(args.out);
  function dest(file:string) {
    const target=path.join(out,file);
    if (realish(target)!==target) throw new ToolError('font_path','输出目录不允许符号链接');
    return target;
  }
  const [ns,name]=args.family.split(':');
  const faces:Record<string,string>={},digests:Record<string,string>={};
  const files=new Map<string,Buffer>();
  for (const [key,weight] of Object.entries({regular:400,medium:500,semibold:600,bold:700})) {
    if (!args[key]) continue;
    const source=local(args[key]);
    const stat=statSync(source);
    if (!stat.isFile() || stat.size>96<<20 || !/\.ttf$/i.test(source)) throw new ToolError('font_input','需要 96 MiB 以内的 TTF',EXIT.INVALID);
    const bytes=readFileSync(source);
    if (bytes.length<12 || ![0x10000,0x74727565].includes(bytes.readUInt32BE())) throw new ToolError('font_input','无效的 TTF 文件头',EXIT.INVALID);
    const file=name+'-'+weight+'.ttf';
    faces[weight]=ns+':'+file;
    digests[weight]=sha256(bytes);
    files.set(dest('assets/'+ns+'/font/'+file),bytes);
  }
  for (const [file,bytes] of files) writeAtomic(file,bytes);
  writeJson(dest('pack.mcmeta'),{pack:{description:args.family,pack_format:34,supported_formats:[34,75],min_format:34,max_format:[75,0]}});
  writeJson(dest('assets/'+ns+'/font/'+name+'.json'),{providers:[{type:'ttf',file:faces[400],size:11,oversample:2,shift:[0,0]}]});
  writeJson(dest('assets/'+ns+'/tickstage_fonts/'+name+'.json'),{faces});
  return {exitCode:EXIT.OK,data:{ok:true,out,faces,digests,jvmArg:'-Dtickstage.fontSha256='+Object.values(digests).join(',')}};
};
