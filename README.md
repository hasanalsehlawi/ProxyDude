<p align="center"><img src="docs/logo.png" width="128" alt="ProxyDude logo"></p>

# ProxyDude

**See, edit and replay every HTTP(S) request your Mac and devices make — a free, open-source Proxyman alternative.**

![ProxyDude demo](docs/demo.gif)

Rust core (hudsucker, hyper, rustls) in a Tauri app. Licensed under [MIT](LICENSE).

## Install

```bash
brew install --cask hasanalsehlawi/proxydude/proxydude
```

Or download the DMG from [Releases](https://github.com/hasanalsehlawi/ProxyDude/releases/latest). The app is ad-hoc signed, not notarized: right-click, Open on first launch.

## Screenshots

The screenshots use made-up traffic (example.com hosts, documentation-range IPs).

![Traffic list](docs/traffic.png)
![Inspector with JSON tree](docs/inspector.png)
![Rules](docs/rules.png)

## Build

Needs Rust and the Xcode Command Line Tools.

```bash
cargo install tauri-cli --version '^2' --locked
```

```bash
cd app && cargo tauri build
```

The app is written to `target/release/bundle/macos/ProxyDude.app`. It is ad-hoc signed only (see [Sharing the app](#sharing-the-app)).

If the build asks you to accept the Xcode license, either accept it or prefix the command with `DEVELOPER_DIR=/Library/Developer/CommandLineTools`.

## Use

The proxy listens on `127.0.0.1:9090` (override with `PROXYDUDE_PORT`). Point a client at it, or tick **System proxy**; the previous settings are restored on quit, or at the next start after a crash.

```bash
curl -x http://127.0.0.1:9090 http://example.com
```

HTTPS is tunnelled untouched unless the host is in the **SSL proxying list** (Rules, or the button on a `CONNECT` row). To decrypt it the client must trust the root CA: click **Trust CA** and confirm the macOS prompt.

The CA and its key are in `~/Library/Application Support/dev.proxydude.app`. Anyone holding `ca.key` can impersonate any site to a machine that trusts this CA. Never share it, and delete "ProxyDude Root CA" in Keychain Access when you stop using ProxyDude.

## Features

- HTTP/1.1, HTTP/2 and WebSocket capture, grouped by app and domain, with search and filters
- Request and response breakpoints, map local, map remote, block list, allow list
- Right-click any request: mock this endpoint, map remote, breakpoint, block, highlight colour, repeat, copy as code, export selection as HAR, save response body, delete
- Mock responses (fixed status, headers, body) and a Rules screen with one category at a time
- Connect a device wizard (iPhone/iPad, iOS Simulator, Android, This Mac) with step status, and a Settings screen for the secondary options
- Body formatting (JSON, XML, HTML, forms), image preview, resizable columns, and a Devices list in the sidebar; Wi-Fi access asks at launch whether to turn on again
- Column picker (right-click a header): 27 built-in columns plus any request or response header, comments, edit markers, GraphQL operation name
- Themes in Settings: System, Light, Dark, Dracula, Nord, One Dark, Monokai, GitHub, Solarized, plus an accent colour
- Open Charles (.chlz, .chlsj) and Proxyman (.proxymanlogv2) sessions via Open, drag-and-drop or double-click
- Drag column headers to reorder them (saved)
- Android one-click setup over adb (USB or wireless debugging): sets the proxy through adb reverse and copies the certificate; installing it still needs a tap on the phone
- Multi-select requests (drag, shift-click, cmd-click, cmd-A) to export, copy URLs, favorite, highlight or delete together
- Highlight rules by URL pattern (api/*/orders or regex), in Rules > Highlight or right-click > Highlight All Matching
- Multi-selection menu (Copy as, Repeat, Pin, Tools, Comment, Highlight, Export, Delete) with shortcuts: ⌘C, ⇧⌘C, ⌘↩, ⌥⌘↩, ⇧⌘S, ⌘L, ⌫
- View-as selector for bodies (Auto, JSON, XML, HTML, Form, Text, Hex)
- Sortable columns; bodies up to 16 MB are captured and large JSON/XML open as a paged tree
- Interactive JSON and XML tree (collapse, expand all, search, copy value or path) with a Pretty toggle
- Collapsible, searchable sidebar; each device or app expands to the domains it connects to
- Status bar indicators (system proxy on/overridden, Map Local, Map Remote, breakpoints, caching with a disable-cache switch), Favorites (requests and domains), IDE monospace font with a System option in Settings
- Wi-Fi access switch (off by default, resets on quit): lets a phone use the proxy; devices get a setup page at the proxy address with the CA, are named by IP, and cannot reach loopback services through it
- Composer, repeat, diff, copy as cURL, fetch or Python
- JavaScript scripting, network conditions, DNS overrides, delays and failures
- Reverse proxy, upstream HTTP or SOCKS5 proxy, local SOCKS5 server
- GraphQL and schema-less Protobuf/gRPC views
- Export and import settings (rules and interface preferences) to one file, to back them up or move to another Mac
- Sessions, HAR import/export, system proxy, root CA setup for the iOS Simulator

## Scripts

Define either or both functions. Return the object to apply your changes.

```js
function onRequest(request) {          // method, url, headers, body
  request.headers['x-debug'] = '1';
  return request;
}
function onResponse(response, request) { // status, headers, body
  return response;
}
```

Scripts have no file or network access, and are stopped after 2 seconds. `body` is `null` for binary content.

## Limits

- Scripts and breakpoints leave event streams and bodies over 10 MB unchanged.
- While recording is paused, or for requests outside the allow list, rules still apply but breakpoints do not.
- Real phones and tablets need the Wi-Fi access switch (off by default) and the in-app Connect a Device guide, which covers the iPhone profile and certificate trust.
- Protobuf is decoded without `.proto` files, so fields show as numbers.
- WebSocket connections and `ws://` upstreams ignore the upstream proxy and DNS overrides.
- SOCKS clients are inspected only for HTTPS hosts in the SSL proxying list and for plain `GET` traffic on them.

Bodies are kept up to 16 MB, and traffic is held in memory until saved, up to a limit you set in Settings (1 GB by default); the oldest requests are dropped first. Saved sessions and HAR files contain headers and bodies, including any credentials in them.

## Development

```bash
cargo test && cargo clippy --all-targets
```

## Sharing the app

```sh
./scripts/package.sh   # universal (Apple silicon + Intel), ad-hoc signed -> dist/ProxyDude.zip and .dmg
```

The app is not notarized (that needs a paid Apple Developer account), so on another Mac, macOS blocks it the first time. Pick one:

- Move it to Applications, right-click it, choose **Open**, then **Open** again.
- Or run `xattr -cr /Applications/ProxyDude.app` once and open it normally.
- On macOS 15 and later, if there is no Open button: System Settings > Privacy & Security > **Open Anyway**.

## Contributing

Issues and pull requests are welcome. Run `cargo test && cargo clippy --all-targets` before sending a change. Please do not report vulnerabilities in public issues; contact the maintainer privately.
