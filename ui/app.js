// All traffic data is untrusted: it is only ever rendered through text nodes.
const { invoke } = window.__TAURI__.core;

const $ = (id) => document.getElementById(id);
let flows = [];
let selected = null;
let detail = null;
let source = 'all'; // 'all' or a host
let chip = 'All';
let shown = '';
let listed = '';
const tabs = { request: 'Headers', response: 'Body' };

function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children.filter((c) => c != null && c !== false));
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

const button = (label, onclick, props = {}) =>
  el('button', { type: 'button', textContent: label, onclick: run(onclick), ...props });

const parseUrl = (url) => URL.parse(url) ?? { host: url, hostname: url, pathname: '', search: '', protocol: '', searchParams: [] };
const size = (n) => (!n ? '' : n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1048576).toFixed(1)} MB`);
const duration = (ms) => (ms == null ? '' : ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(2)} s`);
const kind = (type = '') => ['json', 'html', 'css', 'javascript', 'xml', 'image', 'font', 'text'].find((k) => type?.includes(k)) ?? '';
const methodColor = { GET: 'green', POST: 'blue', PUT: 'orange', PATCH: 'orange', DELETE: 'red', CONNECT: 'gray' };
const statusColor = (s) => (s >= 500 ? 'red' : s >= 400 ? 'orange' : s >= 300 ? 'teal' : s >= 200 ? 'green' : 'purple');
const badge = (text, color) => el('span', { className: `badge ${color}`, textContent: text });

const CHIPS = {
  All: () => true,
  HTTP: (f) => f.url.startsWith('http:'),
  HTTPS: (f) => f.url.startsWith('https:'),
  WebSocket: (f) => f.status === 101,
  JSON: (f) => kind(f.type) === 'json',
  HTML: (f) => kind(f.type) === 'html',
  JS: (f) => kind(f.type) === 'javascript',
  CSS: (f) => kind(f.type) === 'css',
  Image: (f) => kind(f.type) === 'image',
  Errors: (f) => f.state === 'error' || f.status >= 400,
};

/* List and sidebar */

const visible = () => flows.filter((f) => (source === 'all' || parseUrl(f.url).hostname === source) && CHIPS[chip](f));

function row(f) {
  const url = parseUrl(f.url);
  const cells = [
    f.id,
    badge(f.method, methodColor[f.method] ?? 'purple'),
    f.status ? badge(f.status, statusColor(f.status)) : badge(f.state, f.state === 'error' ? 'red' : 'gray'),
    url.host,
    f.method === 'CONNECT' ? '' : url.pathname + url.search,
    kind(f.type),
    size(f.size),
    duration(f.duration),
    new Date(f.time).toLocaleTimeString([], { hour12: false }),
  ];
  const tr = el(
    'tr',
    { className: `${f.state}${f.id === selected ? ' selected' : ''}`, title: f.url, onmousedown: run(() => select(f.id)) },
    ...cells.map((c) => el('td', {}, c)),
  );
  tr.dataset.id = f.id;
  return tr;
}

function renderSidebar() {
  const hosts = new Map();
  for (const f of flows) {
    const host = parseUrl(f.url).hostname;
    const entry = hosts.get(host) ?? { count: 0, tunnel: true };
    entry.count++;
    entry.tunnel &&= f.method === 'CONNECT';
    hosts.set(host, entry);
  }
  const item = (key, label, count, tunnel) => {
    const node = button('', () => {
      source = key;
      render();
    }, { className: `source${source === key ? ' active' : ''}`, title: label });
    node.append(el('i', { className: tunnel ? 'tunnel' : '' }), el('span', { textContent: label }),
      el('small', { textContent: count }));
    return node;
  };
  $('sidebar').replaceChildren(
    item('all', 'All traffic', flows.length),
    el('h3', { textContent: 'Domains' }),
    ...[...hosts].sort(([a], [b]) => a.localeCompare(b)).map(([host, e]) => item(host, host, e.count, e.tunnel)),
  );
}

function render() {
  const rows = visible();
  $('flows').replaceChildren(...rows.map(row));
  $('empty').style.display = rows.length ? 'none' : 'flex';
  $('count').textContent = `${rows.length} of ${flows.length} requests`;
  renderSidebar();
  $('chips').replaceChildren(...Object.keys(CHIPS).map((name) =>
    button(name, () => {
      chip = name;
      render();
    }, { className: `chip${chip === name ? ' active' : ''}` })));
}

