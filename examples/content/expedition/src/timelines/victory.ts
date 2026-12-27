import { defineTimeline } from '#stage'

export default defineTimeline({
  id:'victory',group:'victory',duration:40,
  tracks:[{kind:'music',priority:120,value:'victory',loop:false,fade:5,fallback:'minecraft:ui.toast.challenge_complete'}]
})
