import { defineTimeline } from '#stage'

export default defineTimeline({
  id:'overheat',group:'encounter',duration:0,
  tracks:[
    {kind:'music',layer:'boss',value:'battle',strength:1,fade:8},
    {kind:'sfx',value:'roar'},
    {kind:'decal',length:36,strength:5},
    {kind:'bedrock',value:'embers',length:32,offset:[0,1,0]}
  ]
})
