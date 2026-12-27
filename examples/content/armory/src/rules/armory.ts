import { defineRules } from '#stage'

export default defineRules({
  id:'armory',
  items:{
    gold:{stack:"minecraft:gold_ingot"},
    sword:{stack:"minecraft:diamond_sword"},
  },
  sources:{
    gold:{kind:"count",item:"gold"},
    free:{kind:"free"},
    selected:{kind:"session",key:"selected",default:"Aurora"},
    price:{kind:"session",key:"price",default:3},
    status:{kind:"session",key:"status",default:"Choose a blade"},
    paid:{kind:"session",key:"paid",default:false},
    name:{kind:"input",format:"label",key:"engraving",default:""},
  },
  state:{
    gold:"=gold",
    selected:"=selected",
    price:"=price",
    status:"=status",
    canBuy:"=!paid && gold>=price",
  },
  fallbacks:{'armory.main':{kind:'chat',text:'Armory',options:[
    {label:"Aurora",action:"select.0"},
    {label:"Dawn",action:"select.1"},
    {label:"Solstice",action:"select.2"},
    {label:"Aether",action:"select.3"},
    {label:"Dusk",action:"select.4"},
    {label:"Ember",action:"select.5"},
    {label:"Zephyr",action:"select.6"},
    {label:"Eclipse",action:"select.7"},
    {label:"Frost",action:"select.8"},
    {label:"Nova",action:"select.9"},
    {label:"Buy",action:"buy"},
  ]}},
  rules:[
    {on:"command",id:"armory",actions:[{op:"open",id:"armory.main"}]},
    {on:"ui",id:"select.0",actions:[{op:"set",target:"selected",value:"Aurora"},{op:"set",target:"price",value:3},{op:"set",target:"paid",value:false},{op:"set",target:"status",value:"=gold>=3?'Ready to forge':'Not enough gold'"}]},
    {on:"ui",id:"select.1",actions:[{op:"set",target:"selected",value:"Dawn"},{op:"set",target:"price",value:4},{op:"set",target:"paid",value:false},{op:"set",target:"status",value:"=gold>=4?'Ready to forge':'Not enough gold'"}]},
    {on:"ui",id:"select.2",actions:[{op:"set",target:"selected",value:"Solstice"},{op:"set",target:"price",value:5},{op:"set",target:"paid",value:false},{op:"set",target:"status",value:"=gold>=5?'Ready to forge':'Not enough gold'"}]},
    {on:"ui",id:"select.3",actions:[{op:"set",target:"selected",value:"Aether"},{op:"set",target:"price",value:6},{op:"set",target:"paid",value:false},{op:"set",target:"status",value:"=gold>=6?'Ready to forge':'Not enough gold'"}]},
    {on:"ui",id:"select.4",actions:[{op:"set",target:"selected",value:"Dusk"},{op:"set",target:"price",value:7},{op:"set",target:"paid",value:false},{op:"set",target:"status",value:"=gold>=7?'Ready to forge':'Not enough gold'"}]},
    {on:"ui",id:"select.5",actions:[{op:"set",target:"selected",value:"Ember"},{op:"set",target:"price",value:8},{op:"set",target:"paid",value:false},{op:"set",target:"status",value:"=gold>=8?'Ready to forge':'Not enough gold'"}]},
    {on:"ui",id:"select.6",actions:[{op:"set",target:"selected",value:"Zephyr"},{op:"set",target:"price",value:9},{op:"set",target:"paid",value:false},{op:"set",target:"status",value:"=gold>=9?'Ready to forge':'Not enough gold'"}]},
    {on:"ui",id:"select.7",actions:[{op:"set",target:"selected",value:"Eclipse"},{op:"set",target:"price",value:10},{op:"set",target:"paid",value:false},{op:"set",target:"status",value:"=gold>=10?'Ready to forge':'Not enough gold'"}]},
    {on:"ui",id:"select.8",actions:[{op:"set",target:"selected",value:"Frost"},{op:"set",target:"price",value:11},{op:"set",target:"paid",value:false},{op:"set",target:"status",value:"=gold>=11?'Ready to forge':'Not enough gold'"}]},
    {on:"ui",id:"select.9",actions:[{op:"set",target:"selected",value:"Nova"},{op:"set",target:"price",value:12},{op:"set",target:"paid",value:false},{op:"set",target:"status",value:"=gold>=12?'Ready to forge':'Not enough gold'"}]},
    {on:"ui",id:"buy",checks:[["!paid","Already forged"],["free>0","Inventory full"],["gold>=price","Not enough gold"]],actions:[{op:"take",item:"gold",amount:"=price"},{op:"give",item:"sword",name:"=selected+(name==''?'':' / '+name)"},{op:"set",target:"paid",value:true},{op:"set",target:"status",value:"='Forged '+(name==''?selected:name)"}],message:"Blade forged"},
  ]
})
