import { execFile } from 'node:child_process';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { cliCommand, startTarget, type Target } from '../src/harness';

let t: Target;
beforeAll(async () => {
  t = await startTarget();
});
afterAll(async () => {
  await t.stop();
});

function bf(args: string[], tokenFile = join(t.dataDir, 'api-token')): Promise<{ code: number; stdout: string; stderr: string }> {
  const [cmd, ...pre] = cliCommand();
  return new Promise((ok) => {
    execFile(cmd, [...pre, ...args], { env: { ...process.env, BF_API_PORT: String(t.port), BF_API_TOKEN_FILE: tokenFile }, timeout: 30_000 }, (err, stdout, stderr) => {
      ok({ code: err ? ((err as any).code as number) : 0, stdout: String(stdout), stderr: String(stderr) });
    });
  });
}

describe('bf CLI', () => {
  it('kịch bản đầy đủ', async () => {
    const created = await bf(['create', 'Mot', '--json']);
    expect(created.code).toBe(0);
    const profile = JSON.parse(created.stdout);
    expect(profile.name).toBe('Mot');
    const id = profile.id as string;

    const list = await bf(['list']);
    expect(list.code).toBe(0);
    expect(list.stdout.split('\n')).toContain(`${id}\tMot\tsẵn sàng`);

    const bad = await bf(['update', id, '--timezone', 'Sao/Hoa']);
    expect(bad.code).toBe(1);
    expect(bad.stderr).toContain('Lỗi: Múi giờ không hợp lệ');

    const missing = await bf(['show', 'khong-co']);
    expect(missing.code).toBe(1);
    expect(missing.stderr).toContain('Lỗi: Không tìm thấy hồ sơ');

    const bogus = await bf(['bogus']);
    expect(bogus.code).toBe(2);
    expect(bogus.stderr).toContain('Không có lệnh: bogus');
    expect(bogus.stderr).toContain('Cách dùng: bf');

    expect((await bf(['groups'])).code).toBe(0);
    expect((await bf(['proxies'])).code).toBe(0);

    const del = await bf(['delete', id]);
    expect(del.code).toBe(0);
    expect(del.stdout).toContain(`Đã xoá ${id}`);
  });

  it('token sai', async () => {
    const f = join(mkdtempSync(join(tmpdir(), 'bf-contract-tok-')), 'token');
    writeFileSync(f, 'b'.repeat(64));
    const r = await bf(['list'], f);
    expect(r.code).toBe(1);
    expect(r.stderr).toContain('Lỗi: Thiếu hoặc sai token');
  });
});
