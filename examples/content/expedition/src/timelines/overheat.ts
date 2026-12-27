import { defineTimeline } from '#stage'

export default defineTimeline({
  id:'overheat',group:'encounter',duration:0,
  tracks:[
    {kind:'music',layer:'boss',value:'battle',strength:1,fade:8,fallback:'expedition:battle'},
    {kind:'sfx',value:'roar',fallback:'minecraft:entity.ravager.roar'},
    {kind:'decal',length:36,strength:5,fallback:'FLAME'},
    {kind:'bedrock',value:'embers',length:32,offset:[0,1,0],fallback:'LAVA'}
  ]
})
