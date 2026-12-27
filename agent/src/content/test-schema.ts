import { z } from 'zod';

const id=z.string().regex(/^#[^\r\n]+$/);
const name=z.string().regex(/^[a-zA-Z_][\w.-]{0,47}$/);
const cmd=z.string().min(1).max(2048).regex(/^[^\r\n\0]+$/);
const step=z.discriminatedUnion('action',[
  z.strictObject({action:z.enum(['radialSelect','timingPress']),id,key:z.string().regex(/^[a-zA-Z0-9]$/).optional()}),
  z.strictObject({action:z.literal('open'),screen:name}),
  z.strictObject({action:z.literal('showHud'),hud:name}),
  z.strictObject({action:z.enum(['click','hover','clearInput','expectVisible','expectHidden','expectNotClipped','expectEnabled','expectDisabled','expectFocused','backspace']),id}),
  z.strictObject({action:z.literal('type'),id,text:z.string().max(256)}),
  z.strictObject({action:z.literal('scroll'),id,delta:z.number().min(-100).max(100)}),
  z.strictObject({action:z.literal('waitTicks'),n:z.int().min(0).max(1200)}),
  z.strictObject({action:z.literal('serverCmd'),cmd}),
  z.strictObject({action:z.enum(['playTimeline','stopTimeline','expectTimeline']),timeline:name}),
  z.strictObject({action:z.literal('runRule'),rule:name}),
  z.strictObject({action:z.literal('screenshot'),path:z.string().regex(/^[\w.-]+(?:\/[\w.-]+)*\.png$/).refine(p=>!p.split('/').includes('..'))}),
  z.strictObject({action:z.literal('expectServerOutput'),cmd,contains:z.string().min(1)}),
  z.strictObject({action:z.literal('expectText'),id,contains:z.string().optional(),equals:z.string().optional()})
    .refine(v=>(v.contains===undefined)!==(v.equals===undefined)),
  z.strictObject({action:z.literal('expectValue'),id,equals:z.union([z.string(),z.number(),z.boolean()])}),
  z.strictObject({action:z.literal('expectHudNode'),id,contains:z.string()}),
  z.strictObject({action:z.enum(['close','inventory'])}),
]);
export const spec=z.strictObject({steps:z.array(step).min(1).max(512)});
