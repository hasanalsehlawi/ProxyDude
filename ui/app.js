// All traffic data is untrusted: it is only ever rendered through text nodes.
const { invoke } = window.__TAURI__.core;

const $ = (id) => document.getElementById(id);
let selected = null;
let shown = '';
let listed = '';

function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children.filter((c) => c != null));
  return node;
}

const run = (action) => async (...args) => {
  try {
    await action(...args);
    $('error').textContent = '';
  } catch (err) {
    $('error').textContent = err.message ?? err;
  }
};

const button = (label, onclick) => el('button', { type: 'button', textContent: label, onclick: run(onclick) });
const headerText = (h = []) => h.map(([k, v]) => `${k}: ${v}\n`).join('');
const parseHeaders = (text) =>
  text.split('\n').filter((l) => l.includes(':', 1)).map((l) => {
    const i = l.indexOf(':', 1);
    return [l.slice(0, i).trim(), l.slice(i + 1).trim()];
  });
const pretty = (body) => {
  if (body === null) return '(binary)';
  try {
    return JSON.stringify(JSON.parse(body), null, 2);
  } catch {
    return body;
  }
};

function row(flow) {
  const cells = [flow.id, flow.method, flow.status ?? flow.state, flow.url, flow.size || '', flow.duration ?? ''];
  return el(
    'tr',
    { className: `${flow.state}${flow.id === selected ? ' selected' : ''}`, onclick: run(() => select(flow.id)) },
    ...cells.map((c) => el('td', { textContent: c, title: c })),
  );
}

async function refresh() {
  const flows = await invoke('list', { query: $('search').value });
  const next = JSON.stringify(flows);
  if (next !== listed) $('flows').replaceChildren(...flows.map(row));
  listed = next;
  const current = flows.find((f) => f.id === selected);
  // Re-render details only on state changes so edits in progress are not overwritten.
  if (current && `${current.id}${current.state}${current.status}${current.size}` !== shown) await select(selected);
}

function show(...nodes) {
  $('detail').replaceChildren(...nodes.filter(Boolean));
}

function field(label, value, rows = 1) {
  const input = el(rows > 1 ? 'textarea' : 'input', { value: value ?? '', rows });
  return { input, node: el('label', {}, label, input) };
}

function composer({ method = 'GET', url = '', headers = [], body = '' } = {}) {
  selected = null;
  const m = field('Method', method);
  const u = field('URL', url);
  const h = field('Headers', headerText(headers), 8);
  const b = field('Body', body ?? '', 10);
  show(el('h2', { textContent: 'Composer' }), m.node, u.node, h.node, b.node, button('Send', async () => {
    await invoke('send', {
      method: m.input.value, url: u.input.value, headers: parseHeaders(h.input.value), body: b.input.value,
    });
    await refresh();
  }));
}

function breakpointForm(id, paused) {
  const request = paused.phase === 'request';
  const fields = {
    ...(request ? { method: field('Method', paused.method), url: field('URL', paused.url) }
      : { status: field('Status', paused.status) }),
    headers: field('Headers', headerText(paused.headers), 8),
    body: field(paused.body === null ? 'Body (binary, unchanged)' : 'Body', paused.body, 10),
  };
  fields.body.input.disabled = paused.body === null;
  const resume = (edit) => invoke('resume', { id, edit }).then(refresh);
  return el('div', {},
    el('h2', { textContent: `Paused on ${paused.phase}` }),
    ...Object.values(fields).map((f) => f.node),
    button('Continue', () => {
      const edit = Object.fromEntries(Object.entries(fields).map(([k, f]) => [k, f.input.value]));
      edit.headers = parseHeaders(edit.headers);
      if (paused.body === null) edit.body = null;
      if (!request) edit.status = Number(edit.status);
      return resume(edit);
    }),
    button('Abort', () => resume({ abort: true })),
  );
}