const stamp = (f) => `${f.id} ${f.state} ${f.status} ${f.size} ${f.messages}`;

async function refresh() {
  flows = await invoke('list', { query: $('search').value });
  const next = JSON.stringify(flows);
  if (next !== listed) render();
  listed = next;
  const current = flows.find((f) => f.id === selected);
  // Re-render details only on changes so breakpoint edits in progress are not overwritten.
  if (current && stamp(current) !== shown) await select(selected);
}

/* Inspector */

const headerText = (h = []) => h.map(([k, v]) => `${k}: ${v}\n`).join('');
const parseHeaders = (text) =>
  text.split('\n').filter((l) => l.includes(':', 1)).map((l) => {
    const i = l.indexOf(':', 1);
    return [l.slice(0, i).trim(), l.slice(i + 1).trim()];
  });

const placeholder = (text) => el('span', { className: 'placeholder', textContent: text });
const pairs = (list) =>
  list.length
    ? el('table', { className: 'kv' }, el('tbody', {},
        ...list.map(([k, v]) => el('tr', {}, el('td', { textContent: k }), el('td', { textContent: v })))))
    : placeholder('None');

/** JSON with syntax colouring, built from text nodes only. */
function highlight(json) {
  const pre = el('pre');
  const token = /("(?:\\.|[^"\\])*")(\s*:)?|\b(true|false|null)\b|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g;
  let last = 0;
  for (const m of json.matchAll(token)) {
    const className = m[1] ? (m[2] ? 'key' : 'string') : m[3] ? 'literal' : 'number';
    const text = m[1] ?? m[0];
    pre.append(json.slice(last, m.index), el('span', { className, textContent: text }));
    last = m.index + text.length;
  }
  pre.append(json.slice(last));
  return pre;
}

