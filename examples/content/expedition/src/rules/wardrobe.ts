import { defineRules } from '#stage'

export default defineRules({
  id:'wardrobe',
  state:{
    unlocked:"=wardrobe.unlocked('crown')",
    wearing:"=wardrobe.slot('head') == 'crown'",
    wings:"=wardrobe.slot('wings') == 'feather'",
  },
  rules:[
    {on:'command',id:'wardrobe',actions:[{op:'open',id:'expedition.wardrobe'}]},
    {on:'ui',id:'unlock',actions:[{op:'wardrobe.unlock',id:'crown'}]},
    {on:'ui',id:'wear',actions:[{op:'wardrobe.equip',id:'crown'}]},
    {on:'ui',id:'remove',actions:[{op:'wardrobe.unequip',id:'head'}]},
  ]
})
