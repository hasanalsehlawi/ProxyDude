import { brotliDecompressSync, gunzipSync, inflateSync, zstdDecompressSync } from 'node:zlib';

export const BODY_LIMIT = 2 * 1024 * 1024;
const MAX_FLOWS = 1000;

export interface Flow {
  id: number;
  time: number;
  method: string;
  url: string;
  reqHeaders: string[];
  reqBody?: Buffer;
  status?: number;
  resHeaders?: string[];
  resBody?: Buffer;
  size: number;
  duration?: number;
  state: 'pending' | 'paused' | 'done' | 'error' | 'tunnel';
  error?: string;
  paused?: Edit & { phase: 'request' | 'response' };
}

export interface Edit {
  abort?: boolean;
  method?: string;
  url?: string;
  status?: number;
  headers?: string[];
  body?: string | null; // null: binary, left untouched
}

export const flows: Flow[] = [];
const resumers = new Map<number, (edit: Edit) => void>();
let nextId = 1;

export function addFlow(init: Pick<Flow, 'method' | 'url' | 'reqHeaders'> & Partial<Flow>): Flow {
  const flow: Flow = { id: nextId++, time: Date.now(), size: 0, state: 'pending', ...init };
  flows.push(flow);
  if (flows.length > MAX_FLOWS) {
    const index = flows.findIndex((f) => f.state !== 'paused');
    flows.splice(Math.max(index, 0), 1);
  }
  return flow;
}

export function fail(flow: Flow, error: unknown): void {
  flow.state = 'error';
  flow.error = error instanceof Error ? error.message : String(error);
  flow.duration = Date.now() - flow.time;
}

/** Holds the flow until the UI resumes it or the client goes away. */
export function pause(flow: Flow, paused: NonNullable<Flow['paused']>, signal: AbortSignal): Promise<Edit> {
  return new Promise((resolve) => {
    const done = (edit: Edit) => {
      resumers.delete(flow.id);
      signal.removeEventListener('abort', abort);
      flow.paused = undefined;
      flow.state = 'pending';
      resolve(edit);
    };
    const abort = () => done({ abort: true });
    if (signal.aborted) return resolve({ abort: true });
    signal.addEventListener('abort', abort);
    flow.state = 'paused';
    flow.paused = paused;
    resumers.set(flow.id, done);
  });
}

export function resume(id: number, edit: Edit): boolean {
  const resumer = resumers.get(id);
  resumer?.(edit);
  return !!resumer;
}

export const header = (headers: string[], name: string): string | undefined => {
  for (let i = 0; i < headers.length; i += 2) if (headers[i]!.toLowerCase() === name) return headers[i + 1];
  return undefined;
};

export const withoutHeaders = (headers: string[], ...names: string[]): string[] =>
  headers.filter((_, i) => !names.includes(headers[i - (i % 2)]!.toLowerCase()));

/** Body as text (decompressed), or null when it is binary. */
export function decodeBody(body: Buffer | undefined, headers: string[] = []): string | null {
  if (!body?.length) return '';
  const decoders = { gzip: gunzipSync, br: brotliDecompressSync, deflate: inflateSync, zstd: zstdDecompressSync };
  const decode = decoders[header(headers, 'content-encoding') as keyof typeof decoders];
  try {
    const raw = decode ? decode(body, { maxOutputLength: BODY_LIMIT * 4 }) : body;
    return new TextDecoder('utf-8', { fatal: true }).decode(raw);
  } catch {
    return null;
  }
}
