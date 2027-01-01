import { defineTimeline } from '#stage';

export default defineTimeline({
  id:'arrival',group:'wardrobe',duration:45,
  actors:[{id:'bow',model:'moonbow',clip:'idle',offset:[-1,1,2]}],
  tracks:[
    {kind:'actor_move',value:'bow',frames:[
      {tick:0,x:-1,y:1,z:2,yaw:0},
      {tick:36,x:1,y:1.8,z:2,yaw:145,scale:1.25,ease:'smooth'}
    ]},
    {kind:'hud_value',value:'harborCharge',from:0,to:1,length:36,ease:'smooth'},
    {kind:'hud',value:'charge'},
    {kind:'ribbon',at:3,mode:'ANCHOR_LINK',fromActor:'caster',toActor:'bow',
      tintArgb:'#8EF9D8',endTintArgb:'#FFDA94',widthStart:.08,widthEnd:.03,arcLift:.4,pulseSpeed:2,length:36,fade:6}
  ]
});