function bodyView(body) {
  if (body === null) return placeholder('Binary body');
  if (!body) return placeholder('No body');
  if (body.length < 200_000 && /^\s*[[{]/.test(body)) {
    try {
      return highlight(JSON.stringify(JSON.parse(body), null, 2));
    } catch {
      // Not JSON after all.
    }
  }
  return el('pre', { textContent: body });
}

const cookies = (headers, name, split) =>
  headers.filter(([k]) => k.toLowerCase() === name).flatMap(([, v]) => (split ? v.split(/;\s*/) : [v])).map((c) => {
    const i = c.indexOf('=');
    return [c.slice(0, i), c.slice(i + 1)];
  });

function pane(side, title, views) {
  const names = Object.keys(views);
  if (!names.includes(tabs[side])) tabs[side] = names[0];
  const content = el('div', { className: 'content' });
  const bar = el('div', { className: 'tabs' }, el('strong', { textContent: title }));
  const open = (name) => {
    tabs[side] = name;
    for (const tab of bar.querySelectorAll('.tab')) tab.classList.toggle('active', tab.textContent === name);
    content.replaceChildren(views[name]());
  };
  bar.append(...names.map((name) => button(name, () => open(name), { className: 'tab' })));
  open(tabs[side]);
  return el('div', { className: 'pane' }, bar, content);
}

function inspector() {
  const f = detail;
  if (!f) return $('inspector').replaceChildren(placeholder('Select a request to inspect it'));
  const url = parseUrl(f.url);
  const connect = f.method === 'CONNECT';
  const raw = (first, headers, body) => () => el('pre', { textContent: `${first}\n${headerText(headers)}\n${body ?? '(binary)'}` });

  const request = pane('request', 'Request', {
    Headers: () => pairs(f.reqHeaders),
    Query: () => pairs([...url.searchParams]),
    Cookies: () => pairs(cookies(f.reqHeaders, 'cookie', true)),
    Body: () => bodyView(f.reqBody),
    Raw: raw(`${f.method} ${url.pathname}${url.search}`, f.reqHeaders, f.reqBody),
  });
  const response = pane('response', 'Response', {
    ...(f.messages.length && {
      Messages: () => el('div', {}, ...f.messages.map((m) =>
        el('div', { className: 'message' },
          el('span', { className: m.fromClient ? 'blue' : 'green', textContent: m.fromClient ? '↑' : '↓' }),
          el('span', { textContent: m.text })))),
    }),
    Body: () => (f.status ? bodyView(f.resBody) : placeholder(f.state === 'error' ? 'No response' : 'Waiting…')),
    Headers: () => pairs(f.resHeaders),
    Cookies: () => pairs(cookies(f.resHeaders, 'set-cookie', false)),
    Raw: raw(`HTTP ${f.status ?? ''}`, f.resHeaders, f.resBody),
  });

  $('inspector').replaceChildren(...[
    el('div', { className: 'summary' },
      badge(f.method, methodColor[f.method] ?? 'purple'),
      f.status && badge(f.status, statusColor(f.status)),
      el('span', { className: 'url', textContent: f.url, title: f.url }),
      connect && button(`Enable SSL proxying for ${url.hostname}`, () => enableSsl(url.hostname), { className: 'primary' }),
      !connect && button('Repeat', () =>
        invoke('send', { method: f.method, url: f.url, headers: f.reqHeaders, body: f.reqBody ?? '' }).then(refresh)),
      !connect && button('Edit & Repeat', () =>
        composer({ method: f.method, url: f.url, headers: f.reqHeaders, body: f.reqBody })),
    ),
    f.error && el('div', { className: 'error', textContent: f.error }),
    f.paused ? breakpointForm(f.id, f.paused)
      : connect ? placeholder('Encrypted traffic. Enable SSL proxying, then repeat the request.')
        : el('div', { className: 'panes' }, request, response),
  ].filter(Boolean));
}

async function select(id) {
  selected = id;
  for (const tr of $('flows').children) tr.classList.toggle('selected', Number(tr.dataset.id) === id);
  const f = await invoke('detail', { id });
  if (selected !== id) return;
  detail = f;
  shown = stamp({ ...f, messages: f.messages.length });
  inspector();
}

async function enableSsl(host) {
  const rules = await invoke('get_rules');
  rules.sslHosts = [...new Set([...rules.sslHosts, host])];
  await invoke('set_rules', { rules });
  $('inspector').replaceChildren(placeholder(`SSL proxying is on for ${host}. Repeat the request.`));
}

/* Forms */

function field(label, value, rows = 1) {
  const input = el(rows > 1 ? 'textarea' : 'input', { value: value ?? '', spellcheck: false });
  if (rows > 1) input.rows = rows;
  return { input, node: el('label', { className: 'field' }, label, input) };
}

function breakpointForm(id, paused) {
  const request = paused.phase === 'request';
  const fields = {
    ...(request
      ? { method: field('Method', paused.method), url: field('URL', paused.url) }
      : { status: field('Status', paused.status) }),
    headers: field('Headers', headerText(paused.headers), 6),
    body: field(paused.body === null ? 'Body (binary, unchanged)' : 'Body', paused.body, 8),
  };
  fields.body.input.disabled = paused.body === null;
  const resume = (edit) => invoke('resume', { id, edit }).then(refresh);
  return el('div', { className: 'breakpoint' },
    el('h3', { className: 'orange', textContent: `Paused on ${paused.phase}` }),
    ...Object.values(fields).map((f) => f.node),
    el('div', { className: 'actions' },
      button('Continue', () => {
        const edit = Object.fromEntries(Object.entries(fields).map(([k, f]) => [k, f.input.value]));
        edit.headers = parseHeaders(edit.headers);
        if (paused.body === null) edit.body = null;
        if (!request) edit.status = Number(edit.status);
        return resume(edit);
      }, { className: 'primary' }),
      button('Abort', () => resume({ abort: true }))),
  );
}

function sheet(title, ...content) {
  $('sheet').replaceChildren(
    el('div', { className: 'sheet-head' }, el('strong', { textContent: title }), button('Done', () => $('sheet').close())),
    el('div', { className: 'sheet-body' }, ...content),
  );
  if (!$('sheet').open) $('sheet').showModal();
}

function composer({ method = 'GET', url = '', headers = [], body = '' } = {}) {
  const m = field('Method', method);
  const u = field('URL', url);
  const h = field('Headers', headerText(headers), 6);
  const b = field('Body', body ?? '', 8);
  sheet('Compose request', m.node, u.node, h.node, b.node, button('Send', async () => {
    await invoke('send', {
      method: m.input.value, url: u.input.value, headers: parseHeaders(h.input.value), body: b.input.value,
    });
    $('sheet').close();
    await refresh();
  }, { className: 'primary' }));
}

const SECTIONS = {
  sslHosts: { title: 'SSL proxying list', fields: { host: 'Host, e.g. *.example.com' } },
  mapLocal: { title: 'Map local', fields: { pattern: 'URL pattern', file: 'Absolute file path' } },
  mapRemote: { title: 'Map remote', fields: { pattern: 'URL pattern', target: 'Target URL' } },
  breakpoints: { title: 'Breakpoints', fields: { pattern: 'URL pattern' }, flags: ['request', 'response'] },
};

async function rulesView() {
  const rules = await invoke('get_rules');
  const save = async (key, list) => {
    await invoke('set_rules', { rules: { ...rules, [key]: list } });
    await rulesView();
  };
  const error = el('div', { className: 'error' });
  sheet('Rules', error, ...Object.entries(SECTIONS).map(([key, { title, fields, flags = [] }]) => {
    const inputs = Object.entries(fields).map(([name, hint]) =>
      el('input', { name, placeholder: hint, required: true, spellcheck: false }));
    const boxes = flags.map((name) => el('input', { type: 'checkbox', name, checked: true }));
    const form = el('form', {}, ...inputs, ...boxes.map((b) => el('label', { className: 'flag' }, b, b.name)),
      el('button', { textContent: 'Add' }));
    form.onsubmit = async (event) => {
      event.preventDefault();
      const item = Object.fromEntries([
        ...inputs.map((i) => [i.name, i.value.trim()]),
        ...boxes.map((b) => [b.name, b.checked]),
      ]);
      try {
        await save(key, [...rules[key], key === 'sslHosts' ? item.host : item]);
      } catch (err) {
        error.textContent = err.message ?? err; // the footer is behind the sheet
      }
    };
    const items = rules[key].map((rule, index) =>
      el('div', { className: 'rule' },
        el('span', {
          textContent: typeof rule === 'string' ? rule : Object.entries(rule).map(([k, v]) => `${k}: ${v}`).join('  '),
        }),
        button('Remove', () => save(key, rules[key].filter((_, i) => i !== index)))));
    return el('div', {}, el('h3', { textContent: title }), ...items, form);
  }));
}

/* Toolbar, keyboard, splitter */

async function clear() {
  await invoke('clear');
  selected = detail = null;
  source = 'all';
  inspector();
  await refresh();
}

async function showStatus() {
  const { port, systemProxy } = await invoke('status');
  $('address').textContent = `127.0.0.1:${port}`;
  $('system').checked = systemProxy;
}

$('clear').onclick = run(clear);
$('compose').onclick = run(() => composer());
$('rules').onclick = run(rulesView);
$('save').onclick = run(() => invoke('save_session'));
$('open').onclick = run(async () => {
  await invoke('open_session');
  await refresh();
});
$('trust').onclick = run(() => invoke('trust_ca'));
$('search').oninput = run(refresh);
$('system').onchange = run(async () => {
  try {
    await invoke('set_system_proxy', { on: $('system').checked });
  } finally {
    await showStatus();
  }
});

document.onkeydown = run(async (e) => {
  if ($('sheet').open) return;
  const command = { k: clear, n: () => composer(), s: () => $('save').click(), f: () => $('search').focus() }[e.key];
  if (e.metaKey && command) {
    e.preventDefault();
    return command();
  }
  const step = { ArrowUp: -1, ArrowDown: 1 }[e.key];
  if (!step || e.target.closest('input, textarea')) return;
  e.preventDefault();
  const rows = visible();
  const next = rows[rows.findIndex((f) => f.id === selected) + step] ?? (selected === null && rows[0]);
  if (!next) return;
  await select(next.id);
  $('flows').querySelector('.selected')?.scrollIntoView({ block: 'nearest' });
});

$('splitter').onpointerdown = (down) => {
  const start = $('inspector').offsetHeight;
  $('splitter').setPointerCapture(down.pointerId);
  $('splitter').onpointermove = (move) => {
    const height = Math.min(start + down.clientY - move.clientY, window.innerHeight - 220);
    $('inspector').style.height = `${height}px`;
  };
  $('splitter').onpointerup = () => ($('splitter').onpointermove = null);
};

render();
inspector();
run(showStatus)();
const tick = run(refresh);
(async function poll() {
  await tick();
  setTimeout(poll, 1000);
})();
