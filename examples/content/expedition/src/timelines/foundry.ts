import { defineTimeline } from '#stage'

export default defineTimeline({
  id:'foundry',group:'region',duration:0,
  region:{world:'world',min:[-24,50,-24],max:[24,100,24]},
  tracks:[{kind:'music',layer:'region',value:'forge',strength:0.68,fade:20,fallback:'expedition:forge'}]
})
