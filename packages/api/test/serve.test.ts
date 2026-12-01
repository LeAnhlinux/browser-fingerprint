import { mkdtempSync, readFileSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { serve, testSecrets } from '../src/serve';
import { defaultDataDir } from '../src/token';

describe('serve (bf-serve)', () => {
  it('từ chối chạy nếu không có BF_TEST_SECRETS=1', async () => {
    const dataDir = mkdtempSync(join(tmpdir(), 'bf-serve-'));
    await expect(serve({ dataDir, port: 0, env: {} })).rejects.toThrow('bf-serve chỉ dùng cho test: cần BF_TEST_SECRETS=1');
  });

  it('từ chối chạy trên thư mục dữ liệu thật của app', async () => {
    await expect(serve({ dataDir: defaultDataDir(), port: 0, env: { BF_TEST_SECRETS: '1' } })).rejects.toThrow('bf-serve không được chạy trên thư mục dữ liệu thật của app');
  });

  it('dựng API trên thư mục tạm, tạo token 600, trả lời /v1/info', async () => {
    const dataDir = mkdtempSync(join(tmpdir(), 'bf-serve-'));
    const h = await serve({ dataDir, port: 0, env: { BF_TEST_SECRETS: '1' } });
    try {
      const token = readFileSync(join(dataDir, 'api-token'), 'utf8').trim();
      expect(token).toMatch(/^[0-9a-f]{64}$/);
      if (process.platform !== 'win32') expect(statSync(join(dataDir, 'api-token')).mode & 0o777).toBe(0o600);
      const res = await fetch(`http://127.0.0.1:${h.port}/v1/info`, { headers: { Authorization: `Bearer ${token}` } });
      expect(res.status).toBe(200);
      expect(await res.json()).toMatchObject({ apiVersion: 1 });
    } finally {
      await h.close();
    }
  });

  it('mã hoá test có tiền tố t1: và giải được', () => {
    expect(testSecrets.encrypt('p@ss')).toBe(`t1:${Buffer.from('p@ss').toString('base64')}`);
    expect(testSecrets.decrypt(testSecrets.encrypt('xin chào'))).toBe('xin chào');
    expect(() => testSecrets.decrypt('v10abc')).toThrow('Không giải mã được');
  });
});
