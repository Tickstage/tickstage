import { defineTimeline } from '#stage';

export default defineTimeline({id:'crystal',duration:44,tracks:[
  {kind:'hud',value:'harborHud'},
  {kind:'decal',shape:'SIGIL',radius:1.6,length:40,tintArgb:'#AA92F5FF'},
  {kind:'afterimage',count:3,length:12,tintArgb:'#92F5FF'},
  {kind:'hud_hide',at:40,value:'harborHud'}
]});
