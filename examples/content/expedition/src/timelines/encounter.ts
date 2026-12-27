import { defineTimeline } from '#stage'

export default defineTimeline({
  id:'encounter',group:'encounter',duration:0,
  tracks:[{kind:'music',layer:'boss',value:'battle',strength:0.85,fade:20,fallback:'expedition:battle'}]
})
