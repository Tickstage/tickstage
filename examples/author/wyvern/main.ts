import { model, project, type Vec3 } from '#stage'
import { assemble } from './frame.ts'
import { animate, score } from './motion.ts'

const wyvern = model('wyvern', m => {
  assemble(m)
  animate(m)
}, {
  actions: { idle: 'idle', move: 'walk', dead: { anim: 'death', mode: 'hold' }, cast: 'attack' },
  hitbox: { mode: 'explicit', width: 1.45, height: 2.1, eyeHeight: 1.875 },
})

const { start, takeoff, jump, fly, attack, bite, land, contact, rest, end } = score.marks
const shot = (tick: number, eye: Vec3, target: Vec3, fov = 43) => ({ tick, eye, target, fov })
const keyframes = [
  shot(start, [4.6, 3.2, 4.8], [0, 1.32, -.22], 37),
  shot(takeoff, [2.1, 2, 6.5], [0, 1.48, 0]),
  shot(jump, [0, 1.3, 7.6], [0, 2.05, 0]),
  shot(fly, [-3.4, 3.5, 8.3], [0, 3.24, .1]),
  shot(fly+20, [-3.2, 10.8, 5], [-.35, 2.9, .1], 50),
  shot(fly+32, [-5.4, 11, 2.15], [-.65, 2.65, -.05], 55),
  shot(attack, [-8.9, 5.7, 2.5], [-.65, 2.75, -.1], 51),
  shot(bite-6, [-8.4, 3.7, 3.5], [-.4, 3.16, .1], 47),
  shot(bite, [-7, 2.6, 4.5], [0, 2.65, .9]),
  shot(bite+14, [-5.8, 2.55, 6.6], [0, 3.25, .5], 46),
  shot(land, [-2.2, 4, 8.9], [0, 3.25, .4]),
  shot(contact, [2, 2.4, 8.8], [0, 2.1, .7]),
  shot(rest, [4, 2.3, 6.9], [0, 1.4, .55]),
  shot(end-1, [5.1, 3.15, 5], [0, 1.33, .55], 37),
]

export default project({
  id: 'wyvern', title: '赤枢 · 机械飞龙', models: [wyvern],
  preview: { shots: {
    voyage: { camera: { eye: keyframes[0].eye, target: keyframes[0].target, fov: keyframes[0].fov, keyframes } },
    front: { camera: { eye: [0, 2.8, 9.85], target: [0, 2.8, 0], fov: 43 } },
    side: { camera: { eye: [10, 3, -.4], target: [0, 2.86, -.4], fov: 44 } },
    face: { camera: { eye: [0, 2, 6], target: [0, 1.35, 0], fov: 41 } },
    flank: { camera: { eye: [6.4, 2.1, -.9], target: [0, 1.35, -.9], fov: 42 } },
    crown: { camera: { eye: [0, 10, -.5], target: [0, 1.25, -.7], fov: 50 } },
    portrait: { camera: { eye: [4.8, 3.5, 4.8], target: [0, 1.3, -.1], fov: 41 } },
    air: { camera: { eye: [7.6, 3.2, 4.8], target: [0, 1.28, -.4], fov: 46 } },
  } },
})
