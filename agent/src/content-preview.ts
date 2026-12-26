import { createRequire } from 'node:module';
import type { Screen } from './content/compiler.ts';
import { EXIT, ToolError } from './util.ts';

export type State = Record<string, string | number | boolean>;

export function bindScreen(screen: Screen, types: Record<string, string>, state: State) {
  const errors = new Map<string, string>();
  for (const [key, value] of Object.entries(state)) {
    if (!Object.hasOwn(types, key)) errors.set(key, '未知状态');
    else if (types[key] !== typeof value) errors.set(key, '应为 ' + types[key]);
  }
  function get(key: string) {
    if (!Object.hasOwn(state, key)) errors.set(key, '缺少 ' + types[key] + ' 状态');
    return state[key];
  }
  const widgets = screen.widgets.map(w => {
    const text = w.text.replace(/\{\{\s*([\w.-]+)\s*\}\}/g, (_, key) => String(get(key)));
    if (Buffer.byteLength(text) > 512) errors.set(w.id, '替换后文字超过 512 字节');
    if (w.kind === 'BUTTON') return { ...w, text, enabled: w.enabled ? get(w.enabled) === true : true };
    if (w.kind === 'BAR') {
      const progress = typeof w.progress === 'string' ? Number(get(w.progress)) : w.progress!;
      if (!(progress >= 0 && progress <= 1)) errors.set(w.id, '进度应在 0 到 1 之间');
      return { ...w, text, progress };
    }
    return { ...w, text };
  });
  if (errors.size) throw new ToolError('invalid_preview_state', '请按 provider 契约补全或修正 state', EXIT.INVALID,
    { fields: Object.fromEntries(errors), expected: types });
  return { ...screen, widgets };
}

function escapeXml(text: string) {
  return text.replace(/[\x00-\x08\x0b\x0c\x0e-\x1f]/g, '')
    .replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
}

export function renderLayout(screen: ReturnType<typeof bindScreen>): Buffer {
  const { width, height, inventory } = screen;
  const parts: string[] = [];
  function rect(x: number, y: number, w: number, h: number, fill: string, edge?: string) {
    if (w <= 0 || h <= 0) return;
    parts.push(`<rect x="${x}" y="${y}" width="${w}" height="${h}" fill="${fill}"/>`);
    if (edge) parts.push(`<rect x="${x + .5}" y="${y + .5}" width="${w - 1}" height="${h - 1}" fill="none" stroke="${edge}"/>`);
  }
  function label(x: number, y: number, value: string, color: string, center = false) {
    parts.push(`<text x="${x}" y="${y + 8}" fill="${color}" text-anchor="${center ? 'middle' : 'start'}">${escapeXml(value)}</text>`);
  }
  rect(0, 0, width, height, '#0c1221', '#b49262');
  rect(1, 1, width - 2, 24, '#251f32');
  parts.push('<path fill="#ffce85" d="M16 8l6 6-6 6-6-6Z"/><path fill="#0c1221" d="M16 11l3 3-3 3-3-3Z"/>');
  label(29, 10, screen.title, '#fff2d5');
  label(width - 22, 10, 'ESC', '#abb8d5', true);
  rect(12, 24, width - 24, 1, '#76544a');
  for (const w of screen.widgets) {
    const { x, y, width: ww, height: hh, color } = w;
    switch (w.kind) {
      case 'PANEL': rect(x, y, ww, hh, '#1b273d', color); break;
      case 'LABEL': label(x, y + (hh - 9) / 2, w.text, color); break;
      case 'BAR':
        rect(x, y, ww, hh, '#020814');
        rect(x + 1, y + 1, Math.round(Number(w.progress) * (ww - 2)), hh - 2, color);
        break;
      case 'BUTTON': {
        const edge = w.enabled ? color : '#78ded3';
        rect(x, y, ww, hh, w.enabled ? '#392d26' : '#1d3440', edge);
        label(x + ww / 2, y + (hh - 9) / 2, w.text, edge, true);
      }
    }
  }
  for (const { x, y, label: name, color, locked } of screen.slots) {
    rect(x - 6, y - 6, 28, 28, '#111727', '#454256');
    rect(x - 4, y - 4, 24, 24, '#080d19', color);
    if (locked) rect(x + 17, y - 3, 7, 5, color);
    label(x + 8, y + 25, name, color, true);
  }
  for (let i = 0; i < 36; i++) {
    const x = inventory.x + i % 9 * 18, y = inventory.y + Math.floor(i / 9) * 18 + (i >= 27 ? 4 : 0);
    rect(x - 1, y - 1, 18, 18, '#111c30', i >= 27 ? '#655548' : '#34425b');
  }
  const zoom = Math.min(3, 2048 / Math.max(width, height));
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" font-family="Arial,DejaVu Sans,sans-serif" font-size="10">${parts.join('')}</svg>`;
  let renderer: typeof import('@resvg/resvg-js');
  try { renderer = createRequire(import.meta.url)('@resvg/resvg-js'); }
  catch { throw new ToolError('renderer_unavailable', '请在 agent 安装适配本机的 @resvg/resvg-js 可选依赖', EXIT.RUNTIME); }
  return new renderer.Resvg(svg, { fitTo: { mode: 'zoom', value: zoom } }).render().asPng();
}
