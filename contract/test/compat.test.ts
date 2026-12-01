import { execFileSync } from 'node:child_process';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { ProfileStore } from '@bf/core';
import { describe, expect, it } from 'vitest';
import { seedFixture } from '../src/seed';

const MANIFEST = resolve(__dirname, '..', '..', 'rust', 'Cargo.toml');
const cargo = (example: string, db: string): any =>
  JSON.parse(execFileSync('cargo', ['run', '--quiet', '--manifest-path', MANIFEST, '-p', 'bf-core', '--example', example, '--', db], { encoding: 'utf8', maxBuffer: 16 << 20 }));

function nodeDump(db: string): any {
  const s = new ProfileStore(db);
  try {
    return {
      profiles: s.listProfiles(),
      groups: s.listGroups(),
      proxies: s.listProxies(),
      extensions: s.listExtensions(),
      profileLinks: s.profileExtensionLinks(),
      groupLinks: s.groupExtensionLinks(),
      settings: { 'capmonster.key': s.getSetting('capmonster.key') },
      snapshots: s.getFingerprintSnapshots(),
    };
  } finally {
    s.close();
  }
}

describe('database dùng chung hai chiều', () => {
  it('Rust đọc database do bản Node ghi, ra đúng từng giá trị', () => {
    const dir = mkdtempSync(join(tmpdir(), 'bf-compat-'));
    seedFixture(dir);
    const db = join(dir, 'db.sqlite');
    const s = new ProfileStore(db);
    const p = s.listProfiles()[0];
    s.saveFingerprintSnapshot(p.id, 'k', { measuredAt: 1, engineVersion: '148', userAgent: 'UA', platform: 'MacIntel', cores: 8, memory: 8, gpuVendor: null, gpuRenderer: null, languages: ['ja-JP'], timezone: 'Asia/Tokyo' });
    s.setSetting('capmonster.key', 't1:S0VZ');
    s.close();
    expect(cargo('dump_db', db)).toEqual(nodeDump(db));
  });

  it('Node đọc database do Rust ghi, ra đúng từng giá trị', () => {
    const db = join(mkdtempSync(join(tmpdir(), 'bf-compat-')), 'db.sqlite');
    const written = cargo('write_db', db);
    expect(nodeDump(db)).toEqual(written);
    expect(written.profiles[0]).toMatchObject({ name: 'Từ Rust', screenScale: 1.25, engineVersion: '148.0.7778.215' });
  });
});
