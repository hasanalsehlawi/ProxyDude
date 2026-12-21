import http, { type IncomingMessage } from 'node:http';
import https from 'node:https';
import net from 'node:net';
import { pipeline, type Duplex } from 'node:stream';
import tls from 'node:tls';
import { contextFor } from './ca.ts';
import { matches, rules } from './config.ts';
import { exchange } from './exchange.ts';
import { addFlow, fail, withoutHeaders } from './store.ts';

const intercepted = new WeakMap<Duplex, string>(); // TLS socket -> CONNECT authority

export function createProxy(): http.Server {
  const server = http.createServer();

  const targetUrl = (req: IncomingMessage): URL | null => {
    const authority = intercepted.get(req.socket);
    const url = authority ? URL.parse(`https://${authority}${req.url}`) : URL.parse(req.url!);
    if (!url || !(authority || url.protocol === 'http:')) return null;
    const { port } = server.address() as net.AddressInfo;
    const loop = ['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname) && Number(url.port || 80) === port;
    return loop ? null : url;
  };

  server.on('request', async (req, res) => {
    const url = targetUrl(req);
    if (!url) return res.writeHead(400).end('ProxyDude: not a proxy request');
    const flow = addFlow({ method: req.method!, url: url.href, reqHeaders: req.rawHeaders });
    const abort = new AbortController();
    res.on('close', () => {
      if (res.writableFinished) return;
      abort.abort();
      if (flow.state !== 'error') fail(flow, 'connection closed');
    });
    try {
      const response = await exchange(flow, req, abort.signal);
      res.writeHead(response.status, response.headers);
      pipeline(response.body, res, (err) => err && fail(flow, err));
    } catch (err) {
      fail(flow, err);
      if (res.headersSent) return res.destroy();
      res.writeHead(502, { 'content-type': 'text/plain' }).end(`ProxyDude: ${flow.error}`);
    }
  });

  // WebSocket and other upgrades are relayed; frames are not inspected.
  server.on('upgrade', (req, socket, head) => {
    const url = targetUrl(req);
    if (!url) return socket.destroy();
    const flow = addFlow({ method: req.method!, url: url.href, reqHeaders: req.rawHeaders });
    const client = url.protocol === 'https:' ? https : http;
    const upstream = client.request(url, {
      headers: withoutHeaders(req.rawHeaders, 'proxy-connection', 'proxy-authorization'),
      setHost: false,
    });
    const abort = (err: unknown) => (fail(flow, err), socket.destroy());
    socket.on('error', abort);
    upstream.on('error', abort);
    upstream.on('response', (res) => abort(`upgrade refused: ${res.statusCode}`));
    upstream.on('upgrade', (res, remote, remoteHead) => {
      flow.status = res.statusCode;
      flow.resHeaders = res.rawHeaders;
      flow.state = 'done';
      const lines = res.rawHeaders.map((v, i) => (i % 2 ? `${v}\r\n` : `${v}: `)).join('');
      socket.write(`HTTP/1.1 101 Switching Protocols\r\n${lines}\r\n`);
      socket.write(remoteHead);
      remote.write(head);
      pipeline(socket, remote, socket, () => {});
    });
    upstream.end();
  });

  server.on('connect', (req, socket, head) => {
    const url = URL.parse(`http://${req.url}`);
    if (!url?.hostname) return socket.destroy();
    const host = url.hostname.replace(/^\[|\]$/g, '');
    const port = Number(url.port || 80);
    const authority = `${url.hostname}:${port}`;
    socket.on('error', () => socket.destroy());

    if (rules.sslHosts.some((p) => matches(p, host))) {
      socket.write('HTTP/1.1 200 Connection Established\r\n\r\n');
      if (head.length) socket.unshift(head);
      const secure = new tls.TLSSocket(socket, {
        isServer: true,
        secureContext: contextFor(host),
        ALPNProtocols: ['http/1.1'],
      });
      secure.once('error', (err) => {
        fail(addFlow({ method: 'CONNECT', url: `https://${authority}`, reqHeaders: req.rawHeaders }), err);
        secure.destroy();
      });
      intercepted.set(secure, authority);
      server.emit('connection', secure);
      return;
    }

    const flow = addFlow({ method: 'CONNECT', url: `https://${authority}`, reqHeaders: req.rawHeaders });
    const remote = net.connect(port, host, () => {
      flow.state = 'tunnel';
      socket.write('HTTP/1.1 200 Connection Established\r\n\r\n');
      remote.write(head);
      pipeline(socket, remote, socket, () => {});
    });
    remote.once('error', (err) => (fail(flow, err), socket.destroy()));
  });

  return server;
}
