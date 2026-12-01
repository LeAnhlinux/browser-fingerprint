import http from 'node:http';
import type { AddressInfo } from 'node:net';
import { Server as ProxyServer } from 'proxy-chain';

async function listen(server: http.Server): Promise<number> {
  await new Promise<void>((r) => server.listen(0, '127.0.0.1', r));
  return (server.address() as AddressInfo).port;
}

export async function startLookupServer(): Promise<{ url: string; hits: number; close(): Promise<void> }> {
  const state = { hits: 0 };
  const server = http.createServer((_req, res) => {
    state.hits++;
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({ status: 'success', query: '203.0.113.9', countryCode: 'jp', timezone: 'Asia/Tokyo' }));
  });
  const port = await listen(server);
  return {
    url: `http://127.0.0.1:${port}/json`,
    get hits() { return state.hits; },
    close: () => new Promise<void>((r) => server.close(() => r())),
  };
}

export async function startUpstreamProxy(): Promise<{ port: number; close(): Promise<void> }> {
  const proxy = new ProxyServer({
    port: 0,
    host: '127.0.0.1',
    prepareRequestFunction: ({ username, password }) => ({ requestAuthentication: username !== 'u' || password !== 'p@ss:1' }),
  });
  await proxy.listen();
  return { port: proxy.port, close: () => proxy.close(true) };
}

export async function startFakeCapMonster(): Promise<{ url: string; requests: { path: string; body: any }[]; close(): Promise<void> }> {
  const requests: { path: string; body: any }[] = [];
  const server = http.createServer((req, res) => {
    let raw = '';
    req.on('data', (c) => (raw += c));
    req.on('end', () => {
      const body = raw ? JSON.parse(raw) : null;
      requests.push({ path: req.url ?? '', body });
      res.setHeader('content-type', 'application/json');
      if (body?.clientKey !== 'KEYHOPLE123') return res.end(JSON.stringify({ errorId: 1, errorCode: 'ERROR_KEY_DOES_NOT_EXIST' }));
      if (req.url === '/getBalance') return res.end(JSON.stringify({ errorId: 0, balance: 12.5 }));
      if (req.url === '/createTask') return res.end(JSON.stringify({ errorId: 0, taskId: 77 }));
      if (req.url === '/getTaskResult') return res.end(JSON.stringify({ errorId: 0, status: 'ready', solution: { gRecaptchaResponse: 'tok' }, cost: '0.0006' }));
      res.statusCode = 404;
      res.end('{}');
    });
  });
  const port = await listen(server);
  return { url: `http://127.0.0.1:${port}`, requests, close: () => new Promise<void>((r) => server.close(() => r())) };
}
