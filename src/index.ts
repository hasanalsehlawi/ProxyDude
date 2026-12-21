import { caCertPath } from './ca.ts';
import { createProxy } from './proxy.ts';
import { createUi } from './ui.ts';

// Loopback only unless explicitly overridden, e.g. to debug a phone on a trusted network.
const host = process.env.PROXYDUDE_HOST || '127.0.0.1';
const proxyPort = Number(process.env.PROXYDUDE_PORT || 9090);
const uiPort = Number(process.env.PROXYDUDE_UI_PORT || 9091);

if (host !== '127.0.0.1') console.warn(`WARNING: the proxy is reachable by others via ${host}`);

createProxy().listen(proxyPort, host, () => console.log(`Proxy  ${host}:${proxyPort}`));
const ui = createUi();
ui.server.listen(uiPort, '127.0.0.1', () => {
  console.log(`UI     http://127.0.0.1:${uiPort}/#${ui.token}`);
  console.log(`CA     ${caCertPath}`);
});
