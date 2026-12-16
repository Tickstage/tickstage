#!/usr/bin/env node
/**
 * studio-agent 的标准 stdio MCP 服务器（@modelcontextprotocol/sdk，版本在 package.json 锁定）。
 * tools/list 与 CLI 的 `tools` 输出来自同一张表；tools/call 走同一个 callTool。
 * stdout 只承载协议消息：后端进程的输出全部被捕获，不会漏进来。不部署、不外发、不提供 shell。
 *
 *   node agent/src/mcp.ts [--root DIR]… [--trust-scripts DIR]…
 */
import { readFileSync, statSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Server } from '@modelcontextprotocol/sdk/server/index.js';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import { CallToolRequestSchema, ListToolsRequestSchema } from '@modelcontextprotocol/sdk/types.js';
import { tracedCall } from './trace.ts';
import { registry, toolEnv } from './tools.ts';
import { AGENT_VERSION, realish, isInside } from './util.ts';

const INSTRUCTIONS = [
  '从零创作统一工程请先调 project_schema(topic=guide)，然后 project_create → project_apply → project_validate → encounter_simulate → encounter_query → encounter_direct(mode=still) → project_balance → 改稿 → project_balance(against) → project_compile。用 fx 参数选择单个特效。未确认的降级保留 blocked。',
  '面向 AI 的方块风特效创作工具。先调用 capabilities 了解可用后端、模块与目标限制，再按其 workflow 走：',
  'schema/examples → create_project → validate（诊断带文件:行、字段、tick、fix）→ patch_json 修正 → render（变体×机位×输出，按哈希只重跑变化部分）',
  '→ report/compare → select → export（能力检查 + 交付包）→ verify_package。',
  '迭代：iterate_start（目标与可改参数表，返回真实帧度量与联系表）→ iterate_step（带理由修改）/ iterate_auto（有界自动）→ iterate_apply 写回最佳或回退；iterate_status 增量读事件，iterate_control 暂停/恢复/取消。',
  '状态区分：invalid（校验失败）、unavailable（未接入/缺后端）、preview（离线预览）、blocked（导出能力被拦）、exported（包已复核，未实机验证）。',
  '本服务器不执行任意命令、不部署、不联网外发。',
].join('\n');

export function createServer(argv: string[] = process.argv.slice(2), table = registry, name = 'studio-agent', instructions = INSTRUCTIONS): Server {
  const { tools: TOOLS, call: callTool } = table;
  let trace = false;
  const roots: string[] = [];
  const trusted: string[] = [];
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--trace') trace = true;
    else if (argv[i] === '--root') roots.push(argv[++i]);
    else if (argv[i] === '--trust-scripts') trusted.push(argv[++i]);
  }
  const env = toolEnv(process.cwd(), roots, trusted);
  const cwd = env.cwd;
  const server = new Server({ name, version: AGENT_VERSION }, { capabilities: { tools: {} }, instructions });

  server.setRequestHandler(ListToolsRequestSchema, async () => ({
    tools: TOOLS.map((t) => ({
      name: t.name,
      title: t.title,
      description: t.description,
      inputSchema: t.inputSchema as any,
      annotations: { title: t.title, readOnlyHint: t.writes === 'none', destructiveHint: false, idempotentHint: t.idempotent ?? (t.writes !== 'project'), openWorldHint: false },
    })),
  }));

  server.setRequestHandler(CallToolRequestSchema, async (req) => {
    const r = tracedCall('mcp', trace, callTool, req.params.name, req.params.arguments ?? {}, env);
    const content: any[] = [{ type: 'text', text: JSON.stringify(r.data, null, 2) }];
    const projectDir = typeof (req.params.arguments as any)?.project === 'string' ? path.resolve(cwd, (req.params.arguments as any).project) : undefined;
    for (const img of r.images ?? []) {
      if (!projectDir) break;
      const abs = path.resolve(projectDir, img);
      try {
        if (!isInside(realish(abs), realish(projectDir)) || !env.ws.roots.some((root) => isInside(realish(abs), root))) continue;
        if (statSync(abs).size > 4 * 1024 * 1024) continue;
        content.push({ type: 'image', data: readFileSync(abs).toString('base64'), mimeType: 'image/png' });
      } catch {
        /* 图片缺失时只返回文本 */
      }
    }
    for (const bytes of r.imageBytes ?? []) {
      if (bytes.length <= 4 * 1024 * 1024) content.push({ type: 'image', data: bytes.toString('base64'), mimeType: 'image/png' });
    }
    return { content, structuredContent: r.data, isError: r.exitCode !== 0 };
  });
  return server;
}

const isMain = !!process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const server = createServer();
  await server.connect(new StdioServerTransport());
}
