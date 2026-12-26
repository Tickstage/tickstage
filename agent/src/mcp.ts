#!/usr/bin/env node
import { readFileSync, statSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Server } from '@modelcontextprotocol/sdk/server/index.js';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import { CallToolRequestSchema, ListToolsRequestSchema } from '@modelcontextprotocol/sdk/types.js';
import { tracedCall } from './trace.ts';
import { TOOLS, toolRegistry, toolEnv } from './tools.ts';
import { AGENT_VERSION, realish, isInside } from './util.ts';

const INSTRUCTIONS = [
  '制作 .tick 容器界面时先查询 content_schema，使用 content_check、content_inspect、content_preview，最后 content_build 输出内容包。',
  '用宿主的文件工具直接编辑 tickstage.project.json 及引用的文件。project_schema(topic=guide) 返回最小工程 files。',
  'project_validate 检查工程，render 渲染指定 fx。战斗用 encounter_simulate → encounter_query → encounter_direct，project_balance 做多种子对比。',
  '先 project_compile(mode=check)，仅在明确接受降级后编译。预览不代表实机验收。',
].join('\n');

const exposed = new Set([
  'content_schema', 'content_check', 'content_inspect', 'content_preview', 'content_build', 'content_bundle', 'content_deploy', 'content_test',
  'project_schema', 'project_validate', 'render', 'encounter_simulate',
  'encounter_query', 'encounter_direct', 'project_balance', 'project_compile',
]);
const registry = toolRegistry(TOOLS.filter(tool => exposed.has(tool.name)));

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
  const env = {...toolEnv(process.cwd(), roots, trusted),mcp:true};
  const cwd = env.cwd;
  const server = new Server({ name, version: AGENT_VERSION }, { capabilities: { tools: {} }, instructions });

  server.setRequestHandler(ListToolsRequestSchema, async () => ({
    tools: TOOLS.map((t) => ({
      name: t.name,
      title: t.title,
      description: t.description,
      inputSchema: t.inputSchema as any,
      annotations: { title: t.title, readOnlyHint: t.writes === 'none', destructiveHint: ['content_test','content_deploy'].includes(t.name), idempotentHint: t.idempotent ?? (t.writes !== 'project'), openWorldHint: ['content_test','content_deploy'].includes(t.name) },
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
