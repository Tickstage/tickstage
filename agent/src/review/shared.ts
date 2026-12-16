import type { Project } from '../project.ts';
import { ToolError } from '../util.ts';

export interface ReviewOptions {
  fx?: string;
  model?: string;
  clip?: string;
  encounter?: string;
  event?: string;
  seed?: number;
  ticks?: number[];
  views?: string[];
  size?: string;
  video?: boolean;
}

export interface ReviewResult {
  frames: { path: string; tick: number; view: string }[];
  sheet?: string;
  video?: string;
  warnings: string[];
  [key: string]: unknown;
}

export interface Request extends ReviewOptions {
  project: Project;
  manifest: Record<string, any>;
  dir: string;
  width: number;
  height: number;
  warnings: Set<string>;
}

export function diagnostics(messages: any[] = []): string[] {
  return messages.map(m => typeof m === 'string' ? m : m.message ? [m.code, m.message].filter(Boolean).join(' ') : JSON.stringify(m));
}

export function checkTicks(ticks: number[], duration: number): number[] {
  for (const tick of ticks) {
    if (!Number.isSafeInteger(tick) || tick < 0 || tick >= duration) {
      throw new ToolError('bad_range', '取帧刻 ' + tick + ' 超出 [0, ' + duration + ')');
    }
  }
  return ticks;
}
