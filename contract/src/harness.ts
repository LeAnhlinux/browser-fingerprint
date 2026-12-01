import { type ChildProcess, spawn } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';

const REPO = resolve(__dirname, '..', '..');
const DEFAULT_TARGET = `node ${join(REPO, 'packages', 'api', 'dist', 'serve-main.js')} --data-dir {dataDir} --port {port}`;

const DEFAULT_CLI = `node ${join(REPO, 'packages', 'api', 'dist', 'cli-main.js')}`;
const DEFAULT_MCP = `node ${join(REPO, 'packages', 'api', 'dist', 'mcp-main.js')}`;

export interface CallInit {
  body?: unknown;
  raw?: string;
  headers?: Record<string, string>;
  /** null: không gửi Authorization. Mặc định: token thật. */
  token?: string | null;
}

export interface Target {
  dataDir: string;
  port: number;
  call(method: string, path: string, init?: CallInit): Promise<{ status: number; body: any; headers: Headers }>;
  stop(): Promise<void>;
}

/** Tách lệnh theo khoảng trắng; đường dẫn có khoảng trắng thì bọc trong "..." */
function splitCommand(cmd: string): string[] {
  return (cmd.match(/"[^"]*"|\S+/g) ?? []).map((s) => s.replace(/^"|"$/g, ''));
}

/** Lệnh chạy `bf` (BF_CONTRACT_CLI), đã tách thành [chương trình, ...đối số]. */
export function cliCommand(): string[] {
  return splitCommand(process.env.BF_CONTRACT_CLI ?? DEFAULT_CLI);
}

/** Lệnh chạy máy chủ MCP stdio (BF_CONTRACT_MCP), đã tách thành [chương trình, ...đối số]. */
export function mcpCommand(): string[] {
  return splitCommand(process.env.BF_CONTRACT_MCP ?? DEFAULT_MCP);
}

export async function startTarget(opts: { seed?: (dataDir: string) => void; env?: Record<string, string> } = {}): Promise<Target> {
  const dataDir = mkdtempSync(join(tmpdir(), 'bf-contract-'));
  opts.seed?.(dataDir);
  const template = process.env.BF_CONTRACT_TARGET ?? DEFAULT_TARGET;
  const [cmd, ...args] = splitCommand(template.replaceAll('{dataDir}', dataDir).replaceAll('{port}', '0'));
  const child: ChildProcess = spawn(cmd, args, {
    env: { ...process.env, BF_TEST_SECRETS: '1', ...opts.env },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let stderr = '';
  child.stderr!.on('data', (d) => (stderr += String(d)));
  const port = await new Promise<number>((ok, fail) => {
    const timer = setTimeout(() => fail(new Error(`bf-serve không sẵn sàng sau 30 giây. stderr: ${stderr}`)), 30_000);
    createInterface({ input: child.stdout! }).on('line', (line) => {
      const m = /^READY (\d+)$/.exec(line.trim());
      if (m) {
        clearTimeout(timer);
        ok(Number(m[1]));
      }
    });
    child.once('exit', (code) => {
      clearTimeout(timer);
      fail(new Error(`bf-serve thoát (mã ${code}). stderr: ${stderr}`));
    });
  });
  const token = readFileSync(join(dataDir, 'api-token'), 'utf8').trim();
  return {
    dataDir,
    port,
    async call(method, path, init = {}) {
      const headers: Record<string, string> = { ...(init.headers ?? {}) };
      const tok = init.token === undefined ? token : init.token;
      if (tok !== null) headers.Authorization = `Bearer ${tok}`;
      let body: string | undefined = init.raw;
      if (init.body !== undefined) {
        body = JSON.stringify(init.body);
        headers['content-type'] ??= 'application/json';
      }
      const res = await fetch(`http://127.0.0.1:${port}${path}`, { method, headers, body });
      const text = await res.text();
      let parsed: unknown = text;
      try {
        parsed = JSON.parse(text);
      } catch {
        // giữ dạng chữ
      }
      return { status: res.status, body: parsed, headers: res.headers };
    },
    async stop() {
      if (child.exitCode === null) {
        const exited = new Promise((r) => child.once('exit', r));
        child.kill('SIGTERM');
        await Promise.race([exited, new Promise((r) => setTimeout(r, 10_000))]);
        if (child.exitCode === null) child.kill('SIGKILL');
      }
      rmSync(dataDir, { recursive: true, force: true });
    },
  };
}
