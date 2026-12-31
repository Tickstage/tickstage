import { defineRules, defineMinigame } from '#stage'
export default defineRules({
  id:'foundry',slots:{'0':false},items:{gem:{stack:'minecraft:amethyst_shard'}},
  sources:{amount:{kind:'count',slot:0,item:'gem'},results:{kind:'grades'},completed:{kind:'round'}},
  state:{grades:'=results',rounds:'=completed'},
  games:[defineMinigame({
    id:'weave',screen:'cadence',mode:'RING',key:'G',rounds:3,period:36,easing:'SMOOTH',
    zones:[[0.18,0.42,'GOOD'],[0.42,0.58,'PERFECT'],[0.58,0.82,'GOOD']],
    points:{PERFECT:2,GOOD:1,MISS:0},rewards:[]
  })],
  rules:[{on:'slot',id:'slot0',when:'amount > 0',actions:[{op:'start',id:'weave'},{op:'close'}]}]
})
