import assert from 'node:assert/strict';
import { once } from 'node:events';
import { mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import http from 'node:http';
import https from 'node:https';
import type { AddressInfo, Server } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, test } from 'node:test';
import tls from 'node:tls';

const home = mkdtempSync(join(tmpdir(), 'proxydude-'));
process.env.PROXYDUDE_HOME = home;
const { createProxy } = await import('../src/proxy.ts');
const { createUi } = await import('../src/ui.ts');
const { contextFor, caCertPath } = await import('../src/ca.ts');
const { setRules } = await import('../src/config.ts');
const { flows } = await import('../src/store.ts');
const ca = readFileSync(caCertPath, 'utf8');
tls.setDefaultCACertificates([...tls.getCACertificates(), ca]); // trust the test upstream

const listen = async (server: Server) => {
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return (server.address() as AddressInfo).port;
};
const echo: http.RequestListener = async (req, res) => {
  let body = '';
  for await (const chunk of req) body += chunk;
  res.end(`${req.method} ${req.url} ${body}`);
};
const proxy = createProxy();
const ui = createUi('secret');
const plain = http.createServer(echo);
const secure = https.createServer({ SNICallback: (name, cb) => cb(null, contextFor(name)) }, echo);
let proxyPort = 0, uiPort = 0, plainUrl = '', securePort = 0;

before(async () => {
  proxyPort = await listen(proxy);
  uiPort = await listen(ui.server);
  plainUrl = `http://127.0.0.1:${await listen(plain)}`;
  securePort = await listen(secure);
});
after(() => {
  for (const s of [proxy, ui.server, plain, secure]) {
    s.closeAllConnections();
    s.close();
  }
  rmSync(home, { recursive: true, force: true });
});

const read = async (res: http.IncomingMessage) => {
  let body = '';
  for await (const chunk of res) body += chunk;
  return { status: res.statusCode, body };
};
async function viaProxy(url: string, body?: string) {
  const req = http.request({ port: proxyPort, path: url, method: body ? 'POST' : 'GET', agent: false });
  req.end(body);
  const [res] = await once(req, 'response');
  return read(res);
}

test('CA key is private', () => assert.equal(statSync(join(home, 'ca.key')).mode & 0o777, 0o600));

test('forwards and records HTTP', async () => {
  assert.equal((await viaProxy(`${plainUrl}/a?b=1`, 'hi')).body, 'POST /a?b=1 hi');
  assert.equal(flows.at(-1)?.state, 'done');
  assert.equal(String(flows.at(-1)?.reqBody), 'hi');
});

test('decrypts HTTPS for listed hosts', async () => {
  setRules({ sslHosts: ['localhost'] });
  const connect = http.request({ port: proxyPort, method: 'CONNECT', path: `localhost:${securePort}` });
  connect.end();
  const [, socket] = await once(connect, 'connect');
  const req = http.request({ path: '/tls', createConnection: () => tls.connect({ socket, servername: 'localhost', ca }) });
  req.end();
  const [res] = await once(req, 'response');
  assert.equal((await read(res)).body, 'GET /tls ');
  assert.equal(flows.at(-1)?.url, `https://localhost:${securePort}/tls`);
});

test('map local and map remote', async () => {
  const file = join(home, 'mock.json');
  writeFileSync(file, '{"mock":true}');
  setRules({ mapLocal: [{ pattern: '*/mock', file }], mapRemote: [{ pattern: 'http://old.invalid/*', target: plainUrl }] });
  assert.equal((await viaProxy('http://old.invalid/mock')).body, '{"mock":true}');
  assert.equal((await viaProxy('http://old.invalid/moved')).body, 'GET /moved ');
});

test('breakpoint edits the response', async () => {
  setRules({ breakpoints: [{ pattern: '*/stop', request: false, response: true }] });
  const pending = viaProxy(`${plainUrl}/stop`);
  while (flows.at(-1)?.state !== 'paused') await new Promise((r) => setTimeout(r, 10));
  const res = await fetch(`http://127.0.0.1:${uiPort}/api/flows/${flows.at(-1)!.id}/resume`, {
    method: 'POST',
    headers: { 'x-proxydude-token': 'secret' },
    body: JSON.stringify({ status: 418, body: 'edited' }),
  });
  assert.equal(res.status, 200);
  assert.deepEqual(await pending, { status: 418, body: 'edited' });
});

test('UI API requires the token', async () => {
  assert.equal((await fetch(`http://127.0.0.1:${uiPort}/api/flows`)).status, 401);
});
