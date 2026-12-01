import { type ChildProcess, spawn } from 'node:child_process';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { mcpCommand, startTarget, type Target } from '../src/harness';

const TOOLS = ['list_profiles', 'get_profile', 'create_profile', 'update_profile', 'delete_profile', 'start_profile', 'stop_profile', 'import_cookies', 'export_cookies', 'list_groups', 'list_proxies', 'check_proxy', 'captcha_balance', 'solve_captcha'];

let t: Target;
let child: ChildProcess;
let nextId = 1;
const waiting = new Map<number, (m: any) => void>();
let exited: Promise<number | null>;

beforeAll(async () => {
  t = await startTarget();
  const [cmd, ...args] = mcpCommand();
  child = spawn(cmd, args, {
    env: {
      ...process.env,
      BF_API_PORT: String(t.port),
      BF_API_TOKEN_FILE: join(t.dataDir, 'api-token'),
      BF_MCP_FILE_DIR: mkdtempSync(join(tmpdir(), 'bf-contract-mcp-')),
    },
    stdio: ['pipe', 'pipe', 'ignore'],
  });
  exited = new Promise((r) => child.once('exit', (c) => r(c)));
  createInterface({ input: child.stdout! }).on('line', (line) => {
    if (!line.trim()) return;
    const m = JSON.parse(line);
    waiting.get(m.id)?.(m);
  });
});
afterAll(async () => {
  if (child.exitCode === null) child.kill('SIGKILL');
  await t.stop();
});

function rpc(method: string, params?: unknown): Promise<any> {
  const id = nextId++;
  return new Promise((ok, fail) => {
    const timer = setTimeout(() => fail(new Error(`MCP không trả lời ${method}`)), 20_000);
    waiting.set(id, (m) => {
      clearTimeout(timer);
      ok(m);
    });
    child.stdin!.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
  });
}
const call = (name: string, args: unknown) => rpc('tools/call', { name, arguments: args });

describe('bf mcp', () => {
  it('kịch bản đầy đủ', async () => {
    const init = await rpc('initialize', { protocolVersion: '2025-03-26', capabilities: {}, clientInfo: { name: 'contract', version: '0' } });
    expect(init.result.protocolVersion).toBe('2025-03-26');
    expect(init.result.serverInfo.name).toBe('browser-fingerprint');
    child.stdin!.write(`${JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' })}\n`);

    const list = await rpc('tools/list');
    expect(list.result.tools.map((x: any) => x.name)).toEqual(TOOLS);
    for (const tool of list.result.tools) expect(tool.inputSchema.type).toBe('object');

    const created = await call('create_profile', { name: 'Qua MCP' });
    expect(JSON.parse(created.result.content[0].text).name).toBe('Qua MCP');

    const missing = await call('get_profile', { id: 'khong-co' });
    expect(missing.result.isError).toBe(true);
    expect(missing.result.content[0].text).toBe('Không tìm thấy hồ sơ');

    const cookies = await call('export_cookies', { id: 'x', fileName: '../a' });
    expect(cookies.result.isError).toBe(true);
    expect(cookies.result.content[0].text.startsWith('fileName không hợp lệ')).toBe(true);
  });

  it('đóng stdin thì thoát mã 0', async () => {
    child.stdin!.end();
    expect(await exited).toBe(0);
  });
});
