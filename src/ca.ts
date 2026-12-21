import { generateKeyPairSync, randomBytes } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { isIP } from 'node:net';
import { join } from 'node:path';
import { createSecureContext, type SecureContext } from 'node:tls';
import forge from 'node-forge';
import { dataDir } from './config.ts';

const { pki, md } = forge;
export const caCertPath = join(dataDir, 'ca.pem');
const caKeyPath = join(dataDir, 'ca.key');
const DAY = 86_400_000;

const newKeyPair = () =>
  generateKeyPairSync('rsa', {
    modulusLength: 2048,
    publicKeyEncoding: { type: 'spki', format: 'pem' },
    privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
  });

function newCert(publicKeyPem: string, days: number) {
  const cert = pki.createCertificate();
  cert.publicKey = pki.publicKeyFromPem(publicKeyPem);
  cert.serialNumber = '01' + randomBytes(16).toString('hex');
  cert.validity.notBefore = new Date(Date.now() - DAY);
  cert.validity.notAfter = new Date(Date.now() + days * DAY);
  return cert;
}

function loadCa() {
  if (!existsSync(caCertPath) || !existsSync(caKeyPath)) {
    const keys = newKeyPair();
    const cert = newCert(keys.publicKey, 825);
    const name = [{ name: 'commonName', value: 'ProxyDude Root CA' }, { name: 'organizationName', value: 'ProxyDude' }];
    cert.setSubject(name);
    cert.setIssuer(name);
    cert.setExtensions([
      { name: 'basicConstraints', cA: true, critical: true },
      { name: 'keyUsage', keyCertSign: true, cRLSign: true, critical: true },
      { name: 'subjectKeyIdentifier' },
    ]);
    cert.sign(pki.privateKeyFromPem(keys.privateKey), md.sha256.create());
    writeFileSync(caKeyPath, keys.privateKey, { mode: 0o600 });
    writeFileSync(caCertPath, pki.certificateToPem(cert));
  }
  return {
    cert: pki.certificateFromPem(readFileSync(caCertPath, 'utf8')),
    key: pki.privateKeyFromPem(readFileSync(caKeyPath, 'utf8')),
  };
}

const ca = loadCa();
const leafKeys = newKeyPair(); // one in-memory key for all host certificates
const contexts = new Map<string, SecureContext>();

export function contextFor(host: string): SecureContext {
  let context = contexts.get(host);
  if (context) return context;
  const cert = newCert(leafKeys.publicKey, 365);
  cert.setSubject([{ name: 'commonName', value: host.slice(0, 64) }]);
  cert.setIssuer(ca.cert.subject.attributes);
  cert.setExtensions([
    { name: 'basicConstraints', cA: false },
    { name: 'keyUsage', digitalSignature: true, keyEncipherment: true, critical: true },
    { name: 'extKeyUsage', serverAuth: true },
    { name: 'subjectAltName', altNames: [isIP(host) ? { type: 7, ip: host } : { type: 2, value: host }] },
  ]);
  cert.sign(ca.key, md.sha256.create());
  context = createSecureContext({ key: leafKeys.privateKey, cert: pki.certificateToPem(cert) });
  contexts.set(host, context);
  return context;
}
