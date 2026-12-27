import { defineRules } from '#stage'

export default defineRules({
  id:'quest',
  items:{gold:{stack:'minecraft:gold_ingot'},rod:{stack:'minecraft:blaze_rod'}},
  sources:{
    gold:{kind:'count',item:'gold'},rods:{kind:'count',item:'rod'},
    day:{kind:'day'},minutes:{kind:'minutes'},timer:{kind:'timer'},
    last:{kind:'player',key:'dispatchDay',default:''},result:{kind:'player',key:'dispatchResult',default:''}
  },
  state:{
    gold:'=gold',available:'=last!=day',status:"=last==day?result:'Ready to claim'",
    remaining:'=minutes/1440',timer:'=timer',
    quests:[
      {id:'daily',name:'01    Daily dispatch',description:'抵达远征营地，领取今日补给。',progress:1},
      {id:'forge',name:'02    Starfall',description:'星辉陨落·远古烈焰锻造重剑（神话十六阶）需要收集四枚烈焰棒。',progress:'=min(1,rods/4)'},
      {id:'vault',name:'03    The treasury',description:'Bring 48 gold ingots to the archive.',progress:'=min(1,gold/48)'}
    ]
  },
  fallbacks:{'expedition.quests':{kind:'chat',text:'Daily dispatch',options:[
    {label:'Claim 12 gold',action:'quest.resolve',params:{decision:'claim'}},
    {label:'Abandon',action:'quest.resolve',params:{decision:'abandon'}}
  ]}},
  rules:[
    {on:'command',id:'journal',actions:[{op:'open',id:'expedition.quests'}]},
    {on:'ui',id:'quest.resolve',params:{decision:'claim'},checks:[['last!=day','Already resolved']],actions:[
      {op:'give',item:'gold',amount:12},{op:'set',target:'last',value:'=day'},{op:'set',target:'result',value:'Claimed'}
    ],message:'Received 12 gold'},
    {on:'ui',id:'quest.resolve',params:{decision:'abandon'},checks:[['last!=day','Already resolved']],actions:[
      {op:'set',target:'last',value:'=day'},{op:'set',target:'result',value:'Abandoned'}
    ],message:'Dispatch abandoned'}
  ]
})
