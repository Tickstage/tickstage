import { defineRules } from '#stage'

export default defineRules({
  id:'forge', slots:{'0':false,'1':false},
  items:{
    weapon:{stack:"minecraft:diamond_sword[minecraft:custom_data={tickstage_tooltip:{rarity:'LEGENDARY',title:'Dawnpiercer',badge:'LEGENDARY',subtitle:'Solar blade',stats:['Attack damage  +10']}},minecraft:custom_name={text:'Dawnpiercer',italic:false},minecraft:enchantment_glint_override=false,minecraft:attribute_modifiers=[{id:'tickstage:solar',type:'minecraft:attack_damage',amount:10,operation:'add_value',slot:'mainhand'}]]"},
    upgraded:{stack:"minecraft:diamond_sword[minecraft:custom_data={tickstage_tooltip:{rarity:'MYTHIC',title:'Dawnpiercer',badge:'MYTHIC',subtitle:'Solar blade',stats:['Attack damage  +16']}},minecraft:custom_name={text:'Dawnpiercer',italic:false},minecraft:enchantment_glint_override=true,minecraft:attribute_modifiers=[{id:'tickstage:solar',type:'minecraft:attack_damage',amount:16,operation:'add_value',slot:'mainhand'}]]"},
    core:{stack:"minecraft:blaze_powder[minecraft:custom_data={tickstage_tooltip:{rarity:'EPIC',title:'Ember Core',badge:'EPIC',subtitle:'Forge reagent'}}]"}
  },
  sources:{
    kit:{kind:'player',key:'forgeKit',default:false},blade:{kind:'count',item:'weapon',slot:0},
    ember:{kind:'count',item:'core',slot:1},done:{kind:'count',item:'upgraded',slot:0}
  },
  state:{
    status:"=done>0?'MYTHIC +16':blade==1 && ember>0?'LEGENDARY +10':'Insert items'",
    progress:'=done>0?1:blade==1 && ember>0?0.72:0',canUpgrade:'=blade==1 && ember>0'
  },
  fallbacks:{'expedition.foundry':{kind:'chat',text:'Astral Foundry',options:[{label:'Temper',action:'forge.upgrade'}]}},
  rules:[
    {on:'admin',id:'forgekit',actions:[{op:'set',target:'kit',value:true}]},
    {on:'command',id:'foundry',actions:[{op:'open',id:'expedition.foundry'}]},
    {on:'open',id:'expedition.foundry',when:'kit',actions:[
      {op:'give',item:'weapon',slot:0},{op:'give',item:'core',slot:1,amount:3},{op:'set',target:'kit',value:false}
    ]},
    {on:'ui',id:'forge.upgrade',checks:[['blade==1 && ember>0','Insert items']],actions:[
      {op:'take',item:'core',slot:1},{op:'take',item:'weapon',slot:0},{op:'give',item:'upgraded',slot:0},
      {op:'sound',value:'block.amethyst_block.chime'}
    ],message:'MYTHIC +16'}
  ]
})
