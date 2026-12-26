import postcss from 'postcss';
import { at, fail } from './source.ts';
import type { Source, Where } from './source.ts';

export const CSS_PROPERTIES = ['left', 'top', 'width', 'height', 'color', 'position', 'display', 'flex-direction', 'gap'];
type Value = { value: string; loc: Where };
type Declarations = Map<string, Value>;
type Rule = { selector: string; rank: number; declarations: Declarations };
export type Stylesheet = Rule[];

function validate(key: string, value: string, loc: Where) {
  if (/^--[\w-]+$/.test(key)) return;
  if (!CSS_PROPERTIES.includes(key)) fail(loc, 'CSS_PROPERTY', '未知样式属性 ' + key, CSS_PROPERTIES.join(', '));
  if (/^var\(--[\w-]+\)$/.test(value)) return;
  const ok = key === 'color' ? /^#[0-9a-fA-F]{6}$/.test(value)
    : key === 'display' ? value === 'flex'
    : key === 'flex-direction' ? ['row','column'].includes(value)
    : key === 'position' ? ['absolute','relative'].includes(value)
    : /^(0|\d+px)$/.test(value) && parseInt(value) <= 4096;
  if (!ok) fail(loc, 'CSS_VALUE', '不支持的样式值 ' + key + ': ' + value,
    '颜色使用 #RRGGBB，长度为非负整数 px，布局为 flex 行或列');
}

export function parseCss(src: Source, inline = false): Stylesheet {
  let root;
  try {
    root = postcss.parse(inline ? '*{' + src.text + '}' : src.text, { from: undefined });
  } catch (e) {
    if (e instanceof postcss.CssSyntaxError) fail(at(src, { line: e.line ?? 1, column: e.column ?? 1 }), 'CSS_PARSE', e.reason);
    throw e;
  }
  const rules: Stylesheet = [];
  for (const rule of root.nodes) {
    if (rule.type === 'comment') continue;
    const origin = at(src, rule.source!.start!);
    if (rule.type !== 'rule') fail(origin, 'CSS_RULE', '只允许 CSS 规则，不能使用 @ 指令');
    const declarations: Declarations = new Map();
    for (const d of rule.nodes) {
      if (d.type === 'comment') continue;
      const loc = at(src, d.source!.start!);
      if (d.type !== 'decl' || d.important) fail(loc, 'CSS_RULE', '仅支持普通属性声明');
      validate(d.prop, d.value, loc);
      declarations.set(d.prop, { value: d.value, loc });
    }
    for (const selector of rule.selectors) {
      if (!/^(?:[.#]?[a-zA-Z_][\w-]*|:root|\*)$/.test(selector))
        fail(origin, 'CSS_SELECTOR', '不支持的选择器 ' + selector, '使用组件名、.class、#id、* 或 :root');
      rules.push({ selector, rank: selector === '*' ? 0 : selector[0] === '#' ? 3 : /^[.:]/.test(selector) ? 2 : 1, declarations });
    }
  }
  return rules.sort((a,b) => a.rank - b.rank);
}

export function select(sheet: Stylesheet, tag: string, attrs: Record<string,string>, loc: Where, root: boolean) {
  const matches = new Set(['*', tag, ...(attrs.class ?? '').split(/\s+/).map(c => '.' + c)]);
  if (attrs.id) matches.add('#' + attrs.id);
  if (root) matches.add(':root');
  const style: Declarations = new Map();
  for (const rule of sheet) if (matches.has(rule.selector))
    for (const [key, decl] of rule.declarations) style.set(key, decl);
  if (attrs.style) for (const rule of parseCss({ ...loc, text: attrs.style }, true))
    for (const [key, decl] of rule.declarations) style.set(key, decl);
  return style;
}

export function resolveStyle(decls: Declarations, parent?: Declarations) {
  const resolved: Declarations = new Map();
  for (const [key, decl] of parent ?? []) if (key.startsWith('--') || key === 'color') resolved.set(key, decl);
  for (const [key, decl] of decls) resolved.set(key, decl);
  for (const [key, decl] of resolved) {
    if (key.startsWith('--')) continue;
    let target = decl;
    const seen = new Set<string>();
    while (target.value.startsWith('var(')) {
      const name = /^var\((--[\w-]+)\)$/.exec(target.value)?.[1];
      if (!name || !resolved.has(name) || seen.has(name)) fail(target.loc, 'CSS_VARIABLE', '变量未定义或循环引用：' + target.value);
      seen.add(name);
      target = resolved.get(name)!;
    }
    validate(key, target.value, target.loc);
    resolved.set(key, target);
  }
  return resolved;
}
