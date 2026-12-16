import { tile } from '#stage'

// 每个台阶只取同一块大纹理的一段，宝石的星芒跨越切面。
export const ivory='#fffed3'
export const gold=tile('sun_metal',[12,6],(x,y)=>{
  const band=['#fff9bb','#ffd576','#f7a849','#d36a3d','#943d45','#502245']
  return band[(x===2||x===9)&&y>0?y-1:y]
})
export const ink=tile('nightglass',[8,8],(x,y)=>
  !x||!y?'#695190':x===7||y===7?'#110f34':(x+y)%5?'#211944':'#3a2e66')
export const railFace=tile('zodiac',[28,7],(x,y)=>{
  if(y===0||y===6) return y?'#b85a43':'#ffdf83'
  if(x===0||x===27) return '#8d4a55'
  if(y===3 && (x===5||x===22)) return '#7afffa'
  if(Math.abs(x-13.5)+Math.abs(y-3)===2.5)return '#c88052'
  return y===1?'#563466':'#19173e'
})
export const well=tile('tidepool',[14,14],(x,y)=>{
  const r=Math.max(Math.abs(6.5-x),Math.abs(6.5-y))
  if(r===6.5) return '#582655'
  if(r===5.5) return x+y<14?'#ffe398':'#b65849'
  if(r===4.5) return '#22193f'
  return Math.abs(x-6.5)+Math.abs(y-6.5)<4?'#ffffe2':'#44cce6'
})
export const sun=tile('heartbeat',[28,36],(x,y)=>{
  const a=Math.abs(x-13.5), b=Math.abs(y-17.5)
  if(a+b<4||a*b<4.5) return '#ffffed'
  if(a+b<6||a*b<9) return '#ffef88'
  if(a+b<9) return y<18?'#ffcc4d':'#ff8e3a'
  if(a+b===10) return '#ffeda4'
  if(x<14) return y<18?(x<6?'#ffe17c':'#ffb33e'):(a*1.6>b?'#ff7633':'#f7445d')
  return y<18?(a*1.2>b?'#f74957':'#ff853a'):(a>b?'#aa2758':'#dc2b65')
})
export const blades=[false,true].map(short=>tile(short?'amethyst':'glacial',[17,42],(x,y)=>{
  const c=short
    ?['#281659','#5725a3','#9140ed','#c682ff','#ffaefa','#fff4ff']
    :['#102566','#064b88','#008fb5','#00ded8','#74fff1','#f1fff9']
  const u=Math.abs(x-8),v=y-(short?27:26)
  const rune=u+Math.abs(v)
  if(rune<=2||rune===6) return c[5]
  if(rune<6) return c[1]
  if(!u&&y<37) return c[5]
  if(u===1 && y<23) return c[4]
  if(y>36) return c[u===1?3:0]
  if(y===34-u||y===35-u) return c[4]
  const edge=y<5?1:y<11?2:y<16?4:y<22?6:y<32?8:y<37?6:3
  if(u>=edge) return c[x<8?4:0]
  if((y+u*2)%19<2) return c[x<8?4:3]
  return c[x<8?(y>u*3+10?3:2):(y>u*3+10?1:2)]
}))

// 收拢时朝前的窄截面排成六角锁，亮边之间留一条深色凹槽。
export const bevel=[false,true].map(short=>tile(short?'dusk_cut':'foam_cut',[13,5],(x,y)=>{
  const u=Math.abs(x-6)
  if(u+y===4||u<1)return '#ffffed'
  if(y===0||y===4)return short?'#5b2995':'#174077'
  if(y===1||u+y===6)return short?'#ffbeff':'#77fff3'
  return short?'#a357ef':'#15b7c9'
}))
