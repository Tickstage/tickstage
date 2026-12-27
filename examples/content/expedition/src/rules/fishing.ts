import { defineRules, defineMinigame, defineQuest } from '#stage'

export default defineRules({
  id:'lagoon',items:{pearl:{stack:'minecraft:ender_pearl'},shell:{stack:'minecraft:nautilus_shell'}},
  sources:{
    balance:{kind:'formatted'},score:{kind:'score'},grades:{kind:'grades'},
    active:{kind:'quest',key:'catch',field:'active'},ready:{kind:'quest',key:'catch',field:'ready'},
    note:{kind:'event',key:'message',default:'Catch the tide'}
  },
  state:{wallet:'=balance',grades:'=grades',notice:'=note'},
  fallbacks:{'lagoon.receipt':{kind:'title',text:"=note+'   /   '+balance"}},
  quests:[defineQuest({
    id:'catch',repeatable:true,cooldown:86400,steps:[{on:'score',id:'cast',count:2}],
    fallback:{kind:'actionbar',text:'Daily catch   /   Score 2 points'},
    rewards:[{op:'weighted',choices:[
      {weight:3,actions:[{op:'give',item:'pearl'}]},
      {weight:1,actions:[{op:'give',item:'shell'}]}
    ]}]
  })],
  games:[defineMinigame({
    id:'cast',screen:'lagoon.cast',key:'G',rounds:2,period:38,easing:'SMOOTH',
    zones:[[0.1,0.32,'GOOD'],[0.32,0.68,'PERFECT'],[0.68,0.9,'GOOD']],
    points:{PERFECT:2,GOOD:1,MISS:0},fallback:{kind:'bossbar',text:'Moonlit Lagoon'},
    rewards:[
      {op:'credit',amount:5,if:'score>0'},
      {op:'sound',value:'entity.experience_orb.pickup',if:'score>0'},
      {op:'caption',screen:'lagoon.receipt',text:"=score>0?'CATCH LANDED':'TRY AGAIN'"}
    ]
  })],
  rules:[{on:'command',id:'fish',actions:[
    {op:'accept',id:'catch',if:'!active && ready'},{op:'start',id:'cast'}
  ]}]
})
