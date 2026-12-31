import type { Node } from '@babel/types';
import type { Expr, Scalar } from './expr.ts';
import type { Where, Source } from './source.ts';
import type { motion } from './motion.ts';

export type Definition = {name:string;kind:string;init:Node;loc:Where;source:Source};
export type AssetRef = Where & {background?:boolean;kind:'sounds'|'particles'|'textures'|'blueprints'|'shaders';id?:string};
export type Step = {kind:string;name?:string;value?:Scalar};
export type Binding = {
  motion?:ReturnType<typeof motion>;confirmHost?:string;handoff?:string;
  id:string; children?:Binding[]; group?:boolean; flow?:boolean; x?:number;y?:number;width?:number;height?:number;
  style?:Record<string,Expr>;color?:Expr;locals?:string[];anchor?:string;safeArea?:number;
  flowBox?:number[]; rowHeight?:number; overscan?:number;
  direction?:string;gap?:number;gridCols?:number;columns?:number[];
  visibleExpr?:Expr;showExpr?:Expr;listExpr?:Expr;itemVar?:string;keyExpr?:Expr;refName?:string;
  enabled?:Expr;active?:Expr;text?:Expr;progress?:Expr;modelId?:Expr;textureId?:Expr;
  setRef?:string;value?:Expr;params?:Record<string,Expr>;
};
export type Template = {refs:Record<string,Scalar>;computed:Record<string,Expr>;nodes:Binding[];actionChains:Record<string,Record<string,Step[]>>};
