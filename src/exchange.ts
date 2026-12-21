import { createReadStream } from 'node:fs';
import { stat } from 'node:fs/promises';
import http from 'node:http';
import https from 'node:https';
import { extname } from 'node:path';
import { Readable, Transform, pipeline } from 'node:stream';
import { matches, rules } from './config.ts';
import { BODY_LIMIT, type Flow, decodeBody, header, pause, withoutHeaders } from './store.ts';

const EDIT_LIMIT = 10 * 1024 * 1024;
const HOP_HEADERS = ['connection', 'proxy-connection', 'proxy-authorization', 'keep-alive'];
const MIME: Record<string, string> = {
  '.json': 'application/json', '.js': 'text/javascript', '.html': 'text/html', '.css': 'text/css',
  '.txt': 'text/plain', '.xml': 'application/xml', '.svg': 'image/svg+xml', '.png': 'image/png', '.jpg': 'image/jpeg',
};

export interface Response {
  status: number;
  headers: string[];
  body: Readable;
}

/** Passes a stream through while keeping its first BODY_LIMIT bytes. */
function capture(done: (body: Buffer, size: number) => void): Transform {
  const chunks: Buffer[] = [];
  let size = 0;
  return new Transform({
    transform(chunk: Buffer, _enc, next) {
      if (size < BODY_LIMIT) chunks.push(chunk.subarray(0, BODY_LIMIT - size));
      size += chunk.length;
      next(null, chunk);
    },
    flush(next) {
      done(Buffer.concat(chunks), size);
      next();
    },
  });
}

async function readAll(stream: Readable): Promise<Buffer> {
  const chunks: Buffer[] = [];
  let size = 0;
  for await (const chunk of stream) {
    if ((size += chunk.length) > EDIT_LIMIT) throw new Error('body too large for breakpoint');
    chunks.push(chunk);
  }
  return Buffer.concat(chunks);
}

/** Replaces a body with a fully known one and fixes the framing headers. */
function rebody(headers: string[], body: Buffer, keepEncoding: boolean): string[] {
  const drop = ['content-length', 'transfer-encoding', ...(keepEncoding ? [] : ['content-encoding'])];
  return [...withoutHeaders(headers, ...drop), 'content-length', String(body.length)];
}

async function mapLocal(file: string): Promise<Response> {
  const info = await stat(file);
  if (!info.isFile()) throw new Error(`map local: ${file} is not a file`);
  const headers = ['content-type', MIME[extname(file).toLowerCase()] ?? 'application/octet-stream', 'content-length', String(info.size)];
  return { status: 200, headers, body: createReadStream(file) };
}

function mapRemote(url: URL): URL {
  const rule = rules.mapRemote.find((r) => matches(r.pattern, url.href));
  if (!rule) return url;
  const target = new URL(rule.target);
  if (target.pathname === '/' && !target.search) {
    target.pathname = url.pathname;
    target.search = url.search;
  }
  return target;
}

function send(method: string, url: URL, headers: string[], body: Readable, signal: AbortSignal): Promise<Response> {
  return new Promise((resolve, reject) => {
    const client = url.protocol === 'https:' ? https : http;
    const req = client.request(url, { method, headers: withoutHeaders(headers, ...HOP_HEADERS), signal, setHost: false });
    req.on('response', (res) =>
      resolve({ status: res.statusCode!, headers: withoutHeaders(res.rawHeaders, ...HOP_HEADERS), body: res }),
    );
    req.on('error', reject);
    pipeline(body, req, (err) => err && reject(err));
  });
}

/** Runs one request through the rules (breakpoints, map local/remote) and records it on the flow. */
export async function exchange(flow: Flow, body: Readable, signal: AbortSignal): Promise<Response> {
  let headers = flow.reqHeaders;
  const stops = rules.breakpoints.filter((r) => matches(r.pattern, flow.url));

  if (stops.some((r) => r.request)) {
    const raw = await readAll(body);
    const text = decodeBody(raw, headers);
    const edit = await pause(flow, { phase: 'request', method: flow.method, url: flow.url, headers, body: text }, signal);
    if (edit.abort) throw new Error('aborted at breakpoint');
    const changed = typeof edit.body === 'string' && edit.body !== text;
    const next = changed ? Buffer.from(edit.body!) : raw;
    flow.method = edit.method || flow.method;
    flow.url = edit.url || flow.url;
    headers = edit.headers ?? headers;
    if (next.length || header(headers, 'content-length')) headers = rebody(headers, next, !changed);
    flow.reqHeaders = headers;
    body = Readable.from([next]);
  }

  const request = pipeline(body, capture((b) => (flow.reqBody = b)), () => {});
  const local = rules.mapLocal.find((r) => matches(r.pattern, flow.url));
  let response: Response;
  if (local) {
    request.resume();
    response = await mapLocal(local.file);
  } else {
    const original = new URL(flow.url);
    const target = mapRemote(original);
    if (target.host !== original.host || !header(headers, 'host')) {
      headers = [...withoutHeaders(headers, 'host'), 'host', target.host];
    }
    response = await send(flow.method, target, headers, request, signal);
  }

  if (stops.some((r) => r.response)) {
    const raw = await readAll(response.body);
    const text = decodeBody(raw, response.headers);
    const edit = await pause(
      flow,
      { phase: 'response', status: response.status, headers: response.headers, body: text },
      signal,
    );
    if (edit.abort) throw new Error('aborted at breakpoint');
    const changed = typeof edit.body === 'string' && edit.body !== text;
    const next = changed ? Buffer.from(edit.body!) : raw;
    const head = edit.headers ?? response.headers;
    response = {
      status: edit.status || response.status,
      headers: flow.method === 'HEAD' ? head : rebody(head, next, !changed),
      body: Readable.from([next]),
    };
  }

  flow.status = response.status;
  flow.resHeaders = response.headers;
  const tee = capture((b, size) => {
    flow.resBody = b;
    flow.size = size;
    flow.state = 'done';
    flow.duration = Date.now() - flow.time;
  });
  return { ...response, body: pipeline(response.body, tee, () => {}) };
}
