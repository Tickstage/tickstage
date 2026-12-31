import {fail,type Where} from './source.ts';
import type {Provider} from './provider-contract.ts';
export const motionGuide={
  syntax:'motion="enter y 24 0 0 400 ease-out; hover scale 1 1.1 0 180 smooth"。每段为信号、属性、起值、终值、起止毫秒、缓动。最多 16 段。',
  signal:'enter|leave|hover|active|focus|confirmed|change:变量|state:变量|timing:approach|timing:impact|timing:grade:PERFECT|GOOD|MISS|timing:resolved:n|radial:selected:n',
  track:'x y scale rotate spin wave opacity reveal clipX number wipe sweep arc ripple'.split(' '),
  easing:['linear','smooth','ease-out']
};
export function motion(raw:string,loc:Where,provider:Provider) {
  const parts=raw.split(';').filter(s=>s.trim());
  if (!parts.length||parts.length>16) fail(loc,'UI_MOTION','需要 1..16 条轨道');
  return parts.map(part=>{
    const [signal,track,a,b,t,u,easing='linear',...rest]=part.trim().split(/\s+/);
    const state=signal.startsWith('state:')?provider.states[signal.slice(6)]:undefined;
    if (track==='number' && state!=='number') fail(loc,'UI_MOTION','number 需要数值状态');
    if (!(state==='number'||state==='boolean'||/^(enter|leave|hover|active|focus|confirmed|change:[a-zA-Z_]\w{0,47}|timing:(approach|impact|grade:(PERFECT|GOOD|MISS)|resolved:([0-9]|[1-5]\d|6[0-4]))|radial:selected:([0-9]|1[01]))$/.test(signal)) ||
        !motionGuide.track.includes(track)||!motionGuide.easing.includes(easing)||rest.length||
        ![a,b].every(n=>Number.isFinite(+n)&&Math.abs(+n)<=16384)||![t,u].every(n=>Number.isInteger(+n))||+t<0||+u<=+t||+u>60000)
      fail(loc,'UI_MOTION','无效轨道 '+part);
    return {signal,track,from:+a,to:+b,range:[+t,+u],easing};
  });
}
