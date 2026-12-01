#!/usr/bin/env node
import { serve } from './serve';

function arg(name: string): string | undefined {
  const i = process.argv.indexOf(name);
  return i === -1 ? undefined : process.argv[i + 1];
}

async function main(): Promise<void> {
  const dataDir = arg('--data-dir');
  const port = Number(arg('--port') ?? '0');
  if (!dataDir || !Number.isInteger(port) || port < 0 || port > 65535) {
    process.stderr.write('Cách dùng: bf-serve --data-dir <thư mục> --port <cổng>\n');
    process.exit(2);
  }
  const h = await serve({ dataDir, port, env: process.env });
  process.stdout.write(`READY ${h.port}\n`);
  const stop = (): void => {
    void h.close().finally(() => process.exit(0));
  };
  process.once('SIGTERM', stop);
  process.once('SIGINT', stop);
}

main().catch((e: unknown) => {
  process.stderr.write(`${e instanceof Error ? e.message : String(e)}\n`);
  process.exit(1);
});
