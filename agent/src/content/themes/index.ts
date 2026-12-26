import { lstatSync } from 'node:fs';
import path from 'node:path';
import { fail, projectReader } from '../source.ts';

export const themes=['fantasy','pixel','modern'] as const;
export type Theme=typeof themes[number];
const palettes={
  fantasy:{
    window:'#100F1C',panel:'#211C2A',well:'#0E101D',edge:'#AB753D',headline:'#F8C979',accent:'#61F7E2',
    ink:'#FFF1D4',muted:'#D0B99C',button:'#703919',hover:'#AF6127',disabled:'#382C2A',
    stroke:'1px',radius:'4px','disabled-opacity':'0.77',
  },
  pixel:{
    window:'#332322',panel:'#ECD39B',well:'#D7B67E',edge:'#583723',headline:'#FFD878',accent:'#66F9A6',
    ink:'#39271C',muted:'#674328',button:'#186747',hover:'#1D9060',disabled:'#564736',
    stroke:'2px',radius:'0px','disabled-opacity':'0.88',
  },
  modern:{
    window:'#0C1428',panel:'#16223F',well:'#0A1227',edge:'#435786',headline:'#A8B4FF',accent:'#73EEFF',
    ink:'#EEF6FF',muted:'#A1B6D7',button:'#414BB6',hover:'#5E69E4',disabled:'#283555',
    stroke:'1px',radius:'5px','disabled-opacity':'0.72',
  },
} as const;

export function projectTheme(root:string) {
  const file='tickstage.content.json', loc={file,line:1,column:1};
  if (!lstatSync(path.join(root,file),{throwIfNoEntry:false})) return;
  const src=projectReader(root)(file,loc);
  let name;
  try { name=JSON.parse(src.text)?.theme; }
  catch { fail(loc,'PROJECT_JSON','项目清单 JSON 无效'); }
  if (name===undefined) return;
  if (!themes.includes(name)) fail(loc,'UI_THEME','未知主题，请选择 fantasy、pixel 或 modern');
  return name as Theme;
}

export function tokens(theme:Theme) {
  return {...palettes[theme],gap:'4px','on-window':'#F5F4FF','on-button':'#FFFFFF',
    'on-accent':theme==='pixel'?'#136340':palettes[theme].accent};
}

export function themeArt(name:Theme) {
  const fills={window:'window',panel:'panel',btn_normal:'button',btn_hover:'hover',btn_disabled:'disabled',
    slot:'well',rarity_frame:'well'};
  return Object.entries(fills).map(([key,token])=>{
    const fill='var(--'+token+')';
    const edge=key==='window'||key==='rarity_frame'?'var(--headline)':key==='btn_hover'?'var(--accent)':'var(--edge)';
    const button=key.startsWith('btn_');
    const rect=(inset:number,color:string,radius=0,stroke='none')=>
      `<rect x="${inset}" y="${inset}" width="${40-2*inset}" height="${40-2*inset}" rx="${radius}" fill="${color}" stroke="${stroke}"/>`;
    let body='';
    if (name==='pixel') {
      body=`<path fill="#180F14" d="M4 0H36V2H38V4H40V36H38V38H36V40H4V38H2V36H0V4H2V2H4Z"/>
        ${rect(2,fill)}<path fill="${button?'#79D89B':'#FFEDBD'}" d="M4 2H36V4H6V36H2V4H4Z"/>
        <path fill="#000" opacity=".42" d="M36 4H38V36H36V38H4V34H36Z"/>
        <path fill="${edge}" d="M2 2H6V6H2ZM34 2H38V6H34ZM2 34H6V38H2ZM34 34H38V38H34Z"/>`;
      if (key==='panel') body+='<path fill="#AB7741" opacity=".18" d="M9 13h4v2H9zM25 23h6v2h-6zM18 30h2v2h-2z"/>';
    } else if (name==='modern') {
      body=`${rect(.5,fill,button?5:7,key==='window'?'var(--accent)':edge)}
        <path d="M7 1.5H33" stroke="#FFF" opacity=".19"/>`;
      if (key==='window') body+='<path d="M1 9V31" stroke="var(--accent)" stroke-width="2"/>';
    } else {
      body=`<defs><linearGradient id="metal" x2="0" y2="1"><stop stop-color="#FFE5A2"/><stop offset=".4" stop-color="${edge}"/><stop offset="1" stop-color="#77411F"/></linearGradient></defs>
        ${rect(0,'#0B0912',4)}${rect(1.5,fill,3,'url(#metal)')}${rect(3.5,'none',2,'#573929')}
        <path d="M5 5H35" stroke="#FFDBA9" opacity=".16"/>`;
      if (!button) for (const angle of [0,90,180,270]) body+=`<g transform="rotate(${angle} 20 20)">
        <path d="M0 10L1 1L10 0L7 3L4 4L3 7Z" fill="url(#metal)"/><path d="M2 8L8 2M5 9L9 5" stroke="${edge}"/>
        <path d="M3 5L5 3L7 5L5 7Z" fill="var(--accent)"/></g>`;
    }
    return {id:'theme/'+key,svg:'<svg viewBox="0 0 40 40">'+body+'</svg>'};
  });
}
