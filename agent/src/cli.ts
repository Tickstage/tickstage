#!/usr/bin/env node
/**
 * studio-agent CLI：与 MCP 共用同一张工具表（src/tools.ts）。
 *
 *   node agent/src/cli.ts                         帮助（列出工具）
 *   node agent/src/cli.ts tools                   工具表 JSON（与 MCP tools/list 相同的 name/description/inputSchema）
 *   node agent/src/cli.ts help <tool>             单个工具的描述与参数 schema
 *   node agent/src/cli.ts <tool> --json '{…}'     以 JSON 传参（也可 --input args.json）
 *   node agent/src/cli.ts <tool> --project p --variants a,b --ticks 0,50%,end
 *
 * 全局选项：--root DIR（工作区，可重复，默认当前目录）  --trust-scripts DIR（允许运行 ts 的目录，可重复）
 * stdout 只有一个 JSON；退出码 0 成功 / 1 校验失败或被拦截 / 2 用法错误 / 3 后端不可用或运行错误。
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { tracedCall } from './trace.ts';
import { registry, toolEnv } from './tools.ts';
import { EXIT } from './util.ts';

function usage({ tools: TOOLS }: typeof registry, hint: string): string {
  const entry = TOOLS === registry.tools ? 'agent/src/cli.ts' : 'agent/src/' + path.basename(process.argv[1]);
  const lines = TOOLS.map((t) => `  ${t.name.padEnd(15)} ${t.title}`);
  return [
    'studio-agent — AI 创作工具层（CLI 与 stdio MCP 共用同一工具表）',
    '',
    `用法: node ${entry} <tool> [--json JSON | --input FILE | --key value …] [--root DIR] [--trace] [--trust-scripts DIR]`,
    `      node ${entry} tools | help <tool>`,
    '',
    '工具:',
    ...lines,
    '',
    hint,
  ].join('\n');
}

function camel(k: string): string {
  return k.replace(/-([a-z])/g, (_, c) => c.toUpperCase());
}

function coerce(schema: any, raw: string | true): unknown {
  if (raw === true) return true;
  const types = new Set<string>();
  const collect = (s: any) => {
    if (!s) return;
    if (s.type) (Array.isArray(s.type) ? s.type : [s.type]).forEach((t: string) => types.add(t));
    if (s.enum) types.add('enum');
    (s.oneOf ?? s.anyOf ?? []).forEach(collect);
  };
  collect(schema);
  if (types.has('array') && !types.has('object')) {
    const itemSchema = schema.items ?? schema.oneOf?.find((x: any) => x.type === 'array')?.items;
    if (raw.trim().startsWith('[')) return JSON.parse(raw);
    const parts = raw.split(',').map((x) => x.trim()).filter(Boolean);
    if (parts.length === 1 && types.has('string') && raw !== '*' && !raw.includes(',')) return raw;
    return parts.map((x) => coerceScalar(itemSchema, x));
  }
  if (types.has('object') || raw.trim().startsWith('{')) return JSON.parse(raw);
  return coerceScalar(schema, raw);
}

function coerceScalar(schema: any, raw: string): unknown {
  const types = new Set<string>();
  const collect = (s: any) => {
    if (!s) return;
    if (s.type) (Array.isArray(s.type) ? s.type : [s.type]).forEach((t: string) => types.add(t));
    (s.oneOf ?? []).forEach(collect);
  };
  collect(schema);
  if ((types.has('number') || types.has('integer')) && /^-?\d+(\.\d+)?$/.test(raw)) return Number(raw);
  if (types.has('boolean') && (raw === 'true' || raw === 'false')) return raw === 'true';
  return raw;
}

export function main(argv: string[], table = registry, hint = '先运行 capabilities，再按其 workflow 走。'): number {
  const { tools: TOOLS, call: callTool } = table;
  let trace = false;
  const roots: string[] = [];
  const trusted: string[] = [];
  const rest: string[] = [];
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--trace') trace = true;
    else if (argv[i] === '--root') roots.push(argv[++i]);
    else if (argv[i] === '--trust-scripts') trusted.push(argv[++i]);
    else rest.push(argv[i]);
  }
  const [cmd, ...args] = rest;
  const out = (v: unknown) => process.stdout.write(JSON.stringify(v, null, 2) + '\n');
  if (!cmd || cmd === '--help' || cmd === '-h') {
    process.stdout.write(usage(table, hint) + '\n');
    return cmd ? EXIT.OK : EXIT.USAGE;
  }
  if (cmd === 'tools') {
    out({ ok: true, tools: TOOLS.map((t) => ({ name: t.name, title: t.title, description: t.description, writes: t.writes, inputSchema: t.inputSchema })) });
    return EXIT.OK;
  }
  if (cmd === 'help') {
    const t = TOOLS.find((x) => x.name === args[0]);
    if (!t) {
      process.stdout.write(usage(table, hint) + '\n');
      return EXIT.USAGE;
    }
    out({ ok: true, name: t.name, title: t.title, description: t.description, writes: t.writes, inputSchema: t.inputSchema });
    return EXIT.OK;
  }
  const tool = TOOLS.find((t) => t.name === cmd);
  let input: Record<string, unknown> = {};
  try {
    for (let i = 0; i < args.length; i++) {
      const a = args[i];
      if (a === '--json') input = { ...input, ...JSON.parse(args[++i]) };
      else if (a === '--input') input = { ...input, ...JSON.parse(readFileSync(args[++i], 'utf8')) };
      else if (a.startsWith('--')) {
        const key = camel(a.slice(2));
        const next = args[i + 1];
        const val: string | true = next === undefined || next.startsWith('--') ? true : (i++, next);
        input[key] = coerce(tool?.inputSchema?.properties?.[key], val);
      } else {
        out({ ok: false, status: 'usage', errors: [{ code: 'usage', message: `多余的参数 ${a}（参数一律用 --key value 或 --json）` }] });
        return EXIT.USAGE;
      }
    }
  } catch (e) {
    out({ ok: false, status: 'usage', errors: [{ code: 'usage', message: `参数解析失败：${(e as Error).message}` }] });
    return EXIT.USAGE;
  }
  const r = tracedCall('cli', trace, callTool, cmd, input, toolEnv(process.cwd(), roots, trusted));
  out(r.data);
  return r.exitCode;
}

if (import.meta.main ?? (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url))) process.exitCode = main(process.argv.slice(2));
