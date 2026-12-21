import { chmodSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

export interface Rules {
  sslHosts: string[];
  mapLocal: { pattern: string; file: string }[];
  mapRemote: { pattern: string; target: string }[];
  breakpoints: { pattern: string; request: boolean; response: boolean }[];
}

export const dataDir = process.env.PROXYDUDE_HOME || join(homedir(), '.proxydude');
mkdirSync(dataDir, { recursive: true, mode: 0o700 });
chmodSync(dataDir, 0o700);

const file = join(dataDir, 'rules.json');
export const rules: Rules = { sslHosts: [], mapLocal: [], mapRemote: [], breakpoints: [] };
try {
  Object.assign(rules, JSON.parse(readFileSync(file, 'utf8')));
} catch (err) {
  if ((err as NodeJS.ErrnoException).code !== 'ENOENT') throw err;
}

export function setRules(next: Partial<Rules>): void {
  const list = <T>(value: unknown, valid: (item: T) => boolean, fallback: T[]): T[] => {
    if (value === undefined) return fallback;
    if (!Array.isArray(value) || !value.every((v) => v != null && valid(v))) throw new Error('invalid rules');
    return value;
  };
  const str = (v: unknown) => typeof v === 'string' && v.length > 0;
  Object.assign(rules, {
    sslHosts: list<string>(next.sslHosts, str, rules.sslHosts),
    mapLocal: list<Rules['mapLocal'][number]>(next.mapLocal, (r) => str(r.pattern) && str(r.file), rules.mapLocal),
    mapRemote: list<Rules['mapRemote'][number]>(
      next.mapRemote,
      (r) => str(r.pattern) && /^https?:$/.test(URL.parse(r.target)?.protocol ?? ''),
      rules.mapRemote,
    ),
    breakpoints: list<Rules['breakpoints'][number]>(next.breakpoints, (r) => str(r.pattern), rules.breakpoints),
  });
  writeFileSync(file, JSON.stringify(rules, null, 2), { mode: 0o600 });
}

/** Case-insensitive glob where `*` matches any run of characters. */
export function matches(pattern: string, value: string): boolean {
  const source = pattern.split('*').map((p) => p.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('.*');
  return new RegExp(`^${source}$`, 'i').test(value);
}
