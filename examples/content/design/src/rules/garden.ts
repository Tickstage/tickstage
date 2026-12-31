import { defineRules } from '#stage'

export default defineRules({
  id:'garden',
  items:{
    gold:{stack:'minecraft:gold_ingot'},
    wheat:{stack:'minecraft:wheat_seeds'},
    beet:{stack:'minecraft:beetroot_seeds'},
  },
  sources:{
    gold:{kind:'count',item:'gold'},
    free:{kind:'free'},
    redeemed:{kind:'session',key:'redeemed',default:false},
  },
  state:{coins:'=gold',claimed:'=redeemed'},
  rules:[
    {on:'ui',id:'wheat',checks:[['!redeemed','已领取'],['gold>=2','需要两个金锭'],['free>0','背包已满']],
      actions:[{op:'take',item:'gold',amount:2},{op:'give',item:'wheat'},{op:'set',target:'redeemed',value:true}]},
    {on:'ui',id:'beet',checks:[['!redeemed','已领取'],['gold>=3','需要三个金锭'],['free>0','背包已满']],
      actions:[{op:'take',item:'gold',amount:3},{op:'give',item:'beet'},{op:'set',target:'redeemed',value:true}]},
  ]
})
