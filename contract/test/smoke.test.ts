import { afterAll, beforeAll, expect, it } from 'vitest';
import { type Target, startTarget } from '../src/harness';

let t: Target;
beforeAll(async () => { t = await startTarget(); });
afterAll(async () => { await t.stop(); });

it('bản cần test khởi động và trả lời /v1/info', async () => {
  const r = await t.call('GET', '/v1/info');
  expect(r.status).toBe(200);
  expect(r.body).toMatchObject({ apiVersion: 1, engineVersion: expect.any(String), hostPlatform: expect.stringMatching(/^(macos|windows|linux)$/) });
});
