import { defineRules, defineQuest } from '#stage'

export default defineRules({
  id:'harbor',
  items:{gem:{stack:'minecraft:amethyst_shard'},quartz:{stack:'minecraft:quartz'},prism:{stack:'minecraft:prismarine_shard'}},
  sources:{
    cash:{kind:'currency'}, bought:{kind:'session',key:'bought',default:false},
    wear:{kind:'wardrobe.slot',key:'head'}, known:{kind:'wardrobe.unlocked',key:'crown'},
    charge:{kind:'global',key:'harborCharge',default:0.48},
    target:{kind:'player',key:'harborTarget',default:0.76},
    notice:{kind:'player',key:'harborNotice',default:'完美格挡'},
    joined:{kind:'quest',key:'patrol',field:'active'}
  },
  state:{catalog:['紫水晶碎片','石英','海晶碎片'],coins:'=cash',paid:'=bought',wearing:"=wear == 'crown'",power:'=Math.min(1,charge)',progress:'=target',message:'=notice',accepted:'=joined'},
  quests:[defineQuest({id:'patrol',repeatable:true,hud:'pin',steps:[{on:'ui',id:'buy'}],rewards:[{op:'credit',amount:2}]})],
  rules:[
    {on:'model',id:'inspectCrystal',actions:[{op:'timeline.play',id:'crystal'}]},
    {on:'admin',id:'demoFunds',actions:[{op:'credit',amount:36,currency:'builtin'}]},
    {on:'command',id:'harbor',actions:[{op:'hud',id:'harborHud'},{op:'open',id:'compass'},{op:'open',id:'contract'}]},
    {on:'command',id:'display',actions:[{op:'hud',id:'guard'},{op:'hud',id:'parried'},{op:'hud',id:'charge'}]},
    {on:'command',id:'clearDisplay',actions:[{op:'hide',id:'guard'},{op:'hide',id:'parried'},{op:'hide',id:'charge'}]},
    {on:'ui',id:'accept',checks:[['!joined','已有委托']],actions:[{op:'accept',id:'patrol'},{op:'close'}]},
    {on:'ui',id:'buy',checks:[['!bought','本次已购'],['cash >= 12','余额不足']],actions:[
      {op:'debit',amount:12},{op:'give',item:'gem'},{op:'set',target:'bought',value:true}
    ]},
    {on:'ui',id:'quartz',checks:[['!bought','本次已购'],['cash >= 8','余额不足']],actions:[
      {op:'debit',amount:8},{op:'give',item:'quartz'},{op:'set',target:'bought',value:true}
    ]},
    {on:'ui',id:'prism',checks:[['!bought','本次已购'],['cash >= 6','余额不足']],actions:[
      {op:'debit',amount:6},{op:'give',item:'prism'},{op:'set',target:'bought',value:true}
    ]},
    {on:'ui',id:'wear',when:"wear != 'crown'",actions:[{op:'wardrobe.unlock',id:'crown',if:'!known'},{op:'wardrobe.equip',id:'crown'}]},
    {on:'ui',id:'wear',when:"wear == 'crown'",actions:[{op:'wardrobe.unequip',id:'head'}]},
    {on:'ui',id:'contract',actions:[{op:'open',id:'contract'}]},
    {on:'ui',id:'shop',actions:[{op:'open',id:'shop'}]},
    {on:'ui',id:'forge',actions:[{op:'open',id:'forge'}]},
    {on:'ui',id:'closet',actions:[{op:'open',id:'closet'}]},
    {on:'ui',id:'loom',actions:[{op:'open',id:'loom'}]},
    {on:'ui',id:'rally',actions:[{op:'add',target:'charge',value:0.05},{op:'hud',id:'charge'}]}
  ]
})
