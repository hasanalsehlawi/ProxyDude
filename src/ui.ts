import { randomBytes, timingSafeEqual } from 'node:crypto';
import { readFileSync } from 'node:fs';
import http, { type IncomingMessage } from 'node:http';
import type { AddressInfo } from 'node:net';
import { Readable } from 'node:stream';
import { caCertPath } from './ca.ts';
import { rules, setRules } from './config.ts';
import { exchange } from './exchange.ts';
import { type Flow, addFlow, decodeBody, fail, flows, resume, withoutHeaders } from './store.ts';

const asset = (name: string) => readFileSync(new URL(`../public/${name}`, import.meta.url));
const ASSETS: Record<string, [string, Buffer]> = {
  '/': ['text/html', asset('index.html')],
  '/app.js': ['text/javascript', asset('app.js')],
  '/style.css': ['text/css', asset('style.css')],
};

const summary = (f: Flow) => ({
  id: f.id, time: f.time, method: f.method, url: f.url, status: f.status,
  size: f.size, duration: f.duration, state: f.state,
});

const detail = (f: Flow) => ({
  ...summary(f), error: f.error, paused: f.paused,
  reqHeaders: f.reqHeaders, reqBody: decodeBody(f.reqBody, f.reqHeaders),
  resHeaders: f.resHeaders, resBody: decodeBody(f.resBody, f.resHeaders),
});

function search(query: string): Flow[] {
  const q = query.toLowerCase();
  if (!q) return flows;
  return flows.filter((f) =>
    [f.method, f.url, f.status, ...f.reqHeaders, ...(f.resHeaders ?? []),
      decodeBody(f.reqBody, f.reqHeaders), decodeBody(f.resBody, f.resHeaders)]
      .some((v) => String(v ?? '').toLowerCase().includes(q)),
  );
}

async function readJson(req: IncomingMessage) {
  let body = '';
  for await (const chunk of req) {
    if ((body += chunk).length > 12 * 1024 * 1024) throw new Error('request too large');
  }
  return JSON.parse(body || '{}');
}

/** Composer / repeat: issues a request through the same rules as proxied traffic. */
function compose(input: { method?: string; url?: string; headers?: string[]; body?: string }): number {
  const url = URL.parse(input.url ?? '');
  if (!url || !/^https?:$/.test(url.protocol)) throw new Error('URL must be http(s)');
  const method = (input.method || 'GET').toUpperCase();
  const body = Buffer.from(input.body ?? '');
  const headers = withoutHeaders(input.headers ?? [], 'content-length', 'transfer-encoding');
  if (body.length) headers.push('content-length', String(body.length));
  const flow = addFlow({ method, url: url.href, reqHeaders: headers });
  exchange(flow, Readable.from([body]), AbortSignal.timeout(300_000))
    .then((res) => res.body.on('error', (err) => fail(flow, err)).resume())
    .catch((err) => fail(flow, err));
  return flow.id;
}

export function createUi(token: string = randomBytes(24).toString('hex')): { server: http.Server; token: string } {
  const expected = Buffer.from(token);

  const server = http.createServer(async (req, res) => {
    const json = (status: number, data: unknown) =>
      res.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store' }).end(JSON.stringify(data));
    res.setHeader('content-security-policy', "default-src 'self'; frame-ancestors 'none'");
    res.setHeader('x-content-type-options', 'nosniff');
    res.setHeader('referrer-policy', 'no-referrer');

    // Rejecting unknown Host headers blocks DNS rebinding.
    const { port } = server.address() as AddressInfo;
    if (![`127.0.0.1:${port}`, `localhost:${port}`].includes(req.headers.host ?? '')) return res.writeHead(403).end();

    const { pathname, searchParams } = new URL(req.url!, 'http://ui');
    if (req.method === 'GET' && ASSETS[pathname]) {
      const [type, content] = ASSETS[pathname];
      return res.writeHead(200, { 'content-type': `${type}; charset=utf-8` }).end(content);
    }
    if (req.method === 'GET' && pathname === '/ca.pem') {
      return res.writeHead(200, { 'content-type': 'application/x-x509-ca-cert' }).end(readFileSync(caCertPath));
    }

    const given = Buffer.from(String(req.headers['x-proxydude-token'] ?? ''));
    if (given.length !== expected.length || !timingSafeEqual(given, expected)) return json(401, { error: 'unauthorized' });

    try {
      const [, id, action] = pathname.match(/^\/api\/flows\/(\d+)(\/resume)?$/) ?? [];
      const route = `${req.method} ${id ? `/api/flows/:id${action ?? ''}` : pathname}`;
      const flow = flows.find((f) => f.id === Number(id));
      switch (route) {
        case 'GET /api/flows':
          return json(200, search(searchParams.get('q') ?? '').map(summary));
        case 'DELETE /api/flows':
          flows.splice(0, flows.length, ...flows.filter((f) => f.state === 'paused'));
          return json(200, {});
        case 'GET /api/flows/:id':
          return flow ? json(200, detail(flow)) : json(404, { error: 'not found' });
        case 'POST /api/flows/:id/resume':
          return resume(Number(id), await readJson(req)) ? json(200, {}) : json(409, { error: 'not paused' });
        case 'GET /api/rules':
          return json(200, rules);
        case 'PUT /api/rules':
          setRules(await readJson(req));
          return json(200, rules);
        case 'POST /api/send':
          return json(200, { id: compose(await readJson(req)) });
        default:
          return json(404, { error: 'not found' });
      }
    } catch (err) {
      return json(400, { error: (err as Error).message });
    }
  });

  return { server, token };
}
