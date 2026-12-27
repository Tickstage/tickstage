import { defineRules } from '#stage'

export default defineRules({
  id:'outfit',
  rules:[
    {on:'admin',id:'ember_knight',actions:[{op:'equip',id:'ember_knight'}]},
    {on:'admin',id:'tide_ranger',actions:[{op:'equip',id:'tide_ranger'}]},
    {on:'admin',id:'clear',actions:[{op:'unequip'}]},
    {on:'admin',id:'fire_drake',actions:[{op:'mount',id:'fire_drake'}]},
    {on:'admin',id:'dismount',actions:[{op:'dismount'}]}
  ]
})
