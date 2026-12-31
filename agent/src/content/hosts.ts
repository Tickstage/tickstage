import type { Where } from './source.ts';
import { fail } from './source.ts';

export const hosts = ['WorldPanel','Radial','Toast','Overlay'];
const kinds:Record<string,string>={WorldPanel:'WORLD_PANEL',Radial:'RADIAL',Toast:'TOAST',Overlay:'OVERLAY'};

export function hostSpec(root:{attrs:Record<string,string>;tag:string;loc:Where},timingId:string) {
  const {attrs:a,tag,loc}=root;
  const invalid=(field:string):never=>fail(loc,'UI_HOST','无效宿主属性 '+field);
  const number=(key:string,value:number,min:number,max:number,integer=true)=>{
    const raw=a[key]??String(value);
    if (!/^-?\d*\.?\d+$/.test(raw) || +raw<min || +raw>max || integer && !Number.isInteger(+raw)) invalid(key);
    return +raw;
  };
  const [x,y,z,...extra]=(a.anchor??'0 0 0').trim().split(/\s+/).map(Number);
  if (extra.length || [x,y,z].some(v=>!Number.isFinite(v)||Math.abs(v)>3e7)) invalid('anchor');
  if (tag==='WorldPanel' && !a.anchor && !a.entity) invalid('anchor');
  if (a.interactive!==undefined && !['','true','false'].includes(a.interactive)) invalid('interactive');
  if (a.dedupe && Buffer.byteLength(a.dedupe)>128) invalid('dedupe');
  const input=tag==='Radial'?'HOLD':timingId?'PRESS':'interactive' in a && a.interactive!=='false'?'CROSSHAIR':'NONE';
  const key=a.key??(tag==='Radial'?'V':'G');
  if (!/^[a-zA-Z0-9]$/.test(key)) invalid('key');
  return {kind:kinds[tag],input,ttl:number('ttl',tag==='Toast'?80:0,tag==='Toast'?1:0,1728000),
    priority:number('priority',0,-1000,1000),dedupe:a.dedupe??'',key:input==='PRESS'||input==='HOLD'?key.toUpperCase().charCodeAt(0):-1,
    entity:number('entity',-1,-1,2147483647),x,y,z,billboard:!('yaw' in a),yaw:number('yaw',0,-360,360,false),
    scale:number('scale',.016,.001,1,false),distance:number('distance',32,1,256,false),timingId};
}
