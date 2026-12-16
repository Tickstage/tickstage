// Reuse tracked, redistributable examples. All mutations are private to ACCEPT_WORK.
import { cpSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';

export function fixture(dir) {
  const copy = (src, dst) => cpSync(src, path.join(dir, dst), {recursive:true});
  copy('acceptance/fixtures/A5', '.');
  copy('examples/item-fx/crystal_ripple_pack', 'crystal_ripple_pack');
  copy('examples/item-fx/crystal_ripple.timeline.json', 'crystal_ripple.timeline.json');
  copy('delivery/fixtures/source', 'native');
  const native = path.join(dir, 'native/advanced.fx.json');
  const source = JSON.parse(readFileSync(native));
  source.postEffects = [{kind:'bloom'}];
  source.entities[0].shader = 'edge';
  source.customSounds = [{name:'hum',files:['sounds/hum.ogg']}];
  source.sounds.push({tick:4,sound:'testfx:advanced.hum'});
  writeFileSync(native, JSON.stringify(source));
  const lamp = JSON.parse(readFileSync('delivery/packer/tests/layers/model-graybox/graybox_lamp.bbmodel'));
  lamp.animations[0].animators.effects = {type:'effect',name:'Effects',keyframes:[
    {channel:'sound', time:0.25, data_points:[{effect:'minecraft:block.amethyst_block.chime'}], interpolation:'linear'}
  ]};
  writeFileSync(path.join(dir, 'lamp.bbmodel'), JSON.stringify(lamp));
}
