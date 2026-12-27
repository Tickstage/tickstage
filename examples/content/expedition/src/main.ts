import { project } from '#stage'
import { fx } from './effects.ts'
import { hammer, riposte, liveHammer, liveRiposte, cleave, tide, guardian, breaker } from './skills.ts'
import { smith, liveSmith, forgeEmber, forgeWarden } from './mobs.ts'

export default project({
  id: 'expedition', namespace: 'expedition', title: '烬炉远征',
  fx,
  combat: {
    skills: [hammer, riposte],
    mobs: [smith],
    encounters: [{
      id: 'foundry', seed: 7, maxTicks: 900,
      arena: { shape: 'circle', center: [0, 64, 0], radius: 10 },
      live: { damageMode: 'core', allowVanillaWeaponDamage: true },
      actors: [
        {
          id: 'scout', kind: 'player_slot', team: 'expedition', role: 'scout', hp: 100,
          pos: [0, 64, -3], abilities: [riposte.id], primaryAbility: riposte.id,
          brain: { rules: [{ ability: riposte.id }] },
        },
        { id: 'guard', kind: 'mob', mobRef: smith.id, pos: [0, 64, 1] },
      ],
    }],
  },
  visuals: {
    fx: {
      cinder: [{ kind: 'sparks', anchor: 'actorChest', duration: 9 }],
      steel: [{ kind: 'sparks', anchor: 'targetChest', duration: 5 }],
    },
  },
})

export const packs = {
  skills: { hammer: liveHammer, riposte: liveRiposte, cleave, tide, guardian, breaker },
  mobs: { expedition_smith: liveSmith, forge_ember: forgeEmber, forge_warden: forgeWarden },
}
