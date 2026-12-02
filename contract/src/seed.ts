import { execFileSync } from 'node:child_process';
import { join, resolve } from 'node:path';

export interface Fixture {
  groupId: string;
  proxyHttpId: string;
  proxySocksId: string;
  profileIds: string[];
  extensionId: string;
}

export interface SeedOptions {
  /** Cổng của proxy http mẫu (mặc định 1). */
  proxyHttpPort?: number;
  /** Ghi thêm vào bảng setting. */
  settings?: Record<string, string>;
}

const RUST = resolve(__dirname, '..', '..', 'rust');
const SEED_BIN = join(RUST, 'target', 'debug', 'examples', process.platform === 'win32' ? 'seed_db.exe' : 'seed_db');
let built = false;

function ensureBuilt(): void {
  if (built) return;
  execFileSync('cargo', ['build', '--manifest-path', join(RUST, 'Cargo.toml'), '-p', 'bf-core', '--example', 'seed_db'], { stdio: ['ignore', 'ignore', 'inherit'] });
  built = true;
}

/** Dữ liệu mẫu ghi thẳng vào db.sqlite bằng example `seed_db` của bf-core, trước khi bản cần test khởi động. */
export function seedFixture(dataDir: string, opts: SeedOptions = {}): Fixture {
  ensureBuilt();
  const args = [dataDir];
  if (opts.proxyHttpPort !== undefined) args.push('--proxy-http-port', String(opts.proxyHttpPort));
  for (const [k, v] of Object.entries(opts.settings ?? {})) args.push('--setting', `${k}=${v}`);
  return JSON.parse(execFileSync(SEED_BIN, args, { encoding: 'utf8' })) as Fixture;
}