async function select(id) {
  selected = id;
  const f = await invoke('detail', { id });
  if (selected !== id) return;
  shown = `${f.id}${f.state}${f.status}${f.size}`;
  for (const tr of $('flows').children) tr.classList.toggle('selected', Number(tr.firstChild.textContent) === id);
  const url = new URL(f.url);
  const sslButton = f.method === 'CONNECT' && button(`Enable SSL proxying for ${url.hostname}`, async () => {
    const rules = await invoke('get_rules');
    rules.sslHosts = [...new Set([...rules.sslHosts, url.hostname])];
    await invoke('set_rules', { rules });
    show(el('p', { textContent: 'Enabled. Repeat the request.' }));
  });
  const block = (title, headers, body) =>
    el('div', {}, el('h2', { textContent: title }), el('pre', { textContent: headerText(headers) }),
      el('pre', { textContent: pretty(body) }));
  show(
    el('p', { className: 'url', textContent: `${f.method} ${f.url}` }),
    f.error ? el('p', { className: 'error', textContent: f.error }) : null,
    sslButton || null,
    f.method === 'CONNECT' ? null : button('Repeat', () =>
      invoke('send', { method: f.method, url: f.url, headers: f.reqHeaders, body: f.reqBody ?? '' })),
    f.method === 'CONNECT' ? null : button('Edit in composer', () =>
      composer({ method: f.method, url: f.url, headers: f.reqHeaders, body: f.reqBody })),
    f.paused ? breakpointForm(id, f.paused) : null,
    block('Request', f.reqHeaders, f.reqBody),
    f.status ? block(`Response ${f.status}`, f.resHeaders, f.resBody) : null,
    f.messages.length ? el('div', {}, el('h2', { textContent: 'WebSocket messages' }),
      el('pre', { textContent: f.messages.map((m) => `${m.fromClient ? '→' : '←'} ${m.text}`).join('\n') })) : null,
  );
}

const SECTIONS = {
  sslHosts: { title: 'SSL proxying list', fields: { host: 'Host, e.g. *.example.com' } },
  mapLocal: { title: 'Map local', fields: { pattern: 'URL pattern', file: 'Absolute file path' } },
  mapRemote: { title: 'Map remote', fields: { pattern: 'URL pattern', target: 'Target URL' } },
  breakpoints: { title: 'Breakpoints', fields: { pattern: 'URL pattern' }, flags: ['request', 'response'] },
};

async function rulesView() {
  selected = null;
  const rules = await invoke('get_rules');
  const save = async (key, list) => {
    await invoke('set_rules', { rules: { ...rules, [key]: list } });
    await rulesView();
  };
  show(...Object.entries(SECTIONS).map(([key, { title, fields, flags = [] }]) => {
    const inputs = Object.entries(fields).map(([name, placeholder]) => el('input', { name, placeholder, required: true }));
    const boxes = flags.map((name) => el('input', { type: 'checkbox', name, checked: true }));
    const form = el('form', {}, ...inputs, ...boxes.map((b) => el('label', { className: 'flag' }, b, b.name)),
      el('button', { textContent: 'Add' }));
    form.onsubmit = run(async (event) => {
      event.preventDefault();
      const item = Object.fromEntries([...inputs.map((i) => [i.name, i.value.trim()]), ...boxes.map((b) => [b.name, b.checked])]);
      await save(key, [...rules[key], key === 'sslHosts' ? item.host : item]);
    });
    const items = rules[key].map((rule, index) =>
      el('li', {},
        el('code', { textContent: typeof rule === 'string' ? rule : Object.entries(rule).map(([k, v]) => `${k}: ${v}`).join('  ') }),
        button('Remove', () => save(key, rules[key].filter((_, i) => i !== index)))));
    return el('div', {}, el('h2', { textContent: title }), el('ul', {}, ...items), form);
  }));
}

$('compose').onclick = run(() => composer());
$('rules').onclick = run(rulesView);
$('clear').onclick = run(async () => {
  await invoke('clear');
  selected = null;
  show();
  await refresh();
});
$('save').onclick = run(() => invoke('save_session'));
$('open').onclick = run(async () => {
  await invoke('open_session');
  await refresh();
});
$('trust').onclick = run(() => invoke('trust_ca'));

async function showStatus() {
  const { port, systemProxy } = await invoke('status');
  $('address').textContent = `127.0.0.1:${port}`;
  $('system').checked = systemProxy;
}
$('system').onchange = run(async () => {
  try {
    await invoke('set_system_proxy', { on: $('system').checked });
  } finally {
    await showStatus();
  }
});
run(showStatus)();

const tick = run(refresh);
(async function poll() {
  await tick();
  setTimeout(poll, 1000);
})();
