import { defineRules, defineQuest, defineMinigame } from '#stage'

const board={kind:'chat',text:'Astral Foundry',options:[
  {label:'Accept & track',action:'trail.track'},{label:'Play forging rhythm',action:'trail.forge'},
  {label:'Field guide',action:'trail.guide'},{label:'Journal',action:'trail.journal'},{label:'Market',action:'trail.market'}
]}
const notice={kind:'actionbar',text:'Expedition dispatch'}
const strike=[{op:'start',id:'forgeBeat'},{op:'caption',screen:'trail.caption',text:"=mod?'G    /    Strike gold for a perfect hit':'F    /    Strike between 41% and 59%'"}]
export default defineRules({
  id:'trail',items:{gold:{stack:'minecraft:gold_ingot'}},
  sources:{
    active:{kind:'quest',key:'anvil',field:'active'},complete:{kind:'quest',key:'anvil',field:'completed'},
    mod:{kind:'mod'},playing:{kind:'playing'},hits:{kind:'round'},grades:{kind:'grades'},score:{kind:'score'},
    note:{kind:'event',key:'message',default:'Expedition dispatch'},grade:{kind:'event',key:'grade',default:''}
  },
  state:{
    objective:"=active?'Forge strikes    '+hits+' / 3':complete?'Dispatch complete':'Strike the anvil 3 times'",
    progress:'=hits/3',grades:'=grades',reward:'=note',caption:'=note',
    button:"=active?playing?'Forging...':'Start forging':'Accept  /  Track'"
  },
  fallbacks:{
    'trail.board':board,'trail.wheel':board,'trail.tracker':notice,'trail.dispatch':notice,'trail.progress':notice,
    'trail.reward':notice,'trail.tip':notice,'trail.caption':{kind:'title',text:'Astral Foundry'}
  },
  quests:[defineQuest({
    id:'anvil',repeatable:true,hud:'trail.tracker',waypoint:{title:'Astral Foundry',at:[-5,61,11]},
    fallback:{kind:'actionbar',text:'Quest accepted'},steps:[{on:'custom',id:'finish'}],rewards:[]
  })],
  games:[defineMinigame({
    id:'forgeBeat',screen:'trail.rhythm',key:'G',period:42,rounds:3,
    zones:[[0.23,0.41,'GOOD'],[0.41,0.59,'PERFECT'],[0.59,0.77,'GOOD']],points:{PERFECT:3,GOOD:1,MISS:0},
    fallback:{kind:'bossbar',text:'Astral Foundry'},rewards:[
      {op:'advance',id:'anvil'},
      {op:'give',item:'gold',amount:'=score',if:'score>0'},
      {op:'toast',screen:'trail.reward',text:"=score>0?'Complete   /   +'+score+' gold':'Missed every strike'"},
      {op:'caption',screen:'trail.caption',text:"=mod?'V    /    Hold for the expedition wheel':'Visit the board with /playrule trail'"}
    ]
  })],
  rules:[
    {on:'command',id:'trail',actions:[{op:'open',id:'trail.wheel',if:'mod'},{op:'open',id:'trail.board'}]},
    {on:'ui',id:'trail.track',when:'!active',actions:[
      {op:'accept',id:'anvil'},{op:'toast',screen:'trail.dispatch',text:'Quest accepted'},
      {op:'caption',screen:'trail.caption',text:"=mod?'Aim at the board again to begin forging':'Select Play forging rhythm, then press F'"}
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
