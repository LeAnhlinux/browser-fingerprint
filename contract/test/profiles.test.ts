// contract/test/profiles.test.ts
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { type Target, startTarget } from '../src/harness';
import { type Fixture, seedFixture } from '../src/seed';

let t: Target;
let fx: Fixture;
beforeAll(async () => { t = await startTarget({ seed: (d) => { fx = seedFixture(d); } }); });
afterAll(async () => { await t.stop(); });

const PROFILE_KEYS = [
  'acceptLang', 'brand', 'createdAt', 'engineVersion', 'extensionIds', 'fingerprint', 'groupId', 'hardwareConcurrency', 'id',
  'lang', 'lastLaunchedAt', 'name', 'notes', 'platform', 'platformVersion', 'proxyId', 'run', 'screenHeight', 'screenScale',
  'screenWidth', 'seed', 'timezone',
].sort();

describe('dữ liệu mẫu do bản Node ghi được đọc đúng', () => {
  it('danh sách hồ sơ: đủ trường, đúng giá trị, đúng thứ tự tạo', async () => {
    const r = await t.call('GET', '/v1/profiles');
    expect(r.status).toBe(200);
    expect(r.body.map((p: { name: string }) => p.name)).toEqual(['Alpha', 'Beta']);
    for (const p of r.body) expect(Object.keys(p).sort()).toEqual(PROFILE_KEYS);
    const [a, b] = r.body;
    expect(a).toMatchObject({ groupId: fx.groupId, proxyId: fx.proxyHttpId, timezone: 'Asia/Tokyo', lang: 'ja-JP', acceptLang: 'ja-JP,ja', run: null, fingerprint: null, extensionIds: [] });
    expect(b).toMatchObject({ screenWidth: 1366, screenHeight: 768, screenScale: 1, extensionIds: [fx.extensionId], groupId: null });
  });

  it('lọc theo từ khoá và nhóm', async () => {
    expect((await t.call('GET', '/v1/profiles?search=lph')).body.map((p: { name: string }) => p.name)).toEqual(['Alpha']);
    expect((await t.call('GET', `/v1/profiles?groupId=${fx.groupId}`)).body.map((p: { name: string }) => p.name)).toEqual(['Alpha']);
    expect((await t.call('GET', '/v1/profiles?groupId=none')).body.map((p: { name: string }) => p.name)).toEqual(['Beta']);
  });

  it('nhóm và proxy: không bao giờ trả mật khẩu', async () => {
    expect((await t.call('GET', '/v1/groups')).body).toEqual([{ id: fx.groupId, name: 'Nhóm A' }]);
    const proxies = (await t.call('GET', '/v1/proxies')).body;
    expect(proxies).toHaveLength(2);
    const http = proxies.find((x: { id: string }) => x.id === fx.proxyHttpId);
    expect(http).toEqual({
      id: fx.proxyHttpId, protocol: 'http', host: '127.0.0.1', port: 1, username: 'u', hasPassword: true,
      lastCheckedAt: null, lastStatus: null, lastIp: null, lastCountry: null, lastTimezone: null, lastError: null,
    });
    expect(JSON.stringify(proxies)).not.toContain('p@ss');
    expect(JSON.stringify(proxies)).not.toContain('t1:');
  });
});

describe('tạo, sửa, xoá hồ sơ', () => {
  it('kiểm tra đầu vào: đúng mã và đúng thông báo', async () => {
    const cases: [unknown, number, string][] = [
      [{ name: 'a', seed: 5 }, 400, 'Trường không được hỗ trợ: seed'],
      [{ name: '' }, 400, 'Tên hồ sơ không được để trống'],
      [{ name: 'a', timezone: 'Sao/Hoa' }, 400, 'Múi giờ không hợp lệ'],
      [{ name: 'a', lang: 'en US' }, 400, 'Ngôn ngữ không hợp lệ'],
      [{ name: 'a', groupId: 'khong-co' }, 404, 'Không tìm thấy nhóm'],
      [{ name: 'a', proxyId: 'khong-co' }, 404, 'Không tìm thấy proxy'],
      [{ name: 'a', screenWidth: 100 }, 400, 'Cần nhập cả chiều rộng và chiều cao màn hình'],
    ];
    for (const [body, status, error] of cases) {
      expect(await t.call('POST', '/v1/profiles', { body })).toMatchObject({ status, body: { error } });
    }
  });

  it('tạo: 201, chuẩn hoá múi giờ, gán extension, seed là số nguyên dương', async () => {
    const r = await t.call('POST', '/v1/profiles', {
      body: { name: 'Hồ sơ 1', timezone: 'asia/tokyo', lang: 'vi-VN', screenWidth: 1920, screenHeight: 1080, screenScale: 2, hardwareConcurrency: 8, platform: 'windows', extensionIds: [fx.extensionId] },
    });
    expect(r.status).toBe(201);
    expect(r.body).toMatchObject({ name: 'Hồ sơ 1', timezone: 'Asia/Tokyo', lang: 'vi-VN', platform: 'windows', hardwareConcurrency: 8, brand: 'Chrome', extensionIds: [fx.extensionId], run: null, engineVersion: null, lastLaunchedAt: null });
    expect(Number.isInteger(r.body.seed) && r.body.seed > 0 && r.body.seed < 2 ** 31).toBe(true);
    expect(r.body.id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
  });

  it('sửa: null xoá giá trị, seed không đổi; đổi vân tay thì seed đổi', async () => {
    const p = (await t.call('POST', '/v1/profiles', { body: { name: 'Sửa', hardwareConcurrency: 4 } })).body;
    const u = await t.call('PATCH', `/v1/profiles/${p.id}`, { body: { notes: 'ghi chú', hardwareConcurrency: null } });
    expect(u).toMatchObject({ status: 200, body: { notes: 'ghi chú', hardwareConcurrency: null, seed: p.seed } });
    const g = await t.call('POST', `/v1/profiles/${p.id}/fingerprint/regenerate`);
    expect(g.status).toBe(200);
    expect(g.body.seed).not.toBe(p.seed);
  });

  it('xoá: lần đầu ok, lần hai 404; hồ sơ không tồn tại 404', async () => {
    const p = (await t.call('POST', '/v1/profiles', { body: { name: 'Xoá' } })).body;
    expect(await t.call('DELETE', `/v1/profiles/${p.id}`)).toMatchObject({ status: 200, body: { ok: true } });
    expect(await t.call('DELETE', `/v1/profiles/${p.id}`)).toMatchObject({ status: 404, body: { error: 'Không tìm thấy hồ sơ' } });
    expect(await t.call('GET', '/v1/profiles/khong-co')).toMatchObject({ status: 404, body: { error: 'Không tìm thấy hồ sơ' } });
  });

  it('start và cookies: kiểm tra thân request trước khi chạy gì', async () => {
    const id = fx.profileIds[1];
    expect(await t.call('POST', `/v1/profiles/${id}/start`, { body: { headless: 'x' } })).toMatchObject({ status: 400, body: { error: 'Thân yêu cầu chỉ nhận { "headless": true | false }' } });
    expect(await t.call('POST', `/v1/profiles/${id}/cookies`, { body: { text: 'a', cookies: [] } })).toMatchObject({
      status: 400, body: { error: 'Thân yêu cầu phải có đúng một trong hai trường: "text" (chuỗi) hoặc "cookies" (mảng)' },
    });
  });
});
