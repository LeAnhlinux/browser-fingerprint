import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { type Target, startTarget } from '../src/harness';

const ENGINES = process.env.BF_CONTRACT_ENGINES_DIR;
const FUTURE = Math.floor(Date.now() / 1000) + 30 * 86_400;

describe.skipIf(!ENGINES)('nhân thật', () => {
  let t: Target;
  beforeAll(async () => { t = await startTarget({ env: { BF_ENGINES_DIR: ENGINES! } }); }, 120_000);
  afterAll(async () => { await t.stop(); });

  it('start ẩn trả cdpUrl; gọi lại trả cùng phiên; cookie nhập và xuất; stop', async () => {
    const p = (await t.call('POST', '/v1/profiles', { body: { name: 'Nhân' } })).body;
    const run = await t.call('POST', `/v1/profiles/${p.id}/start`, { body: { headless: true } });
    expect(run.status).toBe(200);
    expect(run.body.cdpUrl).toMatch(/^ws:\/\/127\.0\.0\.1:\d+\/devtools\/browser\//);
    expect(run.body.headless).toBe(true);
    try {
      expect((await t.call('POST', `/v1/profiles/${p.id}/start`)).body.pid).toBe(run.body.pid);
      const imp = await t.call('POST', `/v1/profiles/${p.id}/cookies`, {
        body: { cookies: [{ domain: '.example.com', name: 'sid', value: 'abc', secure: true, expirationDate: FUTURE }, { domain: '.example.com', name: 'phien', value: 'x' }] },
      });
      expect(imp).toMatchObject({ status: 200, body: { imported: 2, failed: 0, sessionSkipped: 0 } });
      const exp = await t.call('GET', `/v1/profiles/${p.id}/cookies`);
      expect(exp.body.count).toBe(2);
      expect((await t.call('GET', `/v1/profiles/${p.id}`)).body.run).toMatchObject({ pid: run.body.pid });
    } finally {
      expect(await t.call('POST', `/v1/profiles/${p.id}/stop`)).toMatchObject({ status: 200, body: { ok: true } });
    }
    expect((await t.call('GET', `/v1/profiles/${p.id}`)).body.run).toBeNull();
  }, 180_000);

  it('hồ sơ đang tắt: nhập cookie tự mở ẩn rồi đóng; cookie phiên bị bỏ qua và được báo', async () => {
    const p = (await t.call('POST', '/v1/profiles', { body: { name: 'Tắt' } })).body;
    const imp = await t.call('POST', `/v1/profiles/${p.id}/cookies`, {
      body: { cookies: [{ domain: '.example.com', name: 'sid', value: 'abc', expirationDate: FUTURE }, { domain: '.example.com', name: 'phien', value: 'x' }] },
    });
    expect(imp).toMatchObject({ status: 200, body: { imported: 1, sessionSkipped: 1 } });
    expect((await t.call('GET', `/v1/profiles/${p.id}`)).body.run).toBeNull();
  }, 180_000);

  it('đo vân tay trả các trường mà trang web thấy', async () => {
    const p = (await t.call('POST', '/v1/profiles', { body: { name: 'Đo', timezone: 'Asia/Tokyo' } })).body;
    const m = await t.call('POST', `/v1/profiles/${p.id}/fingerprint/measure`);
    expect(m.status).toBe(200);
    expect(m.body).toMatchObject({ timezone: 'Asia/Tokyo', userAgent: expect.any(String), languages: expect.any(Array) });
  }, 180_000);
});
