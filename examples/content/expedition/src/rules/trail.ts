import { defineRules, defineQuest, defineMinigame } from '#stage'

const strike=[{op:'start',id:'forgeBeat'},{op:'caption',screen:'trail.caption',text:'G    /    Strike gold for a perfect hit'}]
export default defineRules({
  id:'trail',items:{gold:{stack:'minecraft:gold_ingot'}},
  sources:{
    active:{kind:'quest',key:'anvil',field:'active'},complete:{kind:'quest',key:'anvil',field:'completed'},
    playing:{kind:'playing'},hits:{kind:'round'},grades:{kind:'grades'},score:{kind:'score'},
    note:{kind:'event',key:'message',default:'Expedition dispatch'},grade:{kind:'event',key:'grade',default:''}
  },
  state:{
    objective:"=active?'Forge strikes    '+hits+' / 3':complete?'Dispatch complete':'Strike the anvil 3 times'",
    progress:'=hits/3',grades:'=grades',reward:'=note',caption:'=note',
    button:"=active?playing?'Forging...':'Start forging':'Accept  /  Track'"
  },
  quests:[defineQuest({
    id:'anvil',repeatable:true,hud:'trail.tracker',waypoint:{title:'Astral Foundry',at:[-5,61,11]},
    steps:[{on:'custom',id:'finish'}],rewards:[]
  })],
  games:[defineMinigame({
    id:'forgeBeat',screen:'trail.rhythm',key:'G',period:42,rounds:3,
    zones:[[0.23,0.41,'GOOD'],[0.41,0.59,'PERFECT'],[0.59,0.77,'GOOD']],points:{PERFECT:3,GOOD:1,MISS:0},
    rewards:[
      {op:'advance',id:'anvil'},
      {op:'give',item:'gold',amount:'=score',if:'score>0'},
      {op:'toast',screen:'trail.reward',text:"=score>0?'Complete   /   +'+score+' gold':'Missed every strike'"},
      {op:'caption',screen:'trail.caption',text:'V    /    Hold for the expedition wheel'}
    ]
  })],
  rules:[
    {on:'command',id:'trail',actions:[{op:'open',id:'trail.wheel'},{op:'open',id:'trail.board'}]},
    {on:'ui',id:'trail.track',when:'!active',actions:[
      {op:'accept',id:'anvil'},{op:'toast',screen:'trail.dispatch',text:'Quest accepted'},
      {op:'caption',screen:'trail.caption',text:'Aim at the board again to begin forging'}
    ]},
    {on:'ui',id:'trail.track',when:'active',actions:strike},
    {on:'ui',id:'trail.forge',checks:[['active','Accept first']],actions:strike},
    {on:'ui',id:'trail.guide',actions:[
      {op:'caption',screen:'trail.caption',text:'Follow the brass beacon to the Astral Foundry'},
      {op:'toast',screen:'trail.tip',text:'Field guide updated'}
    ]},
    {on:'ui',id:'trail.journal',actions:[{op:'open',id:'expedition.quests'}]},
    {on:'ui',id:'trail.market',actions:[{op:'open',id:'market.main'}]},
    {on:'round',id:'forgeBeat',actions:[{op:'toast',screen:'trail.progress',text:"='Strike '+hits+'   /   '+grade"}]}
  ]
})
