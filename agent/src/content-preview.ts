import { patches, placement, textLines } from './content/preview-layout.ts';
import type { Viewport } from './content/preview-layout.ts';
import { lstatSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import type { Screen } from './content/compiler.ts';
import { EXIT, ToolError } from './util.ts';

import type { Shape } from './content/expr.ts';
import { expandWidgets, matches } from './content/evaluate.ts';

export type State = Record<string, unknown>;

export function bindScreen(screen: Screen, types: Record<string, Shape>, state: State) {
  if (screen.matchRarity && state.item && typeof state.item==='object') {
    const defaults={title:'',subtitle:'',rarity:'',badge:'',flavor:'',stats:[],details:[],detailHint:'[Shift] 详情',compareTitle:'当前装备'};
    const item={...defaults,...state.item} as Record<string,unknown>;
    const other=item.compare;
    if (other!==undefined && (!other || typeof other!=='object' || Array.isArray(other) || 'compare' in other))
      throw new ToolError('invalid_preview_state','对比卡只能嵌套一层',EXIT.INVALID);
    const compare={...defaults,...(other as Record<string,unknown>)};
    for (const card of [item,compare]) {
      if (Array.isArray(card.stats) && card.stats.length>8 || Array.isArray(card.details) && card.details.length>12)
        throw new ToolError('invalid_preview_state','属性最多 8 行，详情最多 12 行',EXIT.INVALID);
    }
    state={...state,item:{...item,compare}};
  }
  if (screen.reactive) {
    types={...types,...Object.fromEntries(Object.entries(screen.reactive.refs).map(([k,v])=>[k,typeof v as Shape]))};
    state={...screen.reactive.refs,...state};
  }
  const errors = new Map<string, string>();
  for (const [key, value] of Object.entries(state)) {
    if (!Object.hasOwn(types, key)) errors.set(key, '未知状态');
    else if (!matches(types[key],value)) errors.set(key, '应为 ' + types[key]);
  }
  function get(key: string) {
    if (!Object.hasOwn(state, key)) errors.set(key, '缺少 ' + types[key] + ' 状态');
    return state[key];
  }
  if (screen.reactive) {
    for (const key of Object.keys(types)) get(key);
    if (!errors.size) return {...screen,widgets:expandWidgets(screen,state)};
  }
  const widgets = screen.widgets.map(w => {
    const text = w.text.replace(/\{\{\s*([\w.-]+)\s*\}\}/g, (_, key) => String(get(key)));
    if (Buffer.byteLength(text) > 512) errors.set(w.id, '替换后文字超过 512 字节');
    if (w.kind === 'BUTTON') return { ...w, text, enabled: w.enabled ? get(w.enabled) === true : true };
    if (w.kind === 'BAR' || w.kind === 'RING') {
      const progress = typeof w.progress === 'string' ? Number(get(w.progress)) : w.progress!;
      if (!(progress >= 0 && progress <= 1)) errors.set(w.id, '进度应在 0 到 1 之间');
      return { ...w, text, progress };
    }
    return { ...w, text };
  });
  if (errors.size) throw new ToolError('invalid_preview_state', '请按 provider 契约补全或修正 state', EXIT.INVALID,
    { fields: Object.fromEntries(errors), expected: types });
  return { ...screen, widgets };
}

function escapeXml(text: string) {
  return text.replace(/[\x00-\x08\x0b\x0c\x0e-\x1f]/g, '')
    .replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
}

function texture(root:string,id:string,generated:boolean) {
  const names = generated ? ['out',...id.split('/')] : ['assets','textures',...id.split('/')];
  names[names.length-1] += '.png';
  let file = root;
  for (const name of names) {
    if (!name || name==='.' || name==='..' || !/^[\w.:-]+$/.test(name)) return;
    file = path.join(file,name);
    const stat = lstatSync(file,{throwIfNoEntry:false});
    if (!stat || stat.isSymbolicLink()) return;
  }
  const stat = lstatSync(file);
  if (!stat.isFile() || stat.size>(generated?16777216:4194304) || stat.size<24) return;
  const bytes = readFileSync(file);
  if (bytes.readUInt32BE(0)!==0x89504e47 || bytes.readUInt32BE(16)*bytes.readUInt32BE(20)>4194304) return;
  return bytes.toString('base64');
}

function cssColor(value:string) {
  return value.length===9 ? '#'+value.slice(3)+value.slice(1,3) : value;
}

export function renderLayout(screen: ReturnType<typeof bindScreen>,root?:string,viewport?:Viewport,
    generated:ReadonlySet<string>=new Set()): Buffer {
  const { width, height, inventory } = screen;
  const parts: string[] = [];
  function rect(x: number, y: number, w: number, h: number, fill: string, edge?: string) {
    if (w <= 0 || h <= 0) return;
    parts.push(`<rect x="${x}" y="${y}" width="${w}" height="${h}" fill="${fill}"/>`);
    if (edge) parts.push(`<rect x="${x + .5}" y="${y + .5}" width="${w - 1}" height="${h - 1}" fill="none" stroke="${edge}"/>`);
  }
  function label(x: number, y: number, value: string, color: string, center = false) {
    parts.push(`<text x="${x}" y="${y + 8}" fill="${color}" text-anchor="${center ? 'middle' : 'start'}">${escapeXml(value)}</text>`);
  }
  if (viewport) {
    const {x,y,scale,guiScale}=placement(screen,viewport);
    rect(0,0,viewport.width,viewport.height,'#172636');
    parts.push(`<g transform="scale(${guiScale}) translate(${x} ${y}) scale(${scale})">`);
  }
  if (!screen.host && !screen.anchor && !screen.matchRarity) {
    rect(0, 0, width, height, '#0c1221', '#b49262');
    rect(1, 1, width - 2, 24, '#251f32');
    parts.push('<path fill="#ffce85" d="M16 8l6 6-6 6-6-6Z"/><path fill="#0c1221" d="M16 11l3 3-3 3-3-3Z"/>');
    label(29, 10, screen.title, '#fff2d5');
    label(width - 22, 10, 'ESC', '#abb8d5', true);
    rect(12, 24, width - 24, 1, '#76544a');
  }
  const toast=screen.host?.kind==='TOAST';
  if (toast) parts.push('<g id="notice">');
  const sectors=screen.host?.kind==='RADIAL'?screen.widgets.filter(w=>w.kind==='BUTTON'):[];
  const r=Math.min(width,height)/2-4;
  for (let i=0;i<sectors.length;i++) {
    const step=Math.PI*2/sectors.length;
    const a=(i-.5)*step+.015,b=(i+.5)*step-.015;
    const point=(angle:number,d:number)=>[width/2+Math.sin(angle)*d,height/2-Math.cos(angle)*d].join(' ');
    const arc=(d:number,dir:number)=>' A '+d+' '+d+' 0 '+(b-a>Math.PI?1:0)+' '+dir+' ';
    parts.push('<path fill="'+(i?'#17263C':'#875021')+'" stroke="#DFAD6C" d="M '+point(a,r)+arc(r,1)+point(b,r)+' L '+point(b,24)+arc(24,0)+point(a,24)+' Z"/>');
  }
  const images = new Map<string,string|undefined>();
  let embedded = 0;
  const parents = new Map(screen.widgets.map(w=>[w.id,w]));
  let serial=0;
  for (const w of screen.widgets) {
    if (w.style) {
      const s = w.style, width = w.width, height = w.height, b = s.borderWidth;
      const parent = w.scrollParentId && parents.get(w.scrollParentId);
      if (sectors.length && w.kind!=='BUTTON') continue;
      const theta=sectors.indexOf(w)*Math.PI*2/sectors.length;
      const x=sectors.length?screen.width/2+r*.69*Math.sin(theta)-width/2:w.x+(parent?parent.x:0);
      const y=sectors.length?screen.height/2-r*.69*Math.cos(theta)-height/2:w.y+(parent?parent.y:0);
      const id = 'widget-'+(++serial);
      const clipId = w.kind==='SCROLL'?w.id:id;
      const opacity = s.opacity*(w.enabled===false?s.disabledOpacity:1);
      if (parent) parts.push('<g clip-path="url(#clip-'+parent.id+')">');
      if (s.shadowArgb) {
        const spread=s.shadowSpread??0, layers=Math.min(6,spread+1);
        for (let i=layers-1;i>=0;i--) {
          const d=layers===1?0:Math.round(i*spread/(layers-1));
          parts.push('<rect x="'+(x+(s.shadowOffsetX??0)-d)+'" y="'+(y+(s.shadowOffsetY??0)-d)+'" width="'+(width+2*d)+
            '" height="'+(height+2*d)+'" rx="'+(s.borderRadius+d)+'" fill="'+cssColor(s.shadowArgb)+'" opacity="'+
            opacity*2*(layers-i)/(layers*(layers+1))+'"/>');
        }
      }
      parts.push('<clipPath id="clip-'+clipId+'"><rect x="'+x+'" y="'+y+'" width="'+width+'" height="'+height+'"/></clipPath>');
      parts.push('<g opacity="'+opacity+'" clip-path="url(#clip-'+clipId+')">');
      let fill = cssColor(s.bgArgb ?? (['PANEL','BUTTON'].includes(w.kind)&&!s.bgTexture?'#1B273D':
        ['BAR','INPUT','SCROLL'].includes(w.kind)?'#080D19':'#00000000'));
      if (s.bgGradientEndArgb) {
        parts.push('<linearGradient id="'+id+'" x2="0%" y2="100%"><stop stop-color="'+fill+'"/><stop offset="1" stop-color="'+cssColor(s.bgGradientEndArgb)+'"/></linearGradient>');
        fill = 'url(#'+id+')';
      }
      let edge=cssColor(s.borderArgb??'#445570');
      if (s.borderGradientEndArgb && s.borderGradientEndArgb!=='#00000000') {
        parts.push('<linearGradient id="edge-'+id+'" x2="0%" y2="100%"><stop stop-color="'+edge+'"/><stop offset="1" stop-color="'+cssColor(s.borderGradientEndArgb)+'"/></linearGradient>');
        edge='url(#edge-'+id+')';
      }
      parts.push('<rect x="'+(x+b/2)+'" y="'+(y+b/2)+'" width="'+Math.max(0,width-b)+'" height="'+Math.max(0,height-b)+
        '" rx="'+Math.max(0,s.borderRadius-b/2)+'" fill="'+fill+'" stroke="'+edge+'" stroke-width="'+b+'"/>');
      const background=w.enabled===false?s.disabledTexture??s.bgTexture:s.bgTexture;
      const image=w.kind==='IMAGE'?w.textureAssetId:w.kind==='RING'?w.textureId:background;
      if (image) {
        if (root && !images.has(image)) images.set(image,texture(root,image,generated.has(image)));
        const data = images.get(image);
        if (data) {
          embedded += data.length;
          if (embedded>32*1024*1024) throw new ToolError('content_limit','单屏预览嵌入的图片超过 32 MiB',EXIT.INVALID);
          const aspect = background || w.fit==='STRETCH'?'none':w.fit==='COVER'?'xMidYMid slice':'xMidYMid meet';
          const tint = cssColor(w.tintArgb ?? '#FFFFFF');
          const [r,g,b,a] = (tint.slice(1)+(tint.length===7?'FF':'')).match(/../g)!.map(v=>parseInt(v,16)/255);
          if (tint!=='#FFFFFF') parts.push('<filter id="tint-'+id+'" color-interpolation-filters="sRGB"><feColorMatrix values="'+
            [r,0,0,0,0,0,g,0,0,0,0,0,b,0,0,0,0,0,a,0].join(' ')+'"/></filter>');
          const filter=tint!=='#FFFFFF'?'filter="url(#tint-'+id+')" ':'';
          if (s.nineSlice || s.repeat) {
            const png=Buffer.from(data.slice(0,32),'base64');
            const sw=png.readUInt32BE(16),sh=png.readUInt32BE(20);
            parts.push(`<defs><image id="tex-${id}" width="${sw}" height="${sh}" ${filter}xlink:href="data:image/png;base64,${data}"/></defs>`);
            for (const p of patches(width,height,sw,sh,s.nineSlice,s.repeat)) {
              const key=id+'-'+p.x+'-'+p.y;
              parts.push(`<g transform="translate(${x+p.x} ${y+p.y})"><pattern id="p-${key}" patternUnits="userSpaceOnUse" width="${p.tw}" height="${p.th}"><use xlink:href="#tex-${id}" transform="scale(${p.tw/p.sw} ${p.th/p.sh}) translate(${-p.u} ${-p.v})"/></pattern><rect width="${p.w}" height="${p.h}" fill="url(#p-${key})"/></g>`);
            }
          } else {
            const size=w.kind==='RING'?Math.max(0,Math.min(width,height)-2*w.thickness!-4):undefined;
            const dw=size??width,dh=size??height;
            parts.push(`<image x="${x+(width-dw)/2}" y="${y+(height-dh)/2}" width="${dw}" height="${dh}" preserveAspectRatio="${aspect}" ${filter}xlink:href="data:image/png;base64,${data}"/>`);
          }
        } else label(x+width/2,y+(height-9)/2,image,'#91C0CE',true);
      }
      if (s.cornerColorArgb && s.cornerSize) {
        const radius=Math.min(s.cornerSize,Math.floor(Math.min(width,height)/4));
        for (const cx of [x+radius,x+width-radius-1]) for (const cy of [y+radius,y+height-radius-1])
          for (let dy=-radius;dy<=radius;dy++) {
            const half=radius-Math.abs(dy);
            rect(cx-half,cy+dy,2*half+1,1,cssColor(s.cornerColorArgb));
          }
      }
      if (w.kind==='RING') {
        const d=Math.min(width,height),t=Math.min(d/2,w.thickness!),r=(d-t)/2,c=2*Math.PI*r;
        parts.push(`<g transform="translate(${x+width/2} ${y+height/2}) rotate(-90)" fill="none" stroke-width="${t}"><circle r="${r}" stroke="${cssColor(w.trackColorArgb!)}"/><circle r="${r}" stroke="${cssColor(w.ringColorArgb!)}" stroke-dasharray="${c*Number(w.progress)} ${c}"/></g>`);
      }
      if (w.kind==='MODEL_VIEW') {
        parts.push('<g transform="translate('+(x+width/2)+' '+(y+height/2)+')" stroke="#A2F7ED" fill="#163649" stroke-width="1">'+
          '<path d="M0 -18L17 -8V10L0 20L-17 10V-8Z M-17 -8L0 2L17 -8 M0 2V20"/></g>');
        label(x+width/2,y+height/2+23,w.modelId!+' / 3D','#ABCFDB',true);
      } else if (w.kind==='SCROLL' && w.contentHeight!>height) {
        rect(x+width-4,y,2,Math.max(8,Math.floor(height*height/w.contentHeight!)),cssColor(w.scrollBarColorArgb!));
      } else if (w.id===screen.host?.timingId) {
        rect(x+.23*width,y,.54*width,height,'#37BBAA');
        rect(x+.41*width,y,.18*width,height,'#FFCB65');
        rect(x+.46*width,y,3,height,'#FFFFFF');
      } else if (w.kind==='BAR') rect(x+b,y+b,(width-2*b)*Number(w.progress),height-2*b,w.color);
      else if (w.kind==='RING' || w.kind==='LABEL' || w.kind==='BUTTON' || w.kind==='INPUT') {
        const align = s.textAlign ?? (w.kind==='BUTTON'||w.kind==='RING'?'CENTER':'LEFT');
        const pad = w.kind==='LABEL'||w.kind==='RING'?b:5;
        const anchor = align==='CENTER'?'middle':align==='RIGHT'?'end':'start';
        const tx = x+(align==='CENTER'?width/2:align==='RIGHT'?width-pad:pad);
        const value = w.kind==='INPUT'?w.value||w.placeholder||'':w.text;
        const lines=textLines(value,width-pad*2,height,s.textOverflow);
        lines.forEach((line,i)=>parts.push('<text x="'+tx+'" y="'+(y+(height+7)/2+(i-(lines.length-1)/2)*9)+'" fill="'+w.color+'" opacity="'+(w.kind==='INPUT'&&!w.value ? .55 : 1)+
          '" text-anchor="'+anchor+'">'+escapeXml(line)+'</text>'));
      }
      parts.push('</g>');
      if (parent) parts.push('</g>');
      continue;
    }
    const { x, y, width: ww, height: hh, color } = w;
    switch (w.kind) {
      case 'PANEL': rect(x, y, ww, hh, '#1b273d', color); break;
      case 'LABEL': label(x, y + (hh - 9) / 2, w.text, color); break;
      case 'BAR':
        rect(x, y, ww, hh, '#020814');
        rect(x + 1, y + 1, Math.round(Number(w.progress) * (ww - 2)), hh - 2, color);
        break;
      case 'BUTTON': {
        const edge = w.enabled ? color : '#78ded3';
        rect(x, y, ww, hh, w.enabled ? '#392d26' : '#1d3440', edge);
        label(x + ww / 2, y + (hh - 9) / 2, w.text, edge, true);
      }
    }
  }
  for (const { x, y, label: name, color, locked } of screen.slots) {
    rect(x - 6, y - 6, 28, 28, '#111727', '#454256');
    rect(x - 4, y - 4, 24, 24, '#080d19', color);
    if (locked) rect(x + 17, y - 3, 7, 5, color);
    label(x + 8, y + 25, name, color, true);
  }
  if (inventory) for (let i = 0; i < 36; i++) {
    const x = inventory.x + i % 9 * 18, y = inventory.y + Math.floor(i / 9) * 18 + (i >= 27 ? 4 : 0);
    rect(x - 1, y - 1, 18, 18, '#111c30', i >= 27 ? '#655548' : '#34425b');
  }
  if (toast) {
    rect(4,height-3,width*.75,1,'#FFCB65');
    parts.push('</g>');
    for (let i=1;i<3;i++) parts.push('<use xlink:href="#notice" y="'+i*(height+4)+'"/>');
  }
  if (viewport) parts.push('</g>');
  const zoom = viewport?1:Math.min(3, 2048 / Math.max(width, height));
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="${viewport?.width??width}" height="${viewport?.height??(toast?height*3+8:height)}" font-family="Arial,PingFang SC,DejaVu Sans,sans-serif" font-size="9">${parts.join('')}</svg>`;
  let renderer: typeof import('@resvg/resvg-js');
  try { renderer = createRequire(import.meta.url)('@resvg/resvg-js'); }
  catch { throw new ToolError('renderer_unavailable', '请在 agent 安装适配本机的 @resvg/resvg-js 可选依赖', EXIT.RUNTIME); }
  return new renderer.Resvg(svg, { fitTo: { mode: 'zoom', value: zoom } }).render().asPng();
}
