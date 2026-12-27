import { defineTimeline } from '#stage'

export default defineTimeline({
  id:'signature', group:'attack', priority:90, duration:62,
  markers:{release:30,hit:38,end:54},
  tracks:[
    {kind:'event',value:'windup'},
    {kind:'decal',tick:3,length:35,strength:4.8,fallback:'FLAME'},
    {kind:'sfx',tick:7,value:'roar',channel:'voice',duckDb:12,duckTicks:24,fallback:'minecraft:entity.ravager.roar'},
    {kind:'shake',marker:'release',strength:1.7,length:13},
    {kind:'fov',marker:'release',strength:12,length:12},
    {kind:'ribbon',marker:'hit',tick:-2.5,strength:3.5,offset:[0,1.5,0],length:12,fallback:'SWEEP_ATTACK'},
    {kind:'bedrock',marker:'hit',tick:-1,value:'embers',offset:[0,1,0],length:18,fallback:'LAVA'},
    {kind:'hit',marker:'hit',value:'hammer'},
    {kind:'number',marker:'hit',value:'receipt'},
    {kind:'sfx',marker:'hit',value:'impact',fallback:'minecraft:block.anvil.land'},
    {kind:'modelFx',marker:'hit',tick:0.25,offset:[0,1,0],length:18,fallback:'CRIT'},
    {kind:'post',marker:'hit',tick:1,value:'CHROMATIC',length:8,strength:0.6},
    {kind:'flash',marker:'hit',tick:2,length:6,strength:0.32},
    {kind:'event',marker:'end',value:'recover'}
  ]
})
