type Data = string | number | boolean | readonly Data[] | { readonly [key:string]: Data | undefined };
type Definition = { id:string; readonly [key:string]: Data | undefined };

export function defineRules<const T extends Definition & {rules:readonly Data[]}>(pack:T):T { return pack; }
export function defineQuest<const T extends Definition & {steps:readonly Data[]}>(quest:T):T { return quest; }
export function defineMinigame<const T extends Definition & {screen:string;rounds:number;period:number}>(game:T):T { return game; }
export function defineTimeline<const T extends Definition & {duration:number;tracks:readonly Data[]}>(timeline:T):T { return timeline; }
export function defineProps<const T extends readonly Definition[]>(props:T):T { return props; }
