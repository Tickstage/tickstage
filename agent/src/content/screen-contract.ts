import type { Visual } from './style.ts';
import type { Template } from './reactive-contract.ts';
import type { hostSpec } from './hosts.ts';

export interface Slot {
  wardrobe?:string; id: string; index: number; x: number; y: number; label: string; color: string; locked: boolean;
}
export interface Widget {
  id: string; kind: 'BUTTON'|'LABEL'|'BAR'|'RING'|'PANEL'|'IMAGE'|'INPUT'|'SCROLL'|'MODEL_VIEW'; x: number; y: number;
  width: number; height: number; text: string; color: string;
  style?:Visual; scrollParentId?:string;
  ringColorArgb?:string; trackColorArgb?:string; thickness?:number; textureId?:string;
  textureAssetId?:string; fit?:string; tintArgb?:string;
  placeholder?:string; value?:string; maxLength?:number; focusedColorArgb?:string;
  contentHeight?:number; scrollBarColorArgb?:string;
  modelId?:string; animClip?:string; autoRotate?:boolean; yaw?:number; pitch?:number; scale?:number;
  action?: string; enabled?: string; progress?: number|string;
}
export interface Screen {
  hide?:string[]; skin?:{title:string;sizes:number[];types:string[]};
  host?: ReturnType<typeof hostSpec>;
  anchor?:string; offsetX?:number; offsetY?:number; matchRarity?:string;
  reactive?:Template; version: 1|2; modal?:boolean; id: string; provider: string; title: string; width: number; height: number;
  inventory: { x: number; y: number }|null; slots: Slot[]; widgets: Widget[];
}
