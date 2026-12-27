import { defineRules } from '#stage'

export default defineRules({
  id:'expedition',
  items:{
    gold:{stack:"minecraft:gold_ingot"},
  },
  sources:{
    gold:{kind:"count",item:"gold"},
    tide:{kind:"player",key:"owned.tide",default:false},
    solar:{kind:"player",key:"owned.solar",default:false},
    dusk:{kind:"player",key:"owned.dusk",default:false},
    glacier:{kind:"player",key:"owned.glacier",default:false},
  },
  state:{
    gold:"=gold",
    relics:"=(tide?1:0)+(solar?1:0)+(dusk?1:0)+(glacier?1:0)",
    objective:"=(tide?1:0)+(solar?1:0)+(dusk?1:0)+(glacier?1:0)>=3?'Return to the archive':'Collect astral relics'",
  },
  fallbacks:{'expedition.hud':{kind:'chat',text:'Expedition',options:[
  ]}},
  rules:[
    {on:'admin',id:'previewStrike',actions:[{op:'timeline.play',id:'signature'}]},
    {on:'admin',id:'stopStrike',actions:[{op:'timeline.stop',id:'signature'}]},
  ]
})
