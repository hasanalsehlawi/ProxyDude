# ProxyDude

macOS HTTP/HTTPS debugging proxy, inspired by Proxyman. Rust core (hudsucker, hyper, rustls) in a Tauri app.

## Build

Needs Rust and the Xcode Command Line Tools.

```bash
cargo install tauri-cli --version '^2' --locked
```

```bash
cd app && cargo tauri build
```

The app is written to `target/release/bundle/macos/ProxyDude.app`. It is unsigned.

If the build asks you to accept the Xcode license, either accept it or prefix the command with `DEVELOPER_DIR=/Library/Developer/CommandLineTools`.

## Use

The proxy listens on `127.0.0.1:9090` (override with `PROXYDUDE_PORT`). Point a client at it, or tick **System proxy**; the previous settings are restored on quit, or at the next start after a crash.

```bash
curl -x http://127.0.0.1:9090 http://example.com
```

HTTPS is tunnelled untouched unless the host is in the **SSL proxying list** (Rules, or the button on a `CONNECT` row). To decrypt it the client must trust the root CA: click **Trust CA** and confirm the macOS prompt.

The CA and its key are in `~/Library/Application Support/dev.proxydude.app`. Anyone holding `ca.key` can impersonate any site to a machine that trusts this CA. Never share it, and delete "ProxyDude Root CA" in Keychain Access when you stop using ProxyDude.

## Features

HTTP/1.1, HTTP/2 and WebSocket capture, filter/search, request and response breakpoints, map local, map remote, composer and repeat, SSL proxying list, sessions, HAR import/export, system proxy.

Not yet: scripting, block/allow lists, network throttling, DNS spoofing, reverse/external/SOCKS proxy, Protobuf, GraphQL, diff, code generation, iOS device and simulator setup.

Bodies are kept up to 2 MB, and traffic is held in memory until saved. Saved sessions and HAR files contain headers and bodies, including any credentials in them.

## Development

```bash
cargo test && cargo clippy --all-targets
```
