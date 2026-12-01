// contract/test/http.test.ts
import { readFileSync } from 'node:fs';
import { request } from 'node:http';
import { join } from 'node:path';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { type Target, startTarget } from '../src/harness';

let t: Target;
beforeAll(async () => { t = await startTarget(); });
afterAll(async () => { await t.stop(); });

describe('bảo mật và định tuyến', () => {
  it('thiếu hoặc sai token: 401 kèm WWW-Authenticate', async () => {
    for (const token of [null, 'sai']) {
      const r = await t.call('GET', '/v1/info', { token });
      expect(r.status).toBe(401);
      expect(r.body).toEqual({ error: 'Thiếu hoặc sai token' });
      expect(r.headers.get('www-authenticate')).toBe('Bearer');
    }
  });

  it('có Origin: 403, kể cả khi token đúng', async () => {
    const r = await t.call('GET', '/v1/info', { headers: { Origin: 'https://evil.example' } });
    expect(r).toMatchObject({ status: 403, body: { error: 'Không nhận yêu cầu từ trang web' } });
  });

  it('Host lạ: 403 (chặn DNS rebinding)', async () => {
    // fetch (undici) bỏ qua header Host tự đặt, nên dùng node:http trực tiếp
    const token = readFileSync(join(t.dataDir, 'api-token'), 'utf8').trim();
    const r = await new Promise<{ status: number; body: unknown }>((ok, fail) => {
      const req = request({ host: '127.0.0.1', port: t.port, path: '/v1/info', method: 'GET', headers: { Host: 'evil.example', Authorization: `Bearer ${token}` } }, (res) => {
        let text = '';
        res.on('data', (d) => (text += d));
        res.on('end', () => ok({ status: res.statusCode ?? 0, body: JSON.parse(text) }));
      });
      req.on('error', fail);
      req.end();
    });
    expect(r).toMatchObject({ status: 403, body: { error: 'Host không hợp lệ' } });
  });

  it('đường dẫn lạ 404, sai phương thức 405', async () => {
    expect(await t.call('GET', '/v1/khong-co')).toMatchObject({ status: 404, body: { error: 'Không tìm thấy đường dẫn' } });
    expect(await t.call('DELETE', '/v1/info')).toMatchObject({ status: 405, body: { error: 'Phương thức không được hỗ trợ' } });
  });

  it('thân request: sai Content-Type 415, JSON hỏng 400, không phải object 400, quá 6 MB 413', async () => {
    expect(await t.call('POST', '/v1/profiles', { raw: '{"name":"x"}', headers: { 'content-type': 'text/plain' } })).toMatchObject({ status: 415, body: { error: 'Content-Type phải là application/json' } });
    expect(await t.call('POST', '/v1/profiles', { raw: '{bad', headers: { 'content-type': 'application/json' } })).toMatchObject({ status: 400, body: { error: 'JSON không hợp lệ' } });
    expect(await t.call('POST', '/v1/profiles', { body: [] })).toMatchObject({ status: 400, body: { error: 'Thân yêu cầu phải là một đối tượng JSON' } });
    const big = await t.call('POST', '/v1/profiles', { raw: `{"name":"${'x'.repeat(6_000_001)}"}`, headers: { 'content-type': 'application/json' } });
    expect(big).toMatchObject({ status: 413, body: { error: 'Nội dung quá lớn (tối đa 6 MB)' } });
  });

  it('phản hồi luôn là JSON, không cache, nosniff', async () => {
    const r = await t.call('GET', '/v1/info');
    expect(r.headers.get('content-type')).toBe('application/json; charset=utf-8');
    expect(r.headers.get('cache-control')).toBe('no-store');
    expect(r.headers.get('x-content-type-options')).toBe('nosniff');
  });
});
