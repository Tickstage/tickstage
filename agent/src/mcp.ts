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
import { TOOLS, callTool, toolEnv } from './tools.ts';
import { AGENT_VERSION } from './util.ts';

const INSTRUCTIONS = [
  '面向 AI 的方块风特效创作工具。先调用 capabilities 了解可用后端、模块与目标限制，再按其 workflow 走：',
  'schema/examples → create_project → validate（诊断带文件:行、字段、tick、fix）→ patch_json 修正 → render（变体×机位×输出，按哈希只重跑变化部分）',
  '→ report/compare → select → export（能力检查 + 交付包）→ verify_package。',
  '状态区分：invalid（校验失败）、unavailable（未接入/缺后端）、preview（离线预览）、blocked（导出能力被拦）、exported（包已复核，未实机验证）。',
  '本服务器不执行任意命令、不部署、不联网外发。',
].join('\n');

export function createServer(argv: string[] = process.argv.slice(2)): Server {
  const roots: string[] = [];
  const trusted: string[] = [];
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--root') roots.push(argv[++i]);
    else if (argv[i] === '--trust-scripts') trusted.push(argv[++i]);
  }
  const env = toolEnv(process.cwd(), roots, trusted);
  const cwd = env.cwd;
  const server = new Server({ name: 'studio-agent', version: AGENT_VERSION }, { capabilities: { tools: {} }, instructions: INSTRUCTIONS });

  server.setRequestHandler(ListToolsRequestSchema, async () => ({
    tools: TOOLS.map((t) => ({
      name: t.name,
      title: t.title,
      description: t.description,
      inputSchema: t.inputSchema as any,
      annotations: { title: t.title, readOnlyHint: t.writes === 'none', destructiveHint: false, idempotentHint: t.writes !== 'project', openWorldHint: false },
    })),
  }));

  server.setRequestHandler(CallToolRequestSchema, async (req) => {
    const r = callTool(req.params.name, req.params.arguments ?? {}, env);
    const content: any[] = [{ type: 'text', text: JSON.stringify(r.data, null, 2) }];
    const projectDir = typeof (req.params.arguments as any)?.project === 'string' ? path.resolve(cwd, (req.params.arguments as any).project) : undefined;
    for (const img of r.images ?? []) {
      if (!projectDir) break;
      const abs = path.resolve(projectDir, img);
      try {
        if (statSync(abs).size > 4 * 1024 * 1024) continue;
        content.push({ type: 'image', data: readFileSync(abs).toString('base64'), mimeType: 'image/png' });
      } catch {
        /* 图片缺失时只返回文本 */
      }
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
