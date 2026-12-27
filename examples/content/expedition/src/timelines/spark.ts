import { defineTimeline } from '#stage'

export default defineTimeline({
  id:'spark', group:'blade', duration:18,
  tracks:[
    {kind:'ribbon',length:12,strength:1.5,offset:[0,1,0],fallback:'SWEEP_ATTACK'},
    {kind:'modelFx',length:14,offset:[0,1,0],fallback:'CRIT'},
    {kind:'sfx',value:'impact',fallback:'minecraft:entity.player.attack.sweep'}
  ]
})
