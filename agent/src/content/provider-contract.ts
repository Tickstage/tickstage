import type { Shape } from './expr.ts';

export interface Provider {
  states: Record<string, Shape>;
  actions: string[];
  slots?: Record<string,boolean>;
}
