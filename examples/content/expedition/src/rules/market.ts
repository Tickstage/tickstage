import { defineRules } from '#stage'

export default defineRules({
  id:'market',
  items:{
    gold:{stack:"minecraft:gold_ingot"},
    aurora:{stack:"minecraft:diamond_sword[minecraft:custom_data={tickstage_item_id:'aurora',tickstage_tooltip:{rarity:'EPIC',title:'Aurora',badge:'EPIC',subtitle:'Edge of the dawn',flavor:'Astral archive  /  Collection',stats:['Power +34','Speed +18','Luck +6']}},minecraft:custom_name={text:'Aurora',italic:false},minecraft:enchantment_glint_override=true]"},
    tide:{stack:"minecraft:amethyst_shard[minecraft:custom_data={tickstage_item_id:'tide',tickstage_tooltip:{rarity:'RARE',title:'Tide Prism',badge:'RARE',subtitle:'Holds a frozen tide',flavor:'Astral archive  /  Collection',stats:['Power +12','Speed +24','Luck +28']}},minecraft:custom_name={text:'Tide Prism',italic:false},minecraft:enchantment_glint_override=true]"},
    solar:{stack:"minecraft:amethyst_shard[minecraft:custom_data={tickstage_item_id:'solar',tickstage_tooltip:{rarity:'LEGENDARY',title:'Solar Crown',badge:'LEGENDARY',subtitle:'A captive sun',flavor:'Astral archive  /  Collection',stats:['Power +64','Speed +40','Luck +32']}},minecraft:custom_name={text:'Solar Crown',italic:false},minecraft:enchantment_glint_override=true]"},
    ember:{stack:"minecraft:diamond_sword[minecraft:custom_data={tickstage_item_id:'ember',tickstage_tooltip:{rarity:'EPIC',title:'Ember Fang',badge:'EPIC',subtitle:'Tempered in flame',flavor:'Astral archive  /  Collection',stats:['Power +40','Speed +12','Luck +10']}},minecraft:custom_name={text:'Ember Fang',italic:false},minecraft:enchantment_glint_override=true]"},
    dusk:{stack:"minecraft:amethyst_shard[minecraft:custom_data={tickstage_item_id:'dusk',tickstage_tooltip:{rarity:'EPIC',title:'Dusk Star',badge:'EPIC',subtitle:'Last light of dusk',flavor:'Astral archive  /  Collection',stats:['Power +16','Speed +28','Luck +30']}},minecraft:custom_name={text:'Dusk Star',italic:false},minecraft:enchantment_glint_override=true]"},
    nova:{stack:"minecraft:diamond_sword[minecraft:custom_data={tickstage_item_id:'nova',tickstage_tooltip:{rarity:'LEGENDARY',title:'Nova',badge:'LEGENDARY',subtitle:'A star in steel',flavor:'Astral archive  /  Collection',stats:['Power +58','Speed +32','Luck +15']}},minecraft:custom_name={text:'Nova',italic:false},minecraft:enchantment_glint_override=true]"},
    cinder:{stack:"minecraft:diamond_sword[minecraft:custom_data={tickstage_item_id:'cinder',tickstage_tooltip:{rarity:'RARE',title:'Cinder',badge:'RARE',subtitle:'Ash and steel',flavor:'Astral archive  /  Collection',stats:['Power +26','Speed +22','Luck +8']}},minecraft:custom_name={text:'Cinder',italic:false},minecraft:enchantment_glint_override=true]"},
    glacier:{stack:"minecraft:amethyst_shard[minecraft:custom_data={tickstage_item_id:'glacier',tickstage_tooltip:{rarity:'EPIC',title:'Glacier Heart',badge:'EPIC',subtitle:'Eternal winter',flavor:'Astral archive  /  Collection',stats:['Power +24','Speed +20','Luck +36']}},minecraft:custom_name={text:'Glacier Heart',italic:false},minecraft:enchantment_glint_override=true]"},
  },
  sources:{
    gold:{kind:"count",item:"gold"},
    free:{kind:"free"},
    aurora:{kind:"player",key:"owned.aurora",default:false},
    tide:{kind:"player",key:"owned.tide",default:false},
    solar:{kind:"player",key:"owned.solar",default:false},
    ember:{kind:"player",key:"owned.ember",default:false},
    dusk:{kind:"player",key:"owned.dusk",default:false},
    nova:{kind:"player",key:"owned.nova",default:false},
    cinder:{kind:"player",key:"owned.cinder",default:false},
    glacier:{kind:"player",key:"owned.glacier",default:false},
  },
  state:{
    gold:"=gold",
    items:[
      {id:"aurora",name:"Aurora",category:"blades",model:"Aurora",cost:8,rarity:"EPIC",description:"Edge of the dawn",owned:"=aurora",stats:[{label:"Power",value:34},{label:"Speed",value:18},{label:"Luck",value:6}]},
      {id:"tide",name:"Tide Prism",category:"relics",model:"pedestal_cyan",cost:6,rarity:"RARE",description:"Holds a frozen tide",owned:"=tide",stats:[{label:"Power",value:12},{label:"Speed",value:24},{label:"Luck",value:28}]},
      {id:"solar",name:"Solar Crown",category:"relics",model:"pedestal_solar",cost:48,rarity:"LEGENDARY",description:"A captive sun",owned:"=solar",stats:[{label:"Power",value:64},{label:"Speed",value:40},{label:"Luck",value:32}]},
      {id:"ember",name:"Ember Fang",category:"blades",model:"ember",cost:12,rarity:"EPIC",description:"Tempered in flame",owned:"=ember",stats:[{label:"Power",value:40},{label:"Speed",value:12},{label:"Luck",value:10}]},
      {id:"dusk",name:"Dusk Star",category:"relics",model:"pedestal_dusk",cost:15,rarity:"EPIC",description:"Last light of dusk",owned:"=dusk",stats:[{label:"Power",value:16},{label:"Speed",value:28},{label:"Luck",value:30}]},
      {id:"nova",name:"Nova",category:"blades",model:"Aurora",cost:36,rarity:"LEGENDARY",description:"A star in steel",owned:"=nova",stats:[{label:"Power",value:58},{label:"Speed",value:32},{label:"Luck",value:15}]},
      {id:"cinder",name:"Cinder",category:"blades",model:"ember",cost:10,rarity:"RARE",description:"Ash and steel",owned:"=cinder",stats:[{label:"Power",value:26},{label:"Speed",value:22},{label:"Luck",value:8}]},
      {id:"glacier",name:"Glacier Heart",category:"relics",model:"pedestal_cyan",cost:18,rarity:"EPIC",description:"Eternal winter",owned:"=glacier",stats:[{label:"Power",value:24},{label:"Speed",value:20},{label:"Luck",value:36}]},
    ],
  },
  rules:[
    {on:"command",id:"bestiary",actions:[{op:"open",id:"expedition.bestiary"}]},
    {on:"command",id:"relic",actions:[
      {op:"chat.card",text:"[Dawnpiercer · MYTHIC]",template:"mythic.tooltip",clickAction:"bestiary",
        state:{item:{title:"Dawnpiercer +16",badge:"MYTHIC",subtitle:"破晓之锋   /   Solar blade",rarity:"MYTHIC",
          stats:["Power    +186","Critical   +24%","Haste    +12%"],flavor:"黎明穿透熔炉的余烬。 Recover from the Kiln Guardian."}}}
    ]},
    {on:"command",id:"barrage",actions:[
      {op:"danmaku",text:"FIRST CLEAR    /    熔炉守卫",icon:"icons/kiln",speed:112,color:"#FFC875"},
      {op:"danmaku",text:"洛星    刚刚掉了神话武器！",icon:"icons/solstice",speed:76,color:"#8FFFF4"},
      {op:"danmaku",text:"EMBER    ×  12    连击漂亮",icon:"icons/ember",speed:152,color:"#FF987E"},
      {op:"danmaku",text:"Rin   /   破晓之锋 +16",icon:"icons/aurora",speed:95,color:"#FFE3AE"},
      {op:"danmaku",text:"风行者    下一队准备出发",icon:"astral_badge",speed:132,color:"#96ECFF"}
    ]},
    {on:"command",id:"market",actions:[{op:"open",id:"market.main"}]},
    {on:"ui",id:"market.buy",params:{id:"aurora"},checks:[["!aurora","Already owned"],["gold>=8","Not enough gold"],["free>0","Inventory full"]],actions:[{op:"take",item:"gold",amount:8},{op:"give",item:"aurora"},{op:"set",target:"aurora",value:true}],message:"Aurora purchased"},
    {on:"ui",id:"market.buy",params:{id:"tide"},checks:[["!tide","Already owned"],["gold>=6","Not enough gold"],["free>0","Inventory full"]],actions:[{op:"take",item:"gold",amount:6},{op:"give",item:"tide"},{op:"set",target:"tide",value:true}],message:"Tide Prism purchased"},
    {on:"ui",id:"market.buy",params:{id:"solar"},checks:[["!solar","Already owned"],["gold>=48","Not enough gold"],["free>0","Inventory full"]],actions:[{op:"take",item:"gold",amount:48},{op:"give",item:"solar"},{op:"set",target:"solar",value:true}],message:"Solar Crown purchased"},
    {on:"ui",id:"market.buy",params:{id:"ember"},checks:[["!ember","Already owned"],["gold>=12","Not enough gold"],["free>0","Inventory full"]],actions:[{op:"take",item:"gold",amount:12},{op:"give",item:"ember"},{op:"set",target:"ember",value:true}],message:"Ember Fang purchased"},
    {on:"ui",id:"market.buy",params:{id:"dusk"},checks:[["!dusk","Already owned"],["gold>=15","Not enough gold"],["free>0","Inventory full"]],actions:[{op:"take",item:"gold",amount:15},{op:"give",item:"dusk"},{op:"set",target:"dusk",value:true}],message:"Dusk Star purchased"},
    {on:"ui",id:"market.buy",params:{id:"nova"},checks:[["!nova","Already owned"],["gold>=36","Not enough gold"],["free>0","Inventory full"]],actions:[{op:"take",item:"gold",amount:36},{op:"give",item:"nova"},{op:"set",target:"nova",value:true}],message:"Nova purchased"},
    {on:"ui",id:"market.buy",params:{id:"cinder"},checks:[["!cinder","Already owned"],["gold>=10","Not enough gold"],["free>0","Inventory full"]],actions:[{op:"take",item:"gold",amount:10},{op:"give",item:"cinder"},{op:"set",target:"cinder",value:true}],message:"Cinder purchased"},
    {on:"ui",id:"market.buy",params:{id:"glacier"},checks:[["!glacier","Already owned"],["gold>=18","Not enough gold"],["free>0","Inventory full"]],actions:[{op:"take",item:"gold",amount:18},{op:"give",item:"glacier"},{op:"set",target:"glacier",value:true}],message:"Glacier Heart purchased"},
  ]
})
