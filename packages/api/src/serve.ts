import { Core, type SecretBox } from '@bf/core';
import { startApiServer } from './server';
import { resolve } from 'node:path';
import { defaultDataDir, loadOrCreateToken, tokenPath } from './token';

export interface ServeOptions {
  dataDir: string;
  port: number;
  env: NodeJS.ProcessEnv;
}

export interface ServeHandle {
  port: number;
  close(): Promise<void>;
}

/** Mã hoá chỉ dùng cho test: không bí mật gì, chỉ để hai bản Node và Rust đọc được dữ liệu mẫu của nhau. */
export const testSecrets: SecretBox = {
  encrypt: (plain) => `t1:${Buffer.from(plain, 'utf8').toString('base64')}`,
  decrypt: (cipher) => {
    if (!cipher.startsWith('t1:')) throw new Error('Không giải mã được');
    return Buffer.from(cipher.slice(3), 'base64').toString('utf8');
  },
};

/** Dựng Core và API HTTP không cần Electron, cho bộ test hộp đen. Không bao giờ dùng với dữ liệu thật. */
export async function serve(opts: ServeOptions): Promise<ServeHandle> {
  if (opts.env.BF_TEST_SECRETS !== '1') throw new Error('bf-serve chỉ dùng cho test: cần BF_TEST_SECRETS=1');
  if (resolve(opts.dataDir) === resolve(defaultDataDir())) throw new Error('bf-serve không được chạy trên thư mục dữ liệu thật của app');
  const core = new Core({
    dataDir: opts.dataDir,
    secrets: testSecrets,
    ...(opts.env.BF_ENGINES_DIR ? { enginesDir: opts.env.BF_ENGINES_DIR } : {}),
    ...(opts.env.BF_IP_LOOKUP_URL ? { lookupUrl: opts.env.BF_IP_LOOKUP_URL } : {}),
    ...(opts.env.BF_CAPMONSTER_BASE_URL ? { capmonster: { baseUrl: opts.env.BF_CAPMONSTER_BASE_URL } } : {}),
  });
  await core.init();
  const token = loadOrCreateToken(tokenPath(opts.dataDir));
  try {
    const server = await startApiServer({ core, token, port: opts.port });
    return {
      port: server.port,
      close: async () => {
        await server.close().catch(() => {});
        await core.shutdown();
      },
    };
  } catch (e) {
    await core.shutdown();
    throw e;
  }
}
