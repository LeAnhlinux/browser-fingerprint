import { join } from 'node:path';
import { ProfileStore } from '@bf/core';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { startFakeCapMonster, startLookupServer, startUpstreamProxy } from '../src/fakes';
import { type Target, startTarget } from '../src/harness';
import { type Fixture, seedFixture } from '../src/seed';

let t: Target;
let fx: Fixture;
let lookup: Awaited<ReturnType<typeof startLookupServer>>;
let upstream: Awaited<ReturnType<typeof startUpstreamProxy>>;
let cm: Awaited<ReturnType<typeof startFakeCapMonster>>;

beforeAll(async () => {
  lookup = await startLookupServer();
  upstream = await startUpstreamProxy();
  cm = await startFakeCapMonster();
  t = await startTarget({
    seed: (d) => {
      fx = seedFixture(d);
      const s = new ProfileStore(join(d, 'db.sqlite'));
      s.updateProxy(fx.proxyHttpId, { port: upstream.port });
      s.setSetting('capmonster.key', `t1:${Buffer.from('KEYHOPLE123').toString('base64')}`);
      s.close();
    },
    env: { BF_IP_LOOKUP_URL: lookup.url, BF_CAPMONSTER_BASE_URL: cm.url },
  });
});
afterAll(async () => {
  await t.stop();
  await Promise.all([lookup.close(), upstream.close(), cm.close()]);
});

describe('kiểm tra proxy', () => {
  it('đi qua proxy có mật khẩu (giải mã t1:), lưu IP, quốc gia, múi giờ', async () => {
    const r = await t.call('POST', `/v1/proxies/${fx.proxyHttpId}/check`);
    expect(r.status).toBe(200);
    expect(r.body).toMatchObject({ id: fx.proxyHttpId, lastStatus: 'ok', lastIp: '203.0.113.9', lastCountry: 'JP', lastTimezone: 'Asia/Tokyo', lastError: null, hasPassword: true });
    expect(lookup.hits).toBe(1);
    const listed = (await t.call('GET', '/v1/proxies')).body.find((x: { id: string }) => x.id === fx.proxyHttpId);
    expect(listed.lastIp).toBe('203.0.113.9');
  });

  it('proxy không tồn tại: 404', async () => {
    expect(await t.call('POST', '/v1/proxies/khong-co/check')).toMatchObject({ status: 404, body: { error: 'Không tìm thấy proxy' } });
  });
});

describe('CapMonster', () => {
  it('số dư dùng key đã lưu', async () => {
    expect(await t.call('GET', '/v1/captcha/balance')).toMatchObject({ status: 200, body: { balance: 12.5 } });
    expect(cm.requests.at(-1)).toMatchObject({ path: '/getBalance', body: { clientKey: 'KEYHOPLE123' } });
  });

  it('giải captcha: trả taskId, lời giải và chi phí', async () => {
    const r = await t.call('POST', '/v1/captcha/solve', { body: { task: { type: 'RecaptchaV2TaskProxyless', websiteURL: 'https://example.com', websiteKey: 'k' }, timeoutMs: 20_000 } });
    expect(r.status).toBe(200);
    expect(r.body).toMatchObject({ taskId: 77, solution: { gRecaptchaResponse: 'tok' } });
    // Ghim hành vi của Node: chỉ giữ cost khi CapMonster trả về số; bản giả trả chuỗi nên là null. Bản Rust phải giống.
    expect(r.body.cost).toBeNull();
  });

  it('thân request sai: 400', async () => {
    expect(await t.call('POST', '/v1/captcha/solve', { body: { task: {}, x: 1 } })).toMatchObject({ status: 400, body: { error: 'Thân yêu cầu phải là { "task": {...}, "timeoutMs"?: số }' } });
  });
});
