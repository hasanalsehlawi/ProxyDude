# ProxyDude

Local HTTP/HTTPS debugging proxy with a web UI, inspired by Proxyman. Requires Node 24+.

```bash
npm install
npm start
```

Open the `UI` link printed in the terminal (it carries a per-run access token), then point your app or system proxy at `127.0.0.1:9090`.

```bash
curl -x http://127.0.0.1:9090 http://example.com
```

## HTTPS

HTTPS is tunnelled untouched unless the host is in the **SSL proxying list** (Rules, or the button on a `CONNECT` row). To decrypt it, the client must trust the root CA in `~/.proxydude/ca.pem`.

macOS:

```bash
security add-trusted-cert -r trustRoot -k ~/Library/Keychains/login.keychain-db ~/.proxydude/ca.pem
```

Windows: `certutil -user -addstore Root %USERPROFILE%\.proxydude\ca.pem`. Linux: copy it to `/usr/local/share/ca-certificates/proxydude.crt` and run `sudo update-ca-certificates`.

Anyone holding `~/.proxydude/ca.key` can impersonate any site to a machine that trusts this CA. Never share it, and remove the CA from your trust store when you stop using ProxyDude.

## Features

Traffic viewer, filter/search, breakpoints (request and response), map local, map remote, composer and repeat, SSL proxying list. Patterns are URL globs, for example `https://api.example.com/*`.

## Settings

| Variable | Default |
| --- | --- |
| `PROXYDUDE_PORT` | `9090` |
| `PROXYDUDE_UI_PORT` | `9091` |
| `PROXYDUDE_HOST` | `127.0.0.1` (changing it exposes the proxy to your network) |
| `PROXYDUDE_HOME` | `~/.proxydude` |

## Limits

HTTP/1.1 only, WebSocket frames are relayed but not shown, bodies are kept up to 2 MB, traffic is held in memory.

## Development

`npm test` and `npm run check`.
