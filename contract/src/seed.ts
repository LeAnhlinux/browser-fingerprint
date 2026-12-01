import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { ProfileStore } from '@bf/core';

export interface Fixture {
  groupId: string;
  proxyHttpId: string;
  proxySocksId: string;
  profileIds: string[];
  extensionId: string;
}

const t1 = (s: string): string => `t1:${Buffer.from(s, 'utf8').toString('base64')}`;

/** Dữ liệu mẫu ghi thẳng vào db.sqlite bằng store của bản Node, trước khi bản cần test khởi động. */
export function seedFixture(dataDir: string): Fixture {
  const store = new ProfileStore(join(dataDir, 'db.sqlite'));
  try {
    const g = store.createGroup('Nhóm A');
    const http = store.createProxy({ protocol: 'http', host: '127.0.0.1', port: 1, username: 'u', passwordEncrypted: t1('p@ss:1') });
    const socks = store.createProxy({ protocol: 'socks5', host: 'proxy.example', port: 1080, username: null, passwordEncrypted: null });
    const extDir = join(dataDir, 'extensions', 'ext-mau');
    mkdirSync(extDir, { recursive: true });
    writeFileSync(join(extDir, 'manifest.json'), JSON.stringify({ manifest_version: 3, name: 'Mẫu', version: '1.0' }));
    const ext = store.createExtension({ id: 'ext-mau', name: 'Mẫu', version: '1.0', path: extDir });
    const a = store.createProfile({ name: 'Alpha', groupId: g.id, proxyId: http.id, timezone: 'Asia/Tokyo', lang: 'ja-JP', acceptLang: 'ja-JP,ja' });
    const b = store.createProfile({ name: 'Beta', screenWidth: 1366, screenHeight: 768, screenScale: 1 });
    store.setGroupExtensions(g.id, [ext.id]);
    store.setProfileExtensions(b.id, [ext.id]);
    return { groupId: g.id, proxyHttpId: http.id, proxySocksId: socks.id, profileIds: [a.id, b.id], extensionId: ext.id };
  } finally {
    store.close();
  }
}
