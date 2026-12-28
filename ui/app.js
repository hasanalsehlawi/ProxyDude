// All traffic data is untrusted: it is only ever rendered through text nodes.
const { invoke } = window.__TAURI__.core;

const $ = (id) => document.getElementById(id);
let flows = [];
let sideFlows = []; // everything captured, so the sidebar is not narrowed by the search box or filters
let selected = null;
/** Ids chosen with drag, shift-click or cmd-click; `selected` is the one shown in the inspector. */
let picked = new Set();
let anchor = null;
let detail = null;
let source = 'all'; // 'all', 'host:…' or 'app:…'
let compare = null; // request picked for a diff
let chip = 'All';
let shown = '';
let listed = '';
const tabs = { request: 'Headers', response: 'Body' };

function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children.filter((c) => c != null && c !== false));
  return node;
}

let noticeTimer;
function notify(text) {
  $('notice').textContent = text;
  $('notice').classList.toggle('bad', /^Failed/.test(text));
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => ($('notice').textContent = ''), /^Failed/.test(text) ? 7000 : 4000);
}

// Lucide icons (ISC licence), static markup only.
const ICONS = {
"star": "<path d=\"M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16z\"/>",
"pin": "<path d=\"M12 17v5\"/> <path d=\"M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z\"/>",
"crosshair": "<circle cx=\"12\" cy=\"12\" r=\"10\"/> <line x1=\"22\" x2=\"18\" y1=\"12\" y2=\"12\"/> <line x1=\"6\" x2=\"2\" y1=\"12\" y2=\"12\"/> <line x1=\"12\" x2=\"12\" y1=\"6\" y2=\"2\"/> <line x1=\"12\" x2=\"12\" y1=\"22\" y2=\"18\"/>",
"github": "<path d=\"M15 22v-4a4.8 4.8 0 0 0-1-3.5c3 0 6-2 6-5.5.08-1.25-.27-2.48-1-3.5.28-1.15.28-2.35 0-3.5 0 0-1 0-3 1.5-2.64-.5-5.36-.5-8 0C6 2 5 2 5 2c-.3 1.15-.3 2.35 0 3.5A5.403 5.403 0 0 0 4 9c0 3.5 3 5.5 6 5.5-.39.49-.68 1.05-.85 1.65-.17.6-.22 1.23-.15 1.85v4\"/> <path d=\"M9 18c-4.51 2-5-2-7-2\"/>",
"external-link": "<path d=\"M15 3h6v6\"/> <path d=\"M10 14 21 3\"/> <path d=\"M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6\"/>",
"message-square-text": "<path d=\"M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z\"/> <path d=\"M13 8H7\"/> <path d=\"M17 12H7\"/>",
"copy": "<rect width=\"14\" height=\"14\" x=\"8\" y=\"8\" rx=\"2\" ry=\"2\"/> <path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"/>",
"settings": "<path d=\"M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z\"/> <circle cx=\"12\" cy=\"12\" r=\"3\"/>",
"trash-2": "<path d=\"M3 6h18\"/> <path d=\"M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6\"/> <path d=\"M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2\"/> <line x1=\"10\" x2=\"10\" y1=\"11\" y2=\"17\"/> <line x1=\"14\" x2=\"14\" y1=\"11\" y2=\"17\"/>",
"repeat-2": "<path d=\"m2 9 3-3 3 3\"/> <path d=\"M13 18H7a2 2 0 0 1-2-2V6\"/> <path d=\"m22 15-3 3-3-3\"/> <path d=\"M11 6h6a2 2 0 0 1 2 2v10\"/>"
};
const icon = (name) => {
  const svg = new DOMParser().parseFromString(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" aria-hidden="true">${ICONS[name]}</svg>`, 'image/svg+xml').documentElement;
  return document.importNode(svg, true);
};
const run = (action) => async (...args) => {
  try {
    await action(...args);
    $('error').textContent = '';
  } catch (err) {
    $('error').textContent = err.message ?? err;
    notify(`Failed: ${err.message ?? err}`);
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
  '1xx': (f) => f.status >= 100 && f.status < 200,
  '2xx': (f) => f.status >= 200 && f.status < 300,
  '3xx': (f) => f.status >= 300 && f.status < 400,
  '4xx': (f) => f.status >= 400 && f.status < 500,
  '5xx': (f) => f.status >= 500 && f.status < 600,
};

/* Advanced filters: rows of field + operator + value, combined with AND / OR, savable as named presets */

const FIELDS = {
  URL: (f) => f.url,
  Host: (f) => parseUrl(f.url).hostname,
  Path: (f) => parseUrl(f.url).pathname,
  Query: (f) => parseUrl(f.url).search.replace(/^\?/, ''),
  Method: (f) => f.method ?? '',
  Status: (f) => String(f.status ?? ''),
  Type: (f) => f.type ?? '',
  Client: (f) => f.app ?? '',
  Comment: (f) => f.comment ?? '',
};
const regexes = new Map();
const regexOf = (text) => {
  if (!regexes.has(text)) {
    try { regexes.set(text, new RegExp(text, 'i')); } catch { regexes.set(text, null); }
  }
  return regexes.get(text);
};
const lower = (text) => text.toLowerCase();
const OPS = {
  Contains: (v, q) => lower(v).includes(lower(q)),
  'Not contains': (v, q) => !lower(v).includes(lower(q)),
  Equals: (v, q) => lower(v) === lower(q),
  'Starts with': (v, q) => lower(v).startsWith(lower(q)),
  'Ends with': (v, q) => lower(v).endsWith(lower(q)),
  'Matches Regex': (v, q) => regexOf(q)?.test(v) ?? true,
  'Not Match Regex': (v, q) => !(regexOf(q)?.test(v) ?? false),
};
function readJson(key, fallback) {
  try {
    const value = JSON.parse(localStorage.getItem(key));
    return value && typeof value === 'object' ? value : fallback;
  } catch {
    return fallback;
  }
}
const blankRow = () => ({ on: true, field: 'URL', op: 'Contains', value: '' });
const validRows = (rows) => (Array.isArray(rows) ? rows.filter((r) => r && FIELDS[r.field] && OPS[r.op] && typeof r.value === 'string').map((r) => ({ on: r.on !== false, field: r.field, op: r.op, value: r.value })) : []);
const loadAdv = () => {
  const saved = readJson('advFilter', null);
  const rows = validRows(saved?.rows);
  return { rows: rows.length ? rows : [blankRow()], mode: saved?.mode === 'any' ? 'any' : 'all', open: false, name: typeof saved?.name === 'string' ? saved.name : null };
};
let adv = loadAdv();
let savedFilters = (() => {
  const list = readJson('savedFilters', []);
  return Array.isArray(list) ? list.filter((x) => x && typeof x.name === 'string').map((x) => ({ ...x, rows: validRows(x.rows) })) : [];
})();
const advActive = () => adv.rows.filter((r) => r.on && r.value !== '');
const persistAdv = () => localStorage.setItem('advFilter', JSON.stringify({ rows: adv.rows, mode: adv.mode, name: adv.name }));
const advMatch = (f) => {
  const rows = advActive();
  if (!rows.length) return true;
  const test = (r) => OPS[r.op](FIELDS[r.field](f), r.value);
  return adv.mode === 'any' ? rows.some(test) : rows.every(test);
};
const filtersOn = () => chip !== 'All' || advActive().length > 0;
function resetFilters() {
  chip = 'All';
  adv = { rows: [blankRow()], mode: 'all', open: adv.open, name: null };
  persistAdv();
  renderBar();
  render();
}
function renderBar() {
  const bar = $('fbar');
  bar.hidden = !adv.open;
  $('filters').setAttribute('aria-pressed', String(adv.open));
  $('filters').classList.toggle('active', adv.open);
  if (!adv.open) return;
  const changed = () => {
    adv.name = null;
    persistAdv();
    const save = bar.querySelector('.ffoot .primary');
    if (save) save.disabled = !advActive().length;
    render();
  };
  const select = (options, value, onchange) => {
    const node = el('select', {}, ...options.map((o) => el('option', { value: o, textContent: o })));
    node.value = value;
    node.onchange = () => onchange(node.value);
    return node;
  };
  const rows = adv.rows.map((r, i) => {
    const input = el('input', { type: 'text', value: r.value, placeholder: 'Text', spellcheck: false, ariaLabel: 'Filter value' });
    const bad = () => input.classList.toggle('bad', /Regex/.test(r.op) && r.value !== '' && !regexOf(r.value));
    input.oninput = () => { r.value = input.value; bad(); changed(); };
    bad();
    const on = el('input', { type: 'checkbox', checked: r.on, title: 'On / off', ariaLabel: 'Enable this filter' });
    on.onchange = () => { r.on = on.checked; changed(); };
    return el('div', { className: 'frow' }, on,
      select(Object.keys(FIELDS), r.field, (v) => { r.field = v; changed(); }),
      select(Object.keys(OPS), r.op, (v) => { r.op = v; bad(); changed(); }),
      input,
      button('−', () => { adv.rows.splice(i, 1); if (!adv.rows.length) adv.rows.push(blankRow()); changed(); renderBar(); }, { className: 'fbtn', title: 'Remove this filter', ariaLabel: 'Remove filter' }),
      button('+', () => { adv.rows.splice(i + 1, 0, blankRow()); persistAdv(); renderBar(); bar.querySelectorAll('.frow input[type=text]')[i + 1]?.focus(); }, { className: 'fbtn', title: 'Add a filter', ariaLabel: 'Add filter' }));
  });
  bar.replaceChildren(...rows, el('div', { className: 'ffoot' },
    select(['AND all filters', 'OR any filter'], adv.mode === 'any' ? 'OR any filter' : 'AND all filters', (v) => { adv.mode = v.startsWith('OR') ? 'any' : 'all'; changed(); }),
    el('span', { className: 'fhint', textContent: 'Show ⌥⌘F · New row +  · Hide Esc' }),
    button('Reset', resetFilters, { title: 'Clear every filter' }),
    button('Save', saveFilterSheet, { className: 'primary', title: 'Save these filters as a named preset', disabled: !advActive().length })));
}
function saveFilterSheet() {
  const name = field('Name', adv.name ?? '');
  const save = () => {
    const text = name.input.value.trim().slice(0, 40);
    if (!text) return;
    const entry = { name: text, mode: adv.mode, rows: advActive().map((r) => ({ ...r })) };
    const at = savedFilters.findIndex((x) => x.name === text);
    if (at >= 0) savedFilters[at] = entry;
    else savedFilters.push(entry);
    localStorage.setItem('savedFilters', JSON.stringify(savedFilters));
    adv.name = text;
    persistAdv();
    $('sheet').close();
    render();
  };
  name.input.onkeydown = (e) => { if (e.key === 'Enter') save(); };
  sheet('Save filter', name.node, el('div', { className: 'actions' }, button('Save', save, { className: 'primary' })));
  name.input.focus();
}
function applySaved(entry) {
  if (adv.name === entry.name) return resetFilters();
  adv = { rows: entry.rows.filter((r) => FIELDS[r.field] && OPS[r.op]).map((r) => ({ on: true, field: r.field, op: r.op, value: String(r.value) })), mode: entry.mode === 'any' ? 'any' : 'all', open: adv.open, name: entry.name };
  if (!adv.rows.length) adv.rows.push(blankRow());
  persistAdv();
  renderBar();
  render();
}
function toggleBar(force) {
  adv.open = force ?? !adv.open;
  renderBar();
  if (adv.open) $('fbar').querySelector('input[type=text]')?.focus();
}

/* List and sidebar */

const favMatch = (f) => favMatchOf(source, f);
const favMatchOf = (src, f) => {
  const [, kind, ...rest] = src.split(':');
  return favKey(f, kind) === rest.join(':');
};

const inSource = (f, src = source) => {
  if (src.startsWith('file:')) return f.origin === src.slice(5);
  if (f.origin) return false;
  if (src === 'all') return true;
  const [base, host] = src.split('\t');
  if (host !== undefined && parseUrl(f.url).hostname !== host) return false;
  return base === `host:${parseUrl(f.url).hostname}` || base === `app:${f.app}` || base === `device:${f.app}` || (base.startsWith('fav:') && favMatchOf(src, f));
};
const visible = () => flows.filter((f) => inSource(f) && CHIPS[chip](f) && advMatch(f));

const favorites = (() => {
  try {
    const saved = JSON.parse(localStorage.getItem('favorites'));
    return Array.isArray(saved) ? saved.filter((x) => x && ['host', 'req'].includes(x.kind) && typeof x.value === 'string') : [];
  } catch {
    return [];
  }
})();
const reqKey = (f) => { const u = parseUrl(f.url); return `${f.method} ${u.origin ?? ''}${u.pathname}`; };
const favKey = (f, kind) => (kind === 'host' ? parseUrl(f.url).hostname : reqKey(f));
const isFav = (kind, value) => favorites.some((x) => x.kind === kind && x.value === value);
function toggleFav(kind, value) {
  const at = favorites.findIndex((x) => x.kind === kind && x.value === value);
  if (at >= 0) favorites.splice(at, 1);
  else favorites.push({ kind, value });
  localStorage.setItem('favorites', JSON.stringify(favorites));
  render();
}

const isDevice = (name) => /^[\d.]+$|:/.test(name ?? '');

const stored = (key, fallback) => {
  try {
    const value = JSON.parse(localStorage.getItem(key));
    return value && typeof value === 'object' ? value : fallback;
  } catch {
    return fallback;
  }
};
const collapsed = stored('sideCollapsed', {}); // section title to true
const opened = stored('sideOpen', {}); // device or app key to open/closed
const saveSide = () => {
  localStorage.setItem('sideCollapsed', JSON.stringify(collapsed));
  localStorage.setItem('sideOpen', JSON.stringify(opened));
};
let sideQuery = '';
let sideOrder = stored('sideOrder', []);
if (!Array.isArray(sideOrder)) sideOrder = [];
const setSideOrder = (order) => {
  sideOrder = order;
  localStorage.setItem('sideOrder', JSON.stringify(order));
  renderSidebar();
};
// Pointer-based (HTML5 drag and drop is taken over by the window's file drop).
function startSectionDrag(down, head, id, ids) {
  if (down.button !== 0) return;
  const host = $('sidebar');
  let moving = false;
  let at = ids.indexOf(id);
  const line = el('div', { className: 'drop-line' });
  const blocks = () => [...host.querySelectorAll(':scope > .block')];
  const move = (e) => {
    if (!moving && Math.abs(e.clientY - down.clientY) < 6) return;
    if (!moving) {
      moving = true;
      host.classList.add('reordering');
      head.parentElement.classList.add('dragging');
      host.append(line);
    }
    const list = blocks();
    at = list.findIndex((b) => e.clientY < b.getBoundingClientRect().top + b.getBoundingClientRect().height / 2);
    if (at < 0) at = list.length;
    const ref = list[at];
    const top = (ref ? ref.getBoundingClientRect().top : list.at(-1).getBoundingClientRect().bottom) - host.getBoundingClientRect().top + host.scrollTop;
    line.style.top = `${top}px`;
  };
  const up = () => {
    document.removeEventListener('pointermove', move);
    document.removeEventListener('pointerup', up);
    host.classList.remove('reordering');
    head.parentElement?.classList.remove('dragging');
    line.remove();
    if (!moving) return;
    head.addEventListener('click', (e) => e.stopImmediatePropagation(), { capture: true, once: true });
    const next = ids.filter((x) => x !== id);
    next.splice(at > ids.indexOf(id) ? at - 1 : at, 0, id);
    setSideOrder(next);
  };
  document.addEventListener('pointermove', move);
  document.addEventListener('pointerup', up);
}
let savedSessions = [];
async function loadSaved() {
  savedSessions = await invoke('saved_list').catch(() => []);
  renderSidebar();
}
function renameSavedSheet(from) {
  const name = field('Name', from);
  const error = el('div', { className: 'error' });
  const rename = async () => {
    try {
      await invoke('saved_rename', { name: from, to: name.input.value });
      $('sheet').close();
      await loadSaved();
    } catch (e) {
      error.textContent = e.message ?? String(e);
    }
  };
  name.input.onkeydown = (e) => { if (e.key === 'Enter') rename(); };
  sheet('Rename session', name.node, error, el('div', { className: 'actions' }, button('Rename', rename, { className: 'primary' })));
}
function saveFavoriteSheet(ids, saved) {
  const name = field('Name', `Session ${new Date().toLocaleString().replace(/[/:,]/g, '-')}`);
  const save = async () => {
    try {
      await invoke('saved_add', { name: name.input.value, ids });
      $('sheet').close();
      await loadSaved();
      notify('Saved to Favorites');
      await saved?.();
    } catch (e) {
      error.textContent = e.message ?? String(e);
    }
  };
  const error = el('div', { className: 'error' });
  name.input.onkeydown = (e) => { if (e.key === 'Enter') save(); };
  sheet('Save to Favorites', name.node, error, el('div', { className: 'actions' }, button('Save', save, { className: 'primary' })));
  name.input.focus();
  name.input.select();
}

function renderSidebar() {
  const groups = { host: new Map(), app: new Map(), device: new Map() };
  const note = (map, key, host, tunnel) => {
    const entry = map.get(key) ?? { count: 0, tunnel: true, hosts: new Map() };
    entry.count++;
    entry.tunnel &&= tunnel;
    entry.hosts.set(host, (entry.hosts.get(host) ?? 0) + 1);
    map.set(key, entry);
  };
  const openedFiles = new Map();
  for (const f of sideFlows) {
    if (f.origin) {
      openedFiles.set(f.origin, (openedFiles.get(f.origin) ?? 0) + 1);
      continue;
    }
    const host = parseUrl(f.url).hostname;
    note(groups.host, host, host, f.method === 'CONNECT');
    if (f.app) note(isDevice(f.app) ? groups.device : groups.app, f.app, host, false);
  }
  const q = sideQuery.trim().toLowerCase();
  const has = (text) => text.toLowerCase().includes(q);
  const item = (key, label, total, tunnel) => {
    const node = button('', () => {
      source = key;
      render();
    }, { className: `source${source === key ? ' active' : ''}`, title: label });
    node.oncontextmenu = (e) => {
      e.preventDefault();
      const ids = sideFlows.filter((f) => inSource(f, key)).map((f) => f.id);
      const what = key.includes('\t') ? `${label} on ${key.split('\t')[0].split(':').slice(1).join(':')}` : label;
      const host = key.startsWith('host:') ? key.slice(5) : null;
      openMenu(e.clientX, e.clientY, {}, [
        ...(host ? [[isFav('host', host) ? 'Unpin from Favorites' : 'Pin to Favorites', () => toggleFav('host', host), {}]] : []),
        [`Save ${what} to Favorites…`, () => saveFavoriteSheet(ids), { disabled: !ids.length }],
        '---',
        [`Export ${what} as HAR…`, () => invoke('export_flows', { ids, session: false }), { disabled: !ids.length }],
        [`Export ${what} as ProxyDude session…`, () => invoke('export_flows', { ids, session: true }), { disabled: !ids.length }],
      ]);
    };
    node.append(el('i', { className: tunnel ? 'tunnel' : '' }), el('span', { textContent: label }),
      el('small', { textContent: total }));
    return node;
  };

  /** A device or app that expands to the domains it connects to. */
  const parent = (kind, name, e) => {
    const key = `${kind}:${name}`;
    const matched = !q || has(name);
    const children = [...e.hosts].filter(([h]) => matched || has(h)).sort(([a], [b]) => a.localeCompare(b));
    const open = q ? true : (opened[key] ?? kind === 'device');
    const chev = button('', () => {
      opened[key] = !open;
      saveSide();
      renderSidebar();
    }, { className: `chev${open ? ' open' : ''}`, title: open ? 'Collapse' : 'Expand', ariaLabel: `${open ? 'Collapse' : 'Expand'} ${name}` });
    return el('div', { className: 'group' },
      el('div', { className: 'parent' }, chev, item(key, name, e.count, false)),
      open ? el('div', { className: 'children' },
        ...children.map(([h, n]) => item(`${key}\t${h}`, h, n, false))) : null);
  };

  const section = (title, kind) => {
    const entries = [...groups[kind]]
      .filter(([name, e]) => !q || has(name) || (kind !== 'host' && [...e.hosts.keys()].some(has)))
      .sort(([a], [b]) => a.localeCompare(b));
    if (!entries.length && (q || kind !== 'device')) return [];
    const shut = !q && collapsed[title];
    const head = button('', () => {
      collapsed[title] = !shut;
      saveSide();
      renderSidebar();
    }, { className: `section${shut ? '' : ' open'}`, ariaExpanded: String(!shut) });
    head.append(el('i', { className: 'chev-s' }), el('span', { textContent: title }), el('small', { textContent: entries.length }));
    if (!entries.length) {
      return [head, ...(shut ? [] : [el('p', { className: 'sidehint', textContent: 'No devices yet. Phones and tablets that use this proxy appear here, by IP, with the domains they connect to.' }),
        button('Connect a device…', () => wizard(), { className: 'sidelink' })])];
    }
    return [head, ...(shut ? [] : entries.map(([name, e]) =>
      kind === 'host' ? item(`host:${name}`, name, e.count, e.tunnel) : parent(kind, name, e)))];
  };

  const favs = favorites.filter(({ value }) => !q || has(value));
  const saved = savedSessions.filter(({ name }) => !q || has(name));
  const subhead = (title, open, toggle, count) => {
    const node = button('', toggle, { className: `subhead${open ? ' open' : ''}`, ariaExpanded: String(open) });
    node.append(el('i', { className: 'chev-s' }), el('span', { textContent: title }), el('small', { textContent: count }));
    return node;
  };
  const favItems = (() => {
    if (q && !favs.length && !saved.length) return [];
    const shut = !q && collapsed.Favorites;
    const head = button('', () => {
      collapsed.Favorites = !shut;
      saveSide();
      renderSidebar();
    }, { className: `section${shut ? '' : ' open'}`, ariaExpanded: String(!shut) });
    head.append(el('i', { className: 'chev-s' }), el('span', { textContent: 'Favorites' }), el('small', { textContent: favs.length + saved.length || '' }));
    if (shut) return [head];
    const pinShut = !q && collapsed.Pinned;
    const savedShut = !q && collapsed.Saved;
    const hint = (text) => el('p', { className: 'sidehint', textContent: text });
    return [head,
      subhead('Pinned', !pinShut, () => { collapsed.Pinned = !pinShut; saveSide(); renderSidebar(); }, favs.length || ''),
      ...(pinShut ? [] : favs.length ? favs.map(({ kind, value }) => {
        const total = sideFlows.filter((f) => !f.origin && favKey(f, kind) === value).length;
        const node = item(`fav:${kind}:${value}`, value, total, false);
        node.oncontextmenu = (e) => {
          e.preventDefault();
          e.stopPropagation();
          openMenu(e.clientX, e.clientY, {}, [['Remove from Favorites', () => toggleFav(kind, value)]]);
        };
        return node;
      }) : [hint('Right-click a domain and choose Pin to Favorites.')]),
      subhead('Saved', !savedShut, () => { collapsed.Saved = !savedShut; saveSide(); renderSidebar(); }, saved.length || ''),
      ...(savedShut ? [] : saved.length ? saved.map(({ name }) => {
        const node = button('', async () => {
          await invoke('saved_open', { name });
          await refresh();
          notify(`Opened ${name}`);
        }, { className: 'source saved', title: `Open ${name} (adds its requests to the list)` });
        node.append(el('span', { textContent: name }));
        node.oncontextmenu = (e) => {
          e.preventDefault();
          e.stopPropagation();
          openMenu(e.clientX, e.clientY, {}, [
            ['Open', async () => { await invoke('saved_open', { name }); await refresh(); notify(`Opened ${name}`); }, {}],
            ['Rename…', () => renameSavedSheet(name), {}],
            ['Delete', async () => { await invoke('saved_delete', { name }); await loadSaved(); }, { danger: true }],
          ]);
        };
        return node;
      }) : [hint('Right-click traffic and choose Save to Favorites.')])];
  })();
  if (source.startsWith('file:') && !openedFiles.has(source.slice(5))) source = 'all';
  const fileItems = !openedFiles.size ? [] : (() => {
    const names = [...openedFiles].filter(([name]) => !q || has(name)).sort(([a], [b]) => a.localeCompare(b));
    if (!names.length) return [];
    const shut = !q && collapsed.Opened;
    const head = button('', () => { collapsed.Opened = !shut; saveSide(); renderSidebar(); }, { className: `section${shut ? '' : ' open'}`, ariaExpanded: String(!shut) });
    head.append(el('i', { className: 'chev-s' }), el('span', { textContent: 'Opened files' }), el('small', { textContent: names.length }));
    return [head, ...(shut ? [] : names.map(([name, count]) => {
      const node = item(`file:${name}`, name, count, false);
      node.oncontextmenu = (e) => {
        e.preventDefault();
        e.stopPropagation();
        openMenu(e.clientX, e.clientY, {}, [['Close file', async () => {
          for (const f of sideFlows.filter((x) => x.origin === name)) await invoke('delete_flow', { id: f.id });
          picked = new Set();
          selected = detail = null;
          inspector();
          await refresh();
        }, { danger: true }]]);
      };
      return node;
    }))];
  })();
  const blocks = {
    favorites: favItems, devices: section('Remote devices', 'device'), apps: section('Apps', 'app'),
    domains: section('Domains', 'host'), files: fileItems,
  };
  const order = [...sideOrder.filter((id) => id in blocks), ...Object.keys(blocks).filter((id) => !sideOrder.includes(id))];
  const placed = order.filter((id) => blocks[id].length);
  const wrapped = placed.map((id) => {
    const node = el('div', { className: 'block' }, ...blocks[id]);
    node.dataset.id = id;
    const head = blocks[id][0];
    head.title = 'Drag to reorder, or right-click to move';
    head.onpointerdown = (e) => startSectionDrag(e, head, id, placed);
    head.oncontextmenu = (e) => {
      e.preventDefault();
      const at = placed.indexOf(id);
      const move = (to) => { const next = placed.filter((x) => x !== id); next.splice(to, 0, id); setSideOrder(next); };
      openMenu(e.clientX, e.clientY, {}, [['Move up', () => move(at - 1), { disabled: at === 0 }], ['Move down', () => move(at + 1), { disabled: at === placed.length - 1 }]]);
    };
    return node;
  });
  $('sidebar').replaceChildren(item('all', 'All traffic', sideFlows.filter((f) => !f.origin).length), ...wrapped);
}

$('sidefilter').oninput = () => {
  sideQuery = $('sidefilter').value;
  renderSidebar();
};

const fmtTime = (t) => {
  const d = new Date(t);
  return `${d.toLocaleTimeString([], { hour12: false })}.${String(d.getMilliseconds()).padStart(3, '0')}`;
};
const ms = (n) => (n == null ? '' : duration(n));
const STATES = { done: 'Completed', error: 'Failed', pending: 'Pending', paused: 'Paused', tunnel: 'Tunnel' };
const dotColor = (f) => (f.state === 'error' ? 'red' : f.state === 'paused' ? 'orange' : f.state === 'done'
  ? (f.status >= 400 ? 'orange' : 'green') : 'gray');
const bytes = (n) => (n ? size(n) : '');

/** Every column the list can show, in menu order. `sort` gives the sort value. */
const COLUMN_DEFS = [
  { id: 'ssl', label: 'SSL', width: 48, cell: (f) => (f.method === 'CONNECT' ? '⇄' : f.url.startsWith('https:') ? '🔒' : ''), sort: (f) => (f.url.startsWith('https:') ? 1 : 0) },
  { id: 'statusIcon', label: 'Status Icon', width: 56, cell: (f) => el('i', { className: `dot ${dotColor(f)}`, title: STATES[f.state] }), sort: (f) => f.state },
  { id: 'id', label: 'ID', width: 52, cell: (f) => f.id, sort: (f) => f.id, dim: true },
  { id: 'url', label: 'URL', width: 360, cell: (f) => f.url, sort: (f) => f.url },
  { id: 'host', label: 'Host', width: 200, cell: (f) => parseUrl(f.url).host, sort: (f) => parseUrl(f.url).host, cls: 'strong' },
  { id: 'path', label: 'Path', width: 380, cell: (f) => (f.method === 'CONNECT' ? '' : parseUrl(f.url).pathname), sort: (f) => parseUrl(f.url).pathname, dim: true },
  { id: 'query', label: 'Query', width: 200, cell: (f) => parseUrl(f.url).search.replace(/^\?/, ''), sort: (f) => parseUrl(f.url).search, dim: true },
  { id: 'client', label: 'Client', width: 130, cell: (f) => f.app ?? '', sort: (f) => f.app ?? '' },
  { id: 'method', label: 'Method', width: 84, cell: (f) => badge(f.method, methodColor[f.method] ?? 'purple'), sort: (f) => f.method },
  { id: 'status', label: 'Status', width: 90, cell: (f) => STATES[f.state] ?? f.state, sort: (f) => f.state },
  { id: 'code', label: 'Code', width: 74, cell: (f) => (f.status ? badge(f.status, statusColor(f.status)) : badge(f.state, f.state === 'error' ? 'red' : 'gray')), sort: (f) => f.status ?? 0 },
  { id: 'type', label: 'Type', width: 90, cell: (f) => kind(f.type), sort: (f) => f.type ?? '', dim: true },
  { id: 'date', label: 'Date', width: 96, cell: (f) => new Date(f.time).toLocaleDateString(), sort: (f) => f.time, dim: true },
  { id: 'time', label: 'Time', width: 104, cell: (f) => fmtTime(f.time), sort: (f) => f.time, dim: true },
  { id: 'duration', label: 'Duration', width: 88, cell: (f) => duration(f.duration), sort: (f) => f.duration ?? 0, dim: true },
  { id: 'complete', label: 'Time Complete', width: 124, cell: (f) => (f.duration == null ? '' : fmtTime(f.time + f.duration)), sort: (f) => f.time + (f.duration ?? 0), dim: true },
  { id: 'reqTotal', label: 'Request Total Time', width: 130, cell: (f) => ms(f.reqMs), sort: (f) => f.reqMs ?? 0, dim: true },
  { id: 'resTotal', label: 'Response Total Time', width: 140, cell: (f) => (f.duration == null || f.latency == null ? '' : ms(Math.max(0, f.duration - f.latency))), sort: (f) => (f.duration ?? 0) - (f.latency ?? 0), dim: true },
  { id: 'latency', label: 'Latency', width: 84, cell: (f) => ms(f.latency), sort: (f) => f.latency ?? 0, dim: true },
  { id: 'reqSize', label: 'Request Body Size', width: 140, cell: (f) => bytes(f.reqSize), sort: (f) => f.reqSize ?? 0, dim: true },
  { id: 'resSize', label: 'Response Body Size', width: 150, cell: (f) => bytes(f.resSize), sort: (f) => f.resSize ?? 0, dim: true },
  { id: 'reqWire', label: 'Request Body Size (Compressed)', width: 200, cell: (f) => bytes(f.reqWire), sort: (f) => f.reqWire ?? 0, dim: true },
  { id: 'resWire', label: 'Response Body Size (Compressed)', width: 210, cell: (f) => bytes(f.size), sort: (f) => f.size ?? 0, dim: true },
  { id: 'serverIp', label: 'Server IP Address', width: 140, cell: (f) => f.serverIp ?? '', sort: (f) => f.serverIp ?? '', dim: true },
  { id: 'edited', label: 'Edited', width: 110, cell: (f) => (f.edits ?? []).join(', '), sort: (f) => (f.edits ?? []).length },
  { id: 'comment', label: 'Comment', width: 180, cell: (f) => f.comment ?? '', sort: (f) => f.comment ?? '' },
  { id: 'gql', label: 'Query Name (GraphQL)', width: 160, cell: (f) => f.gql ?? '', sort: (f) => f.gql ?? '' },
];
const DEFAULT_COLUMNS = ['id', 'method', 'code', 'host', 'path', 'type', 'resSize', 'duration', 'time'];
const HEADER_WIDTH = 150;

const layout = (() => {
  const saved = stored('cols2', {});
  const ok = (id) => COLUMN_DEFS.some((d) => d.id === id) || /^(req|res):[\w-]{1,80}$/.test(id);
  const visible = Array.isArray(saved.visible) ? saved.visible.filter((id) => typeof id === 'string' && ok(id)) : [];
  const widths = saved.widths && typeof saved.widths === 'object' ? saved.widths : {};
  return { visible: visible.length ? visible : [...DEFAULT_COLUMNS], widths };
})();
const saveLayout = () => localStorage.setItem('cols2', JSON.stringify(layout));

/** A header column shows the value of one request or response header. */
const headerColumn = (id) => {
  const [side, name] = [id.slice(0, 3), id.slice(4)];
  const value = (f) => f.h?.[side]?.[name] ?? '';
  return { id, label: name, width: HEADER_WIDTH, cell: value, sort: value, dim: true, header: true, side, name };
};
const defOf = (id) => COLUMN_DEFS.find((d) => d.id === id) ?? headerColumn(id);
const columns = () => layout.visible.map(defOf);
const widthOf = (c) => layout.widths[c.id] ?? c.width;
const headerNames = (side) => layout.visible.filter((id) => id.startsWith(`${side}:`)).map((id) => id.slice(4));

let sort = stored('sort', { key: 'id', dir: 'asc' });
const sorted = () => {
  const get = (active.find((c) => c.id === sort.key) ?? defOf('id')).sort;
  const sign = sort.dir === 'desc' ? -1 : 1;
  return visible().sort((a, b) => {
    if (pinned.has(a.id) !== pinned.has(b.id)) return pinned.has(a.id) ? -1 : 1;
    const x = get(a);
    const y = get(b);
    return sign * (typeof x === 'string' ? x.localeCompare(y) : x - y) || a.id - b.id;
  });
};

let active = [];
const pinned = new Set();

/** Highlight rules: a wildcard (`*` matches anything) or regex pattern plus a colour; first match wins. */
let highlights = stored('highlights', []);
highlights = Array.isArray(highlights) ? highlights.filter((r) => r && typeof r.pattern === 'string' && typeof r.color === 'string') : [];
const saveHighlights = () => {
  localStorage.setItem('highlights', JSON.stringify(highlights));
  render();
};
const matchers = new Map();
const noScheme = (text) => text.replace(/^[a-z][a-z0-9+.-]*:\/\//i, '');
/** The URL as shown, plus the same URL with its default port (:443 / :80) removed or added, so a rule matches either way. */
function urlForms(url) {
  const m = /^(https?|wss?):\/\/([^/?#]*)(.*)$/i.exec(url);
  if (!m) return [noScheme(url)];
  const port = /^(https|wss)$/i.test(m[1]) ? '443' : '80';
  const bare = m[2].replace(new RegExp(`:${port}$`), '');
  return [noScheme(url), bare === m[2] ? (m[2].includes(':') ? null : `${m[2]}:${port}`) : bare].filter(Boolean).map((h, i) => (i ? h + m[3] : h));
}
const matchesRule = (re, regex, url) => (regex ? re.test(url) : urlForms(url).some((u) => re.test(u)));
function matcher(rule) {
  const key = `${rule.regex ? 'r' : 'w'}${rule.pattern}`;
  if (!matchers.has(key)) {
    let re = null;
    try {
      re = rule.regex ? new RegExp(rule.pattern, 'i')
        : new RegExp(noScheme(rule.pattern).split('*').map((p) => p.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('.*'), 'i');
    } catch { /* an invalid pattern matches nothing */ }
    matchers.set(key, re);
  }
  return matchers.get(key);
}
let highlightsOn = localStorage.getItem('highlightsOn') !== '0';
const ruleColor = (f) => highlightsOn && highlights.find((r) => matcher(r) && matchesRule(matcher(r), r.regex, f.url))?.color;

function highlightForm(initial, done) {
  let color = 'yellow';
  const pattern = field('URL pattern. Use * for any part, e.g. api/*/orders', initial);
  const regex = el('input', { type: 'checkbox' });
  const picks = COLORS.map((c) => button('', () => {
    color = c;
    picks.forEach((b) => b.classList.toggle('on', b.title === c));
  }, { className: `swatch ${c}${c === color ? ' on' : ''}`, title: c }));
  const error = el('div', { className: 'error' });
  const hint = el('p', { className: 'hint' });
  const count = () => {
    const text = pattern.input.value.trim();
    const re = text ? matcher({ pattern: text, regex: regex.checked }) : null;
    hint.textContent = !text ? '' : !re ? 'Invalid pattern' : `Matches ${flows.filter((f) => matchesRule(re, regex.checked, f.url)).length} of ${flows.length} requests now`;
  };
  pattern.input.oninput = regex.onchange = count;
  count();
  return el('div', {}, pattern.node, hint,
    el('label', { className: 'check' }, regex, ' Regular expression'),
    el('div', { className: 'menu-colors' }, ...picks), error,
    button('Add highlight', () => {
      const text = pattern.input.value.trim();
      try {
        if (!text) throw new Error('Enter a pattern');
        if (regex.checked) new RegExp(text);
      } catch (e) {
        error.textContent = e.message;
        return;
      }
      highlights.push({ pattern: text, regex: regex.checked, color });
      saveHighlights();
      done();
    }, { className: 'primary' }));
}

function highlightSheet(f) {
  const u = parseUrl(f.url);
  sheet('Highlight all matching', el('p', { className: 'help', textContent: 'Every request, now and later, whose URL matches is highlighted. Replace a part of the path with * to match all of them.' }),
    highlightForm(`${u.host}${u.pathname}`, () => $('sheet').close()));
}

function row(f) {
  const tr = el(
    'tr',
    { className: `${f.state}${f.id === selected ? ' selected' : ''}${picked.has(f.id) ? ' picked' : ''}${pinned.has(f.id) ? ' pinned' : ''}`, title: f.url, onpointerdown: (e) => pick(e, f.id) },
    ...active.map((c) => el('td', { className: [c.dim && 'dim', c.cls].filter(Boolean).join(' ') }, c.cell(f))),
  );
  tr.dataset.id = f.id;
  const color = f.color || ruleColor(f);
  if (color) tr.dataset.color = color;
  return tr;
}

const paint = () => {
  const rows = [...$('flows').children];
  const on = rows.map((tr) => picked.has(Number(tr.dataset.id)));
  $('flows').classList.toggle('multi', picked.size > 1);
  rows.forEach((tr, i) => {
    tr.classList.toggle('picked', on[i]);
    tr.classList.toggle('pk-first', on[i] && !on[i - 1]);
    tr.classList.toggle('pk-last', on[i] && !on[i + 1]);
  });
  $('count').textContent = picked.size > 1 ? `${picked.size} selected` : `${sorted().length} of ${flows.length} requests`;
};

const rangeIds = (from, to) => {
  const ids = sorted().map((f) => f.id);
  const [a, b] = [ids.indexOf(from), ids.indexOf(to)];
  return a < 0 || b < 0 ? [to] : ids.slice(Math.min(a, b), Math.max(a, b) + 1);
};

/** Click, shift-click, cmd-click, or press and drag across rows. */
function pick(down, id) {
  if (down.button !== 0) return;
  if (down.metaKey || down.ctrlKey) {
    if (!picked.delete(id)) picked.add(id);
    anchor = id;
    paint();
    if (picked.has(id)) run(() => select(id))();
    return;
  }
  const base = down.shiftKey && anchor !== null ? anchor : id;
  if (!down.shiftKey || anchor === null) anchor = id;
  picked = new Set(rangeIds(base, id));
  paint();
  if (!down.shiftKey) run(() => select(id))();
  const list = $('list');
  const move = (e) => {
    window.getSelection()?.removeAllRanges();
    const box = list.getBoundingClientRect();
    if (e.clientY < box.top + 24) list.scrollTop -= 16;
    else if (e.clientY > box.bottom - 24) list.scrollTop += 16;
    const over = document.elementFromPoint(e.clientX, Math.min(Math.max(e.clientY, box.top + 1), box.bottom - 1))?.closest('#flows tr');
    if (!over) return;
    picked = new Set(rangeIds(base, Number(over.dataset.id)));
    paint();
  };
  const up = () => {
    window.removeEventListener('pointermove', move);
    window.removeEventListener('pointerup', up);
  };
  window.addEventListener('pointermove', move);
  window.addEventListener('pointerup', up);
}

function render() {
  const rows = sorted();
  $('flows').replaceChildren(...rows.map(row));
  $('empty').style.display = rows.length ? 'none' : 'flex';
  const alive = new Set(flows.map((f) => f.id));
  picked = new Set([...picked].filter((id) => alive.has(id)));
  paint();
  renderSidebar();
  const count = advActive().length;
  $('fcount').hidden = !count;
  $('fcount').textContent = count;
  $('chips').replaceChildren(
    ...Object.keys(CHIPS).map((name) =>
      button(name, () => {
        chip = name;
        render();
      }, { className: `chip${chip === name ? ' active' : ''}` })),
    ...savedFilters.map((entry) => {
      const node = button(entry.name, () => applySaved(entry), { className: `chip saved${adv.name === entry.name ? ' active' : ''}`, title: 'Saved filter. Right-click to delete' });
      node.oncontextmenu = (e) => {
        e.preventDefault();
        openMenu(e.clientX, e.clientY, {}, [[`Delete “${entry.name}”`, () => {
          savedFilters = savedFilters.filter((x) => x !== entry);
          localStorage.setItem('savedFilters', JSON.stringify(savedFilters));
          if (adv.name === entry.name) adv.name = null;
          render();
        }, { danger: true }]]);
      };
      return node;
    }),
    ...(filtersOn() ? [button('Reset Filters', resetFilters, { className: 'chip reset' })] : []));
}

const stamp = (f) => `${f.id} ${f.state} ${f.status} ${f.size} ${f.messages}`;

let announced = new Set();

async function refresh() {
  flows = await invoke('list', { query: $('search').value, reqHeaders: headerNames('req'), resHeaders: headerNames('res') });
  const narrowed = $('search').value || headerNames('req').length || headerNames('res').length;
  sideFlows = narrowed ? await invoke('list', { query: '', reqHeaders: [], resHeaders: [] }) : flows;
  const next = JSON.stringify([flows, narrowed ? sideFlows : 0]);
  if (next !== listed) render();
  listed = next;
  // Jump to a request that just stopped at a breakpoint so it can be edited right away.
  const stopped = flows.filter((f) => f.state === 'paused').map((f) => f.id);
  const fresh = stopped.find((id) => !announced.has(id));
  announced = new Set(stopped);
  if (fresh && !$('sheet').open) {
    picked = new Set([fresh]);
    selected = fresh;
    paint();
    notify('Stopped at a breakpoint. Edit it in the inspector, then Continue.');
  }
  const current = flows.find((f) => f.id === selected);
  // Re-render details only on changes so breakpoint edits in progress are not overwritten.
  if (current && stamp(current) !== shown) await select(selected);
}

/* Tools: code generation and diff */

const quote = (text) => `'${text.replaceAll("'", `'\\''`)}'`;
// Bodies are shown decoded, so their content-encoding must not be sent with them.
const decodedHeaders = (headers) => headers.filter(([k]) => k.toLowerCase() !== 'content-encoding');
const sendable = (f) => decodedHeaders(f.reqHeaders).filter(([k]) => !/^(host|content-length|connection)$|^:/i.test(k));

const GENERATORS = {
  cURL: (f) => [`curl -X ${quote(f.method)} ${quote(f.url)}`,
    ...sendable(f).map(([k, v]) => `-H ${quote(`${k}: ${v}`)}`),
    ...(f.reqBody ? [`--data-raw ${quote(f.reqBody)}`] : [])].join(' \\\n  '),
  fetch: (f) => `await fetch(${JSON.stringify(f.url)}, ${JSON.stringify(
    { method: f.method, headers: sendable(f), ...(f.reqBody && { body: f.reqBody }) }, null, 2)});`,
  Python: (f) => `import requests\n\nrequests.request(\n    ${JSON.stringify(f.method)},\n    ${JSON.stringify(f.url)},\n` +
    `    headers=${JSON.stringify(Object.fromEntries(sendable(f)))},\n` +
    (f.reqBody ? `    data=${JSON.stringify(f.reqBody)}.encode(),\n` : '') + ')',
};

function codeView(f) {
  const output = el('pre', { className: 'code' });
  const show = (name) => (output.textContent = GENERATORS[name](f));
  show('cURL');
  sheet('Copy as code',
    el('div', { className: 'tabs' }, ...Object.keys(GENERATORS).map((name) => button(name, () => show(name), { className: 'tab' }))),
    f.reqBody === null ? el('div', { className: 'error', textContent: 'The binary body is left out.' }) : null,
    output,
    button('Copy', () => navigator.clipboard.writeText(output.textContent), { className: 'primary' }));
}

/*
 * JSON that keeps numbers exactly as written. JSON.parse rounds large IDs, so numbers
 * that would change are carried as marked strings and unmarked when printed.
 */
const MARK = '\u0001';
function parseJson(text) {
  JSON.parse(text); // the text itself must be valid
  return JSON.parse(mapTokens(text, (token) => (token[0] === '"' || String(Number(token)) === token ? token : `"\\u0001${token}"`)));
}
/**
 * Rewrites every string and number in valid JSON. Strings are skipped by hand: a regex
 * that matches a whole string silently gives up on large ones in WebKit.
 */
function mapTokens(json, map) {
  const start = /"|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g;
  let out = '';
  let last = 0;
  for (let m = start.exec(json); m; m = start.exec(json)) {
    let token = m[0];
    if (token === '"') {
      let end = m.index;
      let slashes;
      do {
        end = json.indexOf('"', end + 1);
        for (slashes = 0; json[end - 1 - slashes] === '\\'; slashes++);
      } while (slashes % 2);
      token = json.slice(m.index, end + 1);
      start.lastIndex = end + 1;
    }
    out += json.slice(last, m.index) + map(token, start.lastIndex);
    last = start.lastIndex;
  }
  return out + json.slice(last);
}
const toJson = (value, indent) => JSON.stringify(value, null, indent)?.replace(/"\\u0001([-+.\deE]+)"/g, '$1');
const exactNumber = (v) => typeof v === 'string' && v.startsWith(MARK);

function prettyText(body) {
  try {
    return toJson(parseJson(body), 2);
  } catch {
    return body ?? '(binary)';
  }
}

const asText = (f) => [
  `${f.method} ${f.url}`, headerText(f.reqHeaders), prettyText(f.reqProto ?? f.reqBody),
  `HTTP ${f.status ?? ''}`, headerText(f.resHeaders), prettyText(f.resProto ?? f.resBody),
].join('\n').split('\n').slice(0, 3000);

/** Line diff by longest common subsequence. */
function diffLines(a, b) {
  const common = Array.from({ length: a.length + 1 }, () => new Uint16Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      common[i][j] = a[i] === b[j] ? common[i + 1][j + 1] + 1 : Math.max(common[i + 1][j], common[i][j + 1]);
  const lines = [];
  for (let i = 0, j = 0; i < a.length || j < b.length;) {
    if (i < a.length && a[i] === b[j]) lines.push([' ', a[i++], j++]);
    else if (i < a.length && (j === b.length || common[i + 1][j] >= common[i][j + 1])) lines.push(['-', a[i++]]);
    else lines.push(['+', b[j++]]);
  }
  return lines;
}

async function diffView(a, b) {
  const [left, right] = await Promise.all([invoke('detail', { id: a }), invoke('detail', { id: b })]);
  const colors = { '-': 'removed', '+': 'added' };
  sheet(`Diff #${a} → #${b}`, el('pre', {}, ...diffLines(asText(left), asText(right)).map(([mark, line]) =>
    el('div', { className: colors[mark] ?? '', textContent: `${mark} ${line}` }))));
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
  const word = /\b(true|false|null)\b/g;
  // Text between strings and numbers holds only punctuation and literals.
  const plain = (text) => text.split(word).forEach((part, i) => pre.append(i % 2 ? el('span', { className: 'literal', textContent: part }) : part));
  let last = 0;
  mapTokens(json, (token, end) => {
    const className = token[0] !== '"' ? 'number' : /^\s*:/.test(json.slice(end, end + 8)) ? 'key' : 'string';
    plain(json.slice(last, end - token.length));
    pre.append(el('span', { className, textContent: token }));
    last = end;
    return '';
  });
  plain(json.slice(last));
  return pre;
}

/** Indents XML, HTML or SVG. Text only; nothing is parsed or executed. */
function formatMarkup(text) {
  const tokens = text.replace(/>\s+</g, '><').match(/<!--[\s\S]*?-->|<!\[CDATA\[[\s\S]*?\]\]>|<[^>]+>|[^<]+/g) ?? [];
  const empty = /^<(area|base|br|col|embed|hr|img|input|link|meta|source|track|wbr|[?!])/i;
  let depth = 0;
  const lines = [];
  let inline = false; // the last line is an opening tag followed by its text
  for (const token of tokens) {
    const t = token.trim();
    if (!t) continue;
    const text = !t.startsWith('<');
    if (t.startsWith('</')) {
      depth = Math.max(0, depth - 1);
      if (inline) {
        lines[lines.length - 1] += t;
        inline = false;
        continue;
      }
    }
    if (text && lines.length && /^<[^!?/]/.test(lines.at(-1).trim()) && !lines.at(-1).endsWith('/>') && !empty.test(lines.at(-1).trim()) && !inline) {
      lines[lines.length - 1] += t;
      inline = true;
      continue;
    }
    inline = false;
    lines.push('  '.repeat(depth) + t);
    if (/^<[^!?/]/.test(t) && !t.endsWith('/>') && !empty.test(t)) depth++;
  }
  return lines.join('\n');
}

const contentType = (headers) => (headers.find(([k]) => k.toLowerCase() === 'content-type')?.[1] ?? '').toLowerCase();

/* Interactive trees. Everything is built from text nodes. */

const NODE_LIMIT = 5000;
const FORMAT_LIMIT = 12_000_000;
const HIGHLIGHT_LIMIT = 2_000_000;
const PAGE = 200;
const countNodes = (v) => (v && typeof v === 'object' ? 1 + Object.values(v).reduce((n, c) => n + countNodes(c), 0) : 1);

/** Text with every occurrence of the search term wrapped in <mark>. */
function marked(text, q) {
  if (!q) return [text];
  const lower = text.toLowerCase();
  const parts = [];
  let at = 0;
  for (let i = lower.indexOf(q); i >= 0; i = lower.indexOf(q, at)) {
    parts.push(text.slice(at, i), el('mark', { textContent: text.slice(i, i + q.length) }));
    at = i + q.length;
  }
  parts.push(text.slice(at));
  return parts;
}

const jsonKind = (v) => (v === null ? 'null' : Array.isArray(v) ? 'array' : exactNumber(v) ? 'number' : typeof v);

/** A tree node: a caret row that opens a lazily built list of children. */
function branch(head, build, open) {
  const wrap = el('div', { className: 'tnode' });
  const kids = el('div', { className: 'tkids' });
  let built = false;
  const set = (on) => {
    wrap.classList.toggle('open', on);
    if (on && !built) {
      built = true;
      kids.replaceChildren(...build().filter(Boolean));
    }
  };
  head.classList.add('thead');
  head.prepend(el('i', { className: 'caret' }));
  // Dragging to select text must not fold the node.
  head.onclick = () => window.getSelection().isCollapsed && set(!wrap.classList.contains('open'));
  wrap.append(head, kids);
  set(open);
  return wrap;
}

function jsonTree(root, q, mode) {
  const all = mode === 'all' && countNodes(root) <= NODE_LIMIT;
  const memo = new WeakMap();
  const sub = (v) => {
    if (!memo.has(v)) memo.set(v, Object.entries(v).some(([k, c]) => holds(c, k)));
    return memo.get(v);
  };
  const holds = (v, key) => (key !== null && String(key).toLowerCase().includes(q))
    || (v && typeof v === 'object' ? sub(v) : String(v).toLowerCase().includes(q));
  const menuFor = (e, value, key, path) => {
    e.preventDefault();
    e.stopPropagation();
    openMenu(e.clientX, e.clientY, {}, [
      ['Copy Value', () => copy(exactNumber(value) ? value.slice(1) : typeof value === 'string' ? value : toJson(value, 2), 'value')],
      ['Copy Path', () => copy(path, 'path')],
      ['Copy Key', () => copy(String(key ?? ''), 'key'), { disabled: key === null }],
    ]);
  };
  const node = (key, value, path, depth) => {
    if (q && !holds(value, key)) return null;
    const label = key === null ? [] : [el('span', { className: 'key' }, ...marked(typeof key === 'number' ? String(key) : `"${key}"`, q)), ': '];
    const kind = jsonKind(value);
    if (kind !== 'object' && kind !== 'array') {
      const text = toJson(value);
      const row = el('div', { className: 'tleaf' }, ...label,
        el('span', { className: kind === 'string' ? 'string' : kind === 'number' ? 'number' : 'literal' }, ...marked(text, q)));
      row.oncontextmenu = (e) => menuFor(e, value, key, path);
      return row;
    }
    const entries = kind === 'array' ? value.map((v, i) => [i, v]) : Object.entries(value);
    const summary = kind === 'array' ? `[ ${entries.length} ]` : `{ ${entries.length} }`;
    const head = el('div', {}, ...label, el('span', { className: 'dim', textContent: summary }));
    head.oncontextmenu = (e) => menuFor(e, value, key, path);
    const child = ([k, v]) => node(k, v, kind === 'array' ? `${path}[${k}]` : /^[A-Za-z_]\w*$/.test(k) ? `${path}.${k}` : `${path}["${k}"]`, depth + 1);
    const page = (from) => {
      const rows = entries.slice(from, from + PAGE).map(child);
      if (from + PAGE < entries.length) {
        const more = el('button', { type: 'button', className: 'more', textContent: `Show ${Math.min(PAGE, entries.length - from - PAGE)} more of ${entries.length - from - PAGE}` });
        more.onclick = () => more.replaceWith(...page(from + PAGE).filter(Boolean));
        rows.push(more);
      }
      return rows;
    };
    return branch(head, () => page(0), q ? true : all || (mode !== 'none' && depth < 2) || depth < 1);
  };
  return node(null, root, '$', 0) ?? placeholder('No matches');
}

function xmlTree(doc, q, mode) {
  const all = mode === 'all';
  const own = (n) => [...n.childNodes].filter((c) => c.nodeType === 3 || c.nodeType === 4).map((c) => c.textContent.trim()).filter(Boolean).join(' ');
  const attrs = (n) => [...n.attributes].map((a) => ` ${a.name}="${a.value}"`).join('');
  const holds = (n) => `${n.tagName}${attrs(n)} ${own(n)}`.toLowerCase().includes(q) || [...n.children].some(holds);
  const node = (n, path, depth) => {
    if (q && !holds(n)) return null;
    const text = own(n);
    const tag = (open) => el('span', { className: 'key' }, ...marked(open ? `<${n.tagName}${attrs(n)}>` : `</${n.tagName}>`, q));
    const menu = (e) => {
      e.preventDefault();
      e.stopPropagation();
      openMenu(e.clientX, e.clientY, {}, [
        ['Copy Element', () => copy(new XMLSerializer().serializeToString(n), 'element')],
        ['Copy Text', () => copy(text, 'text'), { disabled: !text }],
        ['Copy Path', () => copy(path, 'path')],
      ]);
    };
    if (!n.children.length) {
      const row = el('div', { className: 'tleaf' }, tag(true), el('span', { className: 'string' }, ...marked(text, q)), tag(false));
      row.oncontextmenu = menu;
      return row;
    }
    const head = el('div', {}, tag(true), el('span', { className: 'dim', textContent: ` ${n.children.length}` }));
    head.oncontextmenu = menu;
    const seen = {};
    return branch(head, () => [...n.children].map((c) => {
      seen[c.tagName] = (seen[c.tagName] ?? 0) + 1;
      return node(c, `${path}/${c.tagName}[${seen[c.tagName]}]`, depth + 1);
    }), q ? true : all || (mode !== 'none' && depth < 2) || depth < 1);
  };
  return node(doc.documentElement, `/${doc.documentElement.tagName}`, 0) ?? placeholder('No matches');
}

const VIEWS = ['Auto', 'JSON', 'XML', 'HTML', 'Form', 'Text', 'Hex'];

function hexDump(bytes) {
  const lines = [];
  for (let i = 0; i < bytes.length; i += 16) {
    const row = bytes.slice(i, i + 16);
    const hex = [...row].map((b) => b.toString(16).padStart(2, '0')).join(' ').padEnd(47);
    const ascii = [...row].map((b) => (b >= 32 && b < 127 ? String.fromCharCode(b) : '.')).join('');
    lines.push(`${i.toString(16).padStart(8, '0')}  ${hex}  ${ascii}`);
  }
  return lines.join('\n');
}

/** Builds the view for one type; `null` when the body cannot be shown that way. */
function makeView(type, body, ctype, bytes) {
  if (type === 'Hex') {
    const data = bytes ? Uint8Array.from(atob(bytes), (c) => c.charCodeAt(0)) : new TextEncoder().encode(body ?? '').slice(0, 65536);
    return { label: 'Hex', pretty: () => el('pre', { textContent: hexDump(data) }) };
  }
  if (body === null) return null;
  if (type === 'JSON') {
    try {
      const data = parseJson(body);
      return { label: 'JSON', data, pretty: () => { const text = toJson(data, 2); return text.length < HIGHLIGHT_LIMIT ? highlight(text) : el('pre', { textContent: text }); } };
    } catch {
      return null;
    }
  }
  if (type === 'XML') {
    const doc = new DOMParser().parseFromString(body, 'application/xml');
    if (doc.querySelector('parsererror') || !doc.documentElement) return null;
    return { label: 'XML', data: doc, pretty: () => el('pre', { textContent: formatMarkup(body) }) };
  }
  if (type === 'HTML') return { label: 'HTML', pretty: () => el('pre', { textContent: formatMarkup(body) }) };
  if (type === 'Form') return { label: 'Form', pretty: () => pairs([...new URLSearchParams(body)]) };
  return { label: 'Text', pretty: () => el('pre', { textContent: body }) };
}

function detectView(body, ctype, bytes) {
  if (body === null) return bytes ? 'Hex' : null;
  if (body.length >= FORMAT_LIMIT) return 'Text';
  if ((/json/.test(ctype) || /^\s*[[{]/.test(body)) && makeView('JSON', body)) return 'JSON';
  if (/html/.test(ctype)) return 'HTML';
  if ((/xml|svg/.test(ctype) || /^\s*<[?!a-z]/i.test(body)) && makeView('XML', body)) return 'XML';
  if (/^\s*<[?!a-z]/i.test(body)) return 'HTML';
  if (/x-www-form-urlencoded/.test(ctype)) return 'Form';
  return 'Text';
}

function bodyView(body, headers = [], truncated = false, bytes = null) {
  const ctype = contentType(headers);
  if (body === null && !bytes) return placeholder('Binary body');
  if (body !== null && !body) return placeholder('No body');
  const auto = truncated ? 'Text' : detectView(body, ctype, bytes);
  const state = { type: 'Auto', tree: localStorage.getItem('bodyMode') !== 'pretty', mode: '', q: '' };
  const box = el('div', { className: 'bodybox' });
  const bar = el('div', { className: 'bodybar' });
  const toggle = button('', () => {
    state.tree = !state.tree;
    localStorage.setItem('bodyMode', state.tree ? 'tree' : 'pretty');
    draw();
  });
  const expand = button('Expand all', () => {
    state.mode = 'all';
    draw();
    const data = makeView(state.type === 'Auto' ? auto : state.type, body, ctype, bytes)?.data;
    if (data && !data.nodeType && countNodes(data) > NODE_LIMIT) notify('Too large to expand all at once. Use Pretty to see the whole body.');
  });
  const collapse = button('Collapse all', () => { state.mode = 'none'; draw(); });
  const search = el('input', { type: 'search', placeholder: 'Search', spellcheck: false, className: 'treesearch' });
  search.oninput = () => {
    state.q = search.value.trim().toLowerCase();
    state.mode = '';
    draw();
  };
  const select = el('select', { className: 'viewtype', title: 'View as', ariaLabel: 'View as' },
    ...VIEWS.map((v) => el('option', { value: v, textContent: v === 'Auto' ? `Auto (${auto})` : v })));
  select.onchange = () => {
    state.type = select.value;
    draw();
  };
  const copyButton = button('Copy', async () => { await navigator.clipboard.writeText(body ?? ''); notify('Body copied'); });
  const notice = el('div', { className: 'error' });

  function draw() {
    const wanted = state.type === 'Auto' ? auto : state.type;
    let view = makeView(wanted, body, ctype, bytes);
    notice.textContent = '';
    if (!view) {
      notice.textContent = `Cannot show this body as ${wanted}.`;
      view = body === null ? makeView('Hex', body, ctype, bytes) : makeView('Text', body, ctype, bytes);
    } else if (truncated) {
      notice.textContent = 'This body is incomplete: it was cut off in transfer or is over the 16 MB capture limit.';
    } else if (state.type === 'Auto' && body && body.length >= FORMAT_LIMIT) {
      notice.textContent = 'This body is too large to format (over 12 MB), so it is shown as plain text.';
    }
    const tree = !!view.data && state.tree;
    toggle.textContent = state.tree ? 'Pretty' : 'Tree';
    for (const x of [toggle, expand, collapse, search]) x.hidden = x === toggle ? !view.data : !tree;
    bar.replaceChildren(el('small', { textContent: view.label }), select, toggle, expand, collapse, search, copyButton);
    box.replaceChildren(tree
      ? el('div', { className: 'tree' }, view.data.nodeType ? xmlTree(view.data, state.q, state.mode) : jsonTree(view.data, state.q, state.mode))
      : view.pretty());
  }
  draw();
  return el('div', {}, bar, notice, box);
}

const previewView = (src) => el('div', { className: 'previewbox' }, el('img', { className: 'preview', src, alt: 'Preview' }));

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
  let graphql = null;
  try {
    const body = parseJson(f.reqBody);
    if (typeof body.query === 'string') graphql = body;
  } catch {
    // Not a GraphQL request.
  }
  const raw = (first, headers, body) => () => el('pre', { textContent: `${first}\n${headerText(headers)}\n${body ?? '(binary)'}` });

  const request = pane('request', 'Request', {
    Headers: () => pairs(f.reqHeaders),
    Query: () => pairs([...url.searchParams]),
    Cookies: () => pairs(cookies(f.reqHeaders, 'cookie', true)),
    Body: () => bodyView(f.reqBody, f.reqHeaders, false, f.reqBytes),
    ...(f.reqPreview && { Preview: () => previewView(f.reqPreview) }),
    ...(graphql && {
      GraphQL: () => el('div', {},
        el('pre', { textContent: `${graphql.operationName ?? ''}\n${graphql.query}` }),
        highlight(toJson(graphql.variables ?? {}, 2))),
    }),
    ...(f.reqProto && { Protobuf: () => el('pre', { textContent: f.reqProto }) }),
    Raw: raw(`${f.method} ${url.pathname}${url.search}`, f.reqHeaders, f.reqBody),
  });
  const response = pane('response', 'Response', {
    ...(f.messages.length && {
      Messages: () => el('div', {}, ...f.messages.map((m) =>
        el('div', { className: 'message' },
          el('span', { className: m.fromClient ? 'blue' : 'green', textContent: m.fromClient ? '↑' : '↓' }),
          el('span', { textContent: m.text })))),
    }),
    Body: () => (f.status ? bodyView(f.resBody, f.resHeaders, f.resTruncated, f.resBytes) : placeholder(f.state === 'error' ? 'No response' : 'Waiting…')),
    ...(f.resPreview && { Preview: () => previewView(f.resPreview) }),
    ...(f.resProto && { Protobuf: () => el('pre', { textContent: f.resProto }) }),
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
      !connect && button('Repeat', () => repeatIds([f.id])),
      !connect && button('Code', () => codeView(f)),
      !connect && (compare && compare !== f.id
        ? button(`Diff with #${compare}`, () => diffView(compare, f.id))
        : button(compare === f.id ? 'Marked' : 'Mark for diff', () => {
          compare = f.id;
          inspector();
        })),
      !connect && button('Edit & Repeat', () =>
        composer({ method: f.method, url: f.url, headers: f.reqHeaders, body: f.reqBody, response: f, from: f.id })),
    ),
    f.error && el('div', { className: 'error', textContent: f.error }),
    f.paused ? breakpointForm(f.id, f.paused)
      : connect ? placeholder('Encrypted traffic. Enable SSL proxying, then repeat the request.')
        : el('div', { className: 'panes' }, request, response),
  ].filter(Boolean));
}

async function select(id) {
  selected = id;
  if (!picked.has(id)) picked = new Set([id]);
  for (const tr of $('flows').children) tr.classList.toggle('selected', Number(tr.dataset.id) === id);
  paint();
  const f = await invoke('detail', { id });
  if (selected !== id) return;
  detail = f;
  shown = stamp({ ...f, messages: f.messages.length });
  inspector();
}

async function enableSsl(host) {
  const rules = await invoke('get_rules');
  rules.sslHosts = [...new Set([...rules.sslHosts, host])];
  rules.sslDisabled = rules.sslDisabled.filter((h) => h !== host);
  rules.off = rules.off.filter((f) => f !== 'ssl');
  await invoke('set_rules', { rules });
  $('inspector').replaceChildren(placeholder(`SSL proxying is on for ${host}. Repeat the request.`));
}

/* Forms */

function field(label, value, rows = 1) {
  const input = el(rows > 1 ? 'textarea' : 'input', { value: value ?? '', spellcheck: false });
  if (rows > 1) input.rows = rows;
  return { input, node: el('label', { className: 'field' }, label, input) };
}

/**
 * Format, minify and validity checks for a body textarea. A body shown pretty-printed but not edited
 * is still sent exactly as received; `value()` gives what to send.
 */
function editorTools(input, typeOf, auto = true, received = input.value) {
  let original = received;
  let untouched = false;
  const note = el('span', { className: 'fhint' });
  const check = () => {
    const text = input.value;
    const type = typeOf();
    note.className = 'fhint';
    note.textContent = '';
    const fail = (message) => { note.textContent = message; note.classList.add('bad'); };
    if (!text.trim()) return;
    if (/json/.test(type) || /^\s*[[{]/.test(text)) {
      try { JSON.parse(text); note.textContent = 'Valid JSON'; } catch (e) { fail(`Invalid JSON: ${e.message}`); }
    } else if (/xml|svg/.test(type) || /^\s*<\?xml/.test(text)) {
      note.textContent = new DOMParser().parseFromString(text, 'application/xml').querySelector('parsererror') ? '' : 'Valid XML';
      if (!note.textContent) fail('Invalid XML');
    }
  };
  const set = (text, keep) => {
    input.value = text;
    input.dispatchEvent(new Event('input'));
    untouched = keep;
    check();
  };
  const reset = (raw = input.value) => {
    original = raw;
    const pretty = input.disabled ? null : formatText(input.value, typeOf());
    if (pretty !== null) set(pretty, true);
    else { untouched = false; check(); }
  };
  input.addEventListener('input', () => { untouched = false; check(); });
  const node = el('div', { className: 'editor-tools' },
    button('Format', () => {
      const text = formatText(input.value, typeOf());
      if (text === null) return notify('Nothing to format');
      set(text, false);
    }, { title: 'Pretty-print JSON, XML or HTML' }),
    button('Minify', () => {
      try { set(toJson(parseJson(input.value)), false); } catch { notify('Only valid JSON can be minified'); }
    }, { title: 'Remove whitespace from JSON' }),
    note);
  if (auto) reset(received); else check();
  const value = () => {
    if (untouched || input.value === original.replace(/\r\n?/g, '\n')) return original;
    return original.includes('\r\n') ? input.value.replace(/\n/g, '\r\n') : input.value;
  };
  return { node, reset, value };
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
  const tools = editorTools(fields.body.input, () => contentType(parseHeaders(fields.headers.input.value)), true, paused.body ?? '');
  const resume = (edit) => invoke('resume', { id, edit }).then(refresh);
  return el('div', { className: 'breakpoint' },
    el('h3', { className: 'orange', textContent: `Paused on ${paused.phase}` }),
    ...Object.entries(fields).flatMap(([k, f]) => (k === 'body' ? [f.node, tools.node] : [f.node])),
    el('div', { className: 'actions' },
      button('Continue', () => {
        const edit = Object.fromEntries(Object.entries(fields).map(([k, f]) => [k, f.input.value]));
        edit.headers = parseHeaders(edit.headers);
        edit.body = tools.value();
        if (paused.body === null) edit.body = null;
        if (!request) edit.status = Number(edit.status);
        return resume(edit);
      }, { className: 'primary' }),
      button('Abort', () => resume({ abort: true }))),
  );
}

$('sheet').onclose = () => $('sheet').classList.remove('wide');

function sheet(title, ...content) {
  $('sheet').replaceChildren(
    el('div', { className: 'sheet-head' }, el('strong', { textContent: title }), button('Done', () => $('sheet').close())),
    el('div', { className: 'sheet-body' }, ...content),
  );
  if (!$('sheet').open) $('sheet').showModal();
}

/** Pretty-prints a body for the editor by its content type; null when it is not recognised. */
function formatText(text, type) {
  if (/json/.test(type) || /^\s*[[{]/.test(text)) {
    try {
      return toJson(parseJson(text), 2);
    } catch {
      return null;
    }
  }
  return /xml|html|svg/.test(type) || /^\s*<[?!a-z]/i.test(text) ? formatMarkup(text) : null;
}

function responseView(f) {
  if (!f) return placeholder('Send the request to see the response');
  if (f.state === 'error') return el('div', { className: 'error', textContent: f.error ?? 'Request failed' });
  if (!f.status) return placeholder('Waiting…');
  return el('div', {},
    el('div', { className: 'summary' }, badge(f.status, statusColor(f.status)),
      el('span', { className: 'dim', textContent: [duration(f.duration), size(f.size)].filter(Boolean).join(' · ') })),
    f.time && f.duration != null ? el('details', {}, el('summary', { textContent: `Timing (${duration(f.duration)})` }), pairs([
      ['Started', fmtTime(f.time)], ['Finished', fmtTime(f.time + f.duration)], ['Total', `${f.duration} ms`],
    ])) : null,
    el('details', {}, el('summary', { textContent: `Headers (${f.resHeaders.length})` }), pairs(f.resHeaders)),
    f.resPreview ? previewView(f.resPreview) : bodyView(f.resBody, f.resHeaders, f.resTruncated, f.resBytes));
}

function composer({ method = 'GET', url = '', headers = [], body = '', response = null, from = null } = {}) {
  const m = field('Method', method);
  const u = field('URL', url);
  // A binary body cannot be edited: the original bytes and encoding are sent again.
  const binary = body === null;
  const h = field('Headers', headerText(binary ? headers : decodedHeaders(headers)), 6);
  const b = field(binary ? 'Body (binary, sent unchanged)' : 'Body', body ?? '', 10);
  b.input.disabled = binary;
  const out = el('div', { className: 'composer-out' }, responseView(response));
  const tools = editorTools(b.input, () => contentType(parseHeaders(h.input.value)), true, body ?? '');
  $('sheet').classList.add('wide');
  sheet('Compose request', el('div', { className: 'composer' },
    el('div', { className: 'composer-in' }, m.node, u.node, h.node, b.node, tools.node,
      el('div', { className: 'row' }, button('Send', async () => {
        out.replaceChildren(responseView({ state: 'pending' }));
        const id = await invoke('send', {
          method: m.input.value, url: u.input.value, headers: parseHeaders(h.input.value), body: binary ? null : tools.value(), from,
        });
        await refresh();
        if (id) {
          picked = new Set([id]);
          selected = id;
          paint();
        }
        if (!id) return out.replaceChildren(placeholder('Sent. This request is not recorded.'));
        for (let i = 0; i < 100 && $('sheet').open; i++) {
          const f = await invoke('detail', { id });
          if (f && (f.state === 'done' || f.state === 'error')) return out.replaceChildren(responseView(f));
          if (f?.state === 'paused') out.replaceChildren(placeholder('Paused at a breakpoint. Resume it in the list.'));
          await new Promise((r) => setTimeout(r, 300));
        }
      }, { className: 'primary' }))),
    el('div', { className: 'composer-res' }, el('h3', { textContent: 'Response' }), out)));
}

/* Rules: one category at a time */

const urlPattern = (url) => {
  const u = URL.parse(url);
  return u ? `${u.origin}${u.pathname}*` : url;
};

async function addRule(key, item) {
  const rules = await invoke('get_rules');
  await invoke('set_rules', { rules: { ...rules, [key]: [...rules[key], item] } });
}

const PATTERN = ['pattern', 'URL pattern', 'https://api.example.com/v1/*'];
const CATEGORIES = [
  {
    id: 'highlight', title: 'Highlight', local: true,
    help: 'Colour every request whose URL matches a pattern, such as api/*/orders. Applies to past and new requests.',
  },
  {
    id: 'ssl', title: 'SSL Proxying', key: 'sslHosts', plain: true,
    help: 'Hosts whose HTTPS traffic is decrypted. All other HTTPS traffic is tunnelled untouched.',
    fields: [['value', 'Host', '*.example.com']],
  },
  {
    editor: true, delay: true, id: 'mocks', title: 'Mock Responses', key: 'mocks',
    help: 'Answer matching requests with a fixed response. The server is never contacted.',
    fields: [PATTERN, ['status', 'Status', '200', { number: true, value: 200 }],
      ['headers', 'Headers', 'content-type: application/json', { area: 3, optional: true, value: 'content-type: application/json' }],
      ['body', 'Body', '{ "ok": true }', { area: 6, optional: true }]],
    describe: (r) => `${r.pattern} → ${r.status}`,
  },
  {
    editor: true, delay: true, id: 'mapLocal', title: 'Map Local', key: 'mapLocal',
    help: 'Answer matching requests with a file from this Mac.',
    fields: [PATTERN, ['file', 'File', '/Users/me/mock.json']],
    describe: (r) => `${r.pattern} → ${r.message ? 'custom response' : r.dir ? `folder ${r.file}` : r.file}`,
  },
  {
    editor: true, id: 'mapRemote', title: 'Map Remote', key: 'mapRemote',
    help: 'Send matching requests to another server. A target without a path keeps the original path.',
    fields: [PATTERN, ['target', 'Target URL', 'http://localhost:3000']],
    describe: (r) => `${r.pattern} → ${r.target}`,
  },
  {
    editor: true, id: 'breakpoints', title: 'Breakpoints', key: 'breakpoints',
    help: 'Pause matching requests or responses so you can edit them.',
    fields: [PATTERN], flags: ['request', 'response'],
    describe: (r) => `${r.pattern}  (${[r.request && 'request', r.response && 'response'].filter(Boolean).join(' + ') || 'off'})`,
  },
  {
    id: 'scripts', title: 'Scripts', key: 'scripts',
    help: 'JavaScript that can change matching requests and responses. Define onRequest(request) and/or onResponse(response, request).',
    fields: [PATTERN, ['code', 'Code', '', { area: 8, value: 'function onRequest(request) {\n  return request;\n}\n' }]],
    describe: (r) => `${r.pattern}  (${r.code.split('\n').length} lines)`,
  },
  {
    id: 'block', title: 'Block List', key: 'block', plain: true,
    help: 'Matching requests are answered with 403 and never reach the server.',
    fields: [['value', 'URL pattern', 'https://ads.example.com/*']],
  },
  {
    id: 'allow', title: 'Allow List', key: 'allow', plain: true,
    help: 'When this list is not empty, only matching requests are recorded. Rules still apply to the others, except breakpoints.',
    fields: [['value', 'URL pattern', 'https://api.example.com/*']],
  },
  {
    id: 'throttles', title: 'Network Conditions', key: 'throttles',
    help: 'Slow down matching requests. Set speed to 0 to add latency only.',
    fields: [PATTERN, ['latency_ms', 'Latency (ms)', '500', { number: true, value: 0 }],
      ['kbps', 'Download speed (kbit/s)', '256', { number: true, value: 0 }]],
    describe: (r) => `${r.pattern}  ${r.latency_ms} ms, ${r.kbps ? `${r.kbps} kbit/s` : 'full speed'}`,
  },
  {
    id: 'dns', title: 'DNS Overrides', key: 'dns',
    help: 'Connect a host to a different IP address, slow its lookup, or make it fail. Failures show as a proxy error. A delay applies to new connections, and WebSockets ignore the address and delay.',
    fields: [['host', 'Host', 'api.example.com'], ['address', 'IP address (blank keeps the real one)', '127.0.0.1', { optional: true }],
      ['delay_ms', 'Delay (ms)', '0', { number: true, optional: true, value: 0 }]],
    flags: [['fail', 'Fail the lookup', false]],
    describe: (r) => `${r.host}${r.fail ? ' fails' : r.address ? ` → ${r.address}` : ''}${r.delay_ms ? `  ${r.delay_ms} ms` : ''}`,
  },
  {
    id: 'reverse', title: 'Reverse Proxy', key: 'reverse',
    help: 'Listen on a local port and forward everything to a server, recording it.',
    fields: [['port', 'Local port', '8081', { number: true }], ['target', 'Target URL', 'https://api.example.com']],
    describe: (r) => `localhost:${r.port} → ${r.target}`,
  },
  { id: 'proxy', title: 'Proxies', help: 'Send ProxyDude’s own traffic through another proxy, or let SOCKS5 clients connect.' },
];

let ruleCategory = 'ssl';

function ruleForm(category, save) {
  const inputs = category.fields.map(([name, label, hint, o = {}]) => {
    const input = el(o.area ? 'textarea' : 'input', {
      name, placeholder: hint, spellcheck: false, required: !o.optional, value: o.value ?? '',
      ...(o.area ? { rows: o.area } : { type: o.number ? 'number' : 'text' }),
    });
    return { name, o, input, node: el('label', { className: 'field' }, label, input) };
  });
  const bodyIn = inputs.find((i) => i.name === 'body');
  const headersIn = inputs.find((i) => i.name === 'headers');
  const tools = bodyIn ? editorTools(bodyIn.input, () => contentType(parseHeaders(headersIn?.input.value ?? '')), false) : null;
  if (tools) bodyIn.node.append(tools.node);
  // A flag is its name, ticked by default, or [name, label, ticked].
  const flags = (category.flags ?? []).map((flag) => {
    const [name, label = name, checked = true] = [flag].flat();
    return { name, label, input: el('input', { type: 'checkbox', checked }) };
  });
  const form = el('form', { className: 'card' }, ...inputs.map((i) => i.node),
    ...flags.map((f) => el('label', { className: 'flag' }, f.input, f.label)),
    el('button', { className: 'primary', textContent: 'Add rule' }));
  form.tools = tools;
  form.onsubmit = (event) => {
    event.preventDefault();
    const item = Object.fromEntries([
      ...inputs.map(({ name, o, input }) => [name,
        o.number ? Number(input.value) : name === 'headers' ? parseHeaders(input.value) : name === 'body' ? tools.value() : input.value.trim()]),
      ...flags.map((f) => [f.name, f.input.checked]),
    ]);
    save(category.plain ? item.value : item);
  };
  return form;
}

/** A textarea with line numbers. */
function codeEditor(input) {
  const gutter = el('pre', { className: 'gutter', ariaHidden: 'true' });
  const number = () => { gutter.textContent = Array.from({ length: input.value.split('\n').length }, (_, i) => i + 1).join('\n'); };
  input.classList.add('codearea');
  input.wrap = 'off';
  input.addEventListener('input', number);
  input.addEventListener('scroll', () => { gutter.scrollTop = input.scrollTop; });
  number();
  return el('div', { className: 'code' }, gutter, input);
}

const METHODS = ['', 'GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS'];
const DELAYS = [[0, 'No delay'], [250, '0.25 s'], [500, '0.5 s'], [1000, '1 s'], [2000, '2 s'], [3000, '3 s'], [5000, '5 s'], [10000, '10 s']];

/** The rule editor for mocks, Map Local, Map Remote and breakpoints: what it matches, then what it does. */
function ruleEditor(category, rules, index, save) {
  const kind = category.id;
  const old = index == null ? {} : rules[category.key][index];
  const choose = (options, value, labelOf = (o) => o || 'Any method') => {
    const node = el('select', {}, ...options.map((o) => el('option', { value: Array.isArray(o) ? o[0] : o, textContent: Array.isArray(o) ? o[1] : labelOf(o) })));
    node.value = String(value);
    return node;
  };
  const name = field('Name', old.name ?? '');
  const url = field('URL', old.pattern ?? '');
  url.input.placeholder = 'https://api.example.com/v1/users';
  const method = choose(METHODS, old.method ?? '');
  const mode = choose([['wildcard', 'Use wildcard'], ['regex', 'Use regex']], old.regex ? 'regex' : 'wildcard');
  const subpaths = el('input', { type: 'checkbox', checked: !!old.subpaths });
  const error = el('div', { className: 'error' });
  const hint = el('span', { className: 'dim', textContent: 'Wildcard: * matches any characters.' });
  mode.onchange = () => { hint.textContent = mode.value === 'regex' ? 'Regular expression, case-insensitive, matched against the full URL.' : 'Wildcard: * matches any characters.'; };
  const trial = el('div', { className: 'trial', hidden: true });
  const sample = el('input', { type: 'text', placeholder: 'Paste a URL to try', spellcheck: false });
  const verdict = el('span', { className: 'verdict' });
  const sampleMethod = choose(METHODS.slice(1), 'GET');
  const check = run(async () => {
    try {
      const { hit, reason } = await invoke('test_rule', { pattern: url.input.value, regex: mode.value === 'regex', subpaths: subpaths.checked, method: method.value, sampleMethod: sampleMethod.value, sampleUrl: sample.value });
      verdict.textContent = hit ? '✓ Matches' : `✗ ${reason}`;
      verdict.className = `verdict ${hit ? 'yes' : 'no'}`;
    } catch (e) {
      verdict.textContent = String(e.message ?? e);
      verdict.className = 'verdict no';
    }
  });
  sample.oninput = check;
  sampleMethod.onchange = check;
  trial.append(sampleMethod, sample, verdict);
  const delay = category.delay ? choose(DELAYS.some(([ms]) => ms === (old.delay_ms ?? 0)) ? DELAYS : [...DELAYS, [old.delay_ms, `${old.delay_ms} ms`]], old.delay_ms ?? 0) : null;

  const match = el('div', { className: 'card' }, name.node, url.node,
    el('div', { className: 'row wrap' }, method, mode, hint,
      button('Test your rule', () => { trial.hidden = !trial.hidden; if (!trial.hidden) { sample.value ||= /[*]/.test(url.input.value) || mode.value === 'regex' ? '' : url.input.value; sample.focus(); check(); } }, { className: 'linkish' })),
    trial,
    el('label', { className: 'check' }, subpaths, ' Include all subpaths of this URL'),
    ...(delay ? [el('div', { className: 'adv' }, el('strong', { textContent: 'Advanced' }),
      el('label', { className: 'row' }, 'Delay response ', delay))] : []));

  let collect;
  let target;
  if (kind === 'mapLocal') {
    let tab = old.dir ? 'dir' : 'file';
    let file = old.dir ? '' : old.file ?? '';
    let folder = old.dir ? old.file ?? '' : '';
    const message = el('textarea', { value: old.message ?? '', spellcheck: false, placeholder: 'HTTP/1.1 200 OK\ncontent-type: application/json\n\n{ "ok": true }' });
    const tools = editorTools(message, () => (/^\s*HTTP\//.test(message.value) ? contentType(parseHeaders((message.value.split(/\r?\n\r?\n/)[0] ?? '').split(/\r?\n/).slice(1).join('\n'))) : ''), false, old.message ?? '');
    const filePath = el('div', { className: 'dim path' });
    const folderPath = el('div', { className: 'dim path' });
    const showPaths = () => {
      filePath.textContent = file ? `File: ${file}` : 'No file selected. The response below is used.';
      folderPath.textContent = folder ? `Folder: ${folder}` : 'No folder selected.';
    };
    const body = el('div', {});
    const draw = () => {
      showPaths();
      body.replaceChildren(...(tab === 'file'
        ? [filePath, el('div', { className: 'dim', textContent: 'Response (HTTP message or just a body). Leave empty to send the file.' }), codeEditor(message), tools.node,
          el('div', { className: 'row' }, button('Select local file…', async () => { const p = await invoke('pick_path', { folder: false }); if (p) { file = p; message.value = ''; message.dispatchEvent(new Event('input')); draw(); } }),
            file ? button('Clear file', () => { file = ''; draw(); }) : null)]
        : [folderPath, el('p', { className: 'help', textContent: 'The part of the request path after the URL above is looked up in this folder. The folder root answers with index.html. Nothing outside the folder is ever served.' }),
          button('Select folder…', async () => { const p = await invoke('pick_path', { folder: true }); if (p) { folder = p; draw(); } })]));
      tabs.querySelectorAll('button').forEach((b) => b.classList.toggle('active', b.id === `tab-${tab}`));
    };
    const tabs = el('div', { className: 'seg' },
      button('Local file', () => { tab = 'file'; draw(); }, { id: 'tab-file' }),
      button('Local folder', () => { tab = 'dir'; draw(); }, { id: 'tab-dir' }));
    target = el('div', { className: 'card' }, tabs, body);
    draw();
    collect = () => {
      if (tab === 'file' && !file && !message.value.trim()) throw new Error('Select a file or write a response.');
      if (tab === 'dir' && !folder) throw new Error('Select a folder.');
      return tab === 'dir' ? { file: folder, dir: true, message: '' } : { file, dir: false, message: tools.value() };
    };
  } else if (kind === 'mocks') {
    const status = field('Status', old.status ?? 200);
    const headers = field('Headers', headerText(old.headers ?? [['content-type', 'application/json']]), 4);
    const text = el('textarea', { value: old.body ?? '', spellcheck: false });
    const tools = editorTools(text, () => contentType(parseHeaders(headers.input.value)), index != null, old.body ?? '');
    target = el('div', { className: 'card' }, status.node, headers.node, el('div', { className: 'field' }, 'Body', codeEditor(text)), tools.node);
    collect = () => ({ status: Number(status.input.value), headers: parseHeaders(headers.input.value), body: tools.value() });
  } else if (kind === 'mapRemote') {
    const to = field('Target URL', old.target ?? '');
    to.input.placeholder = 'http://localhost:3000';
    target = el('div', { className: 'card' }, to.node, el('p', { className: 'help', textContent: 'A target without a path keeps the original path.' }));
    collect = () => ({ target: to.input.value.trim() });
  } else {
    const req = el('input', { type: 'checkbox', checked: old.request ?? true });
    const res = el('input', { type: 'checkbox', checked: old.response ?? true });
    target = el('div', { className: 'card' }, el('label', { className: 'check' }, req, ' Pause the request before it is sent'),
      el('label', { className: 'check' }, res, ' Pause the response before it reaches the client'));
    collect = () => ({ request: req.checked, response: res.checked });
  }

  const commit = async () => {
    error.textContent = '';
    try {
      if (!url.input.value.trim()) throw new Error('Enter a URL.');
      const item = {
        ...old, enabled: old.enabled ?? true, name: name.input.value.trim(), pattern: url.input.value.trim(),
        method: method.value, regex: mode.value === 'regex', subpaths: subpaths.checked,
        ...(delay ? { delay_ms: Number(delay.value) } : {}), ...collect(),
      };
      const list = rules[category.key];
      await save({ [category.key]: index == null ? [...list, item] : list.map((x, i) => (i === index ? item : x)) });
    } catch (e) {
      error.textContent = e.message ?? String(e);
    }
  };
  const root = el('div', { className: 'ruleeditor' },
    el('h3', { textContent: 'Matching rule' }), match,
    el('h3', { textContent: kind === 'mapLocal' ? 'Map to' : kind === 'mocks' ? 'Respond with' : kind === 'mapRemote' ? 'Send to' : 'Pause' }), target, error,
    el('div', { className: 'actions' }, button('Cancel', () => rulesView(category.id)), button('Save  ⌘S', commit, { className: 'primary' })));
  root.addEventListener('keydown', (e) => { if (e.metaKey && e.key.toLowerCase() === 's') { e.preventDefault(); commit(); } });
  if (editorHost?.isConnected) {
    editorHost.replaceChildren(el('h3', { className: 'ed-title', textContent: `${index == null ? 'New' : 'Edit'} ${category.title.replace(/s$/, '').toLowerCase()}` }), root);
    document.querySelectorAll('.rule.current').forEach((n) => n.classList.remove('current'));
    if (index != null) document.querySelectorAll('.rule')[index]?.classList.add('current');
    name.input.focus();
    return;
  }
  $('sheet').classList.add('wide');
  sheet(`${index == null ? 'New' : 'Edit'} ${category.title.replace(/s$/, '').toLowerCase()}`, root);
}
let editorHost = null;

const FEATURES = new Set(['ssl', 'mocks', 'mapLocal', 'mapRemote', 'breakpoints', 'scripts', 'block', 'allow', 'throttles', 'dns']);
let featureRules = null; // the rules object of the open Rules sheet
const featureOn = (id) => !(featureRules?.off ?? []).includes(id);
let featureSave = null;
function highlightSwitch() {
  const input = el('input', { type: 'checkbox', checked: highlightsOn, role: 'switch', ariaLabel: 'Turn highlights on or off' });
  input.onchange = run(() => {
    highlightsOn = input.checked;
    localStorage.setItem('highlightsOn', highlightsOn ? '1' : '0');
    paint();
    return rulesView('highlight');
  });
  return el('label', { className: 'switch feature-switch', title: 'Turn all highlights on or off' }, el('span', { textContent: highlightsOn ? 'On' : 'Off' }), input);
}

function featureSwitch(id) {
  const input = el('input', { type: 'checkbox', checked: featureOn(id), role: 'switch', ariaLabel: `Turn ${id} on or off` });
  input.onchange = run(() => featureSave({ off: input.checked ? featureRules.off.filter((f) => f !== id) : [...new Set([...featureRules.off, id])] }));
  return el('label', { className: 'switch feature-switch', title: 'Turn this whole feature on or off' }, el('span', { textContent: featureOn(id) ? 'On' : 'Off' }), input);
}

async function rulesView(open = ruleCategory) {
  ruleCategory = open;
  const rules = await invoke('get_rules');
  const error = el('div', { className: 'error' });
  const save = async (changes) => {
    try {
      await invoke('set_rules', { rules: { ...rules, ...changes } });
      await rulesView();
    } catch (err) {
      error.textContent = err.message ?? err; // the footer is behind the sheet
    }
  };
  const count = (c) => (c.local ? highlights.length : c.key ? rules[c.key].length : (rules.upstream ? 1 : 0) + (rules.socksPort ? 1 : 0));
  const category = CATEGORIES.find((c) => c.id === open);
  featureRules = rules;
  featureSave = save;

  const nav = el('nav', { className: 'rules-nav', 'aria-label': 'Rule types' }, ...CATEGORIES.map((c) =>
    button('', () => rulesView(c.id), { className: `rules-tab${c.id === open ? ' active' : ''}` })));
  nav.querySelectorAll('button').forEach((b, i) => {
    const n = count(CATEGORIES[i]);
    b.append(el('span', { textContent: CATEGORIES[i].title }));
    if (FEATURES.has(CATEGORIES[i].id) && !featureOn(CATEGORIES[i].id)) { b.append(el('small', { className: 'offtag', textContent: 'off' })); b.classList.add('muted'); }
    else if (n) b.append(el('small', { textContent: n }));
  });

  let body;
  if (category.local) {
    body = [
      highlights.length
        ? el('div', { className: 'rule-list' }, ...highlights.map((r, index) =>
          el('div', { className: 'rule' }, el('span', { className: `swatch ${r.color} on`, style: 'pointer-events:none' }),
            el('span', { textContent: `${r.pattern}${r.regex ? '  (regex)' : ''}` }),
            button('Remove', () => {
              highlights.splice(index, 1);
              saveHighlights();
              rulesView();
            }))))
        : el('p', { className: 'none', textContent: 'No highlights yet.' }),
      el('h3', { textContent: 'Add a highlight' }),
      highlightForm('', () => rulesView()),
    ];
  } else if (category.key) {
    const list = rules[category.key];
    const label = (r) => (typeof r === 'string' ? r : `${r.name ? `${r.name}: ` : ''}${category.describe(r)}`);
    const switchable = ['sslHosts', 'mocks', 'mapLocal', 'mapRemote', 'breakpoints'].includes(category.key);
    const isOn = (r) => (category.key === 'sslHosts' ? !rules.sslDisabled.includes(r) : r.enabled !== false);
    const flip = (r, index, on) => (category.key === 'sslHosts'
      ? save({ sslDisabled: on ? rules.sslDisabled.filter((h) => h !== r) : [...new Set([...rules.sslDisabled, r])] })
      : save({ [category.key]: list.map((x, i) => (i === index ? { ...x, enabled: on } : x)) }));
    const drop = (r, index) => save({
      [category.key]: list.filter((_, i) => i !== index),
      ...(category.key === 'sslHosts' ? { sslDisabled: rules.sslDisabled.filter((h) => h !== r) } : {}),
    });
    const rows = list.map((rule, index) => {
      const on = !switchable || isOn(rule);
      const sw = switchable ? el('label', { className: 'switch small', title: on ? 'Turn off' : 'Turn on' },
        el('input', { type: 'checkbox', checked: on, role: 'switch', ariaLabel: `${on ? 'Turn off' : 'Turn on'} ${label(rule)}`, onchange: run((e) => flip(rule, index, e.target.checked)) })) : null;
      const node = el('div', { className: `rule${on ? '' : ' off'}` }, ...(sw ? [sw] : []),
        rule.method ? el('span', { className: 'rmethod', textContent: rule.method }) : null,
        el('span', { className: 'rtext', textContent: label(rule) }),
        ...(category.editor ? [button('Edit', () => ruleEditor(category, rules, index, save))] : []),
        button('Remove', () => drop(rule, index)));
      node.dataset.text = label(rule).toLowerCase();
      if (category.editor) node.ondblclick = () => ruleEditor(category, rules, index, save);
      return node;
    });
    const none = el('p', { className: 'none', textContent: 'No rules match.', hidden: true });
    const search = el('input', { type: 'search', className: 'rule-search', placeholder: `Search ${category.title.toLowerCase()}`, ariaLabel: 'Search rules', spellcheck: false });
    search.oninput = () => {
      const q = search.value.trim().toLowerCase();
      let shown = 0;
      for (const row of rows) {
        const hit = row.dataset.text.includes(q);
        row.hidden = !hit;
        shown += hit;
      }
      none.hidden = shown > 0;
    };
    body = [
      list.length
        ? el('div', {}, el('div', { className: 'rule-bar' }, search,
          ...(category.editor ? [button('Add rule…', () => ruleEditor(category, rules, null, save), { className: 'primary' })] : [])),
        el('div', { className: 'rule-list' }, ...rows), none)
        : el('p', { className: 'none', textContent: 'No rules yet.' }),
      ...(category.editor
        ? (list.length ? [] : [button('Add rule…', () => ruleEditor(category, rules, null, save), { className: 'primary' })])
        : [el('h3', { textContent: 'Add a rule' }),
          ruleForm(category, (item) => save({ [category.key]: [...list, item] }))]),
    ];
  } else {
    const upstream = el('input', { value: rules.upstream, placeholder: 'http://host:port or socks5://host:port', spellcheck: false });
    const socks = el('input', { type: 'number', min: 0, max: 65535, value: rules.socksPort });
    body = [el('div', { className: 'card' },
      el('label', { className: 'field' }, 'Upstream proxy (empty for a direct connection)', upstream),
      el('label', { className: 'field' }, 'Local SOCKS5 server port (0 is off)', socks),
      button('Apply', () => save({ upstream: upstream.value.trim(), socksPort: Number(socks.value) }), { className: 'primary' }))];
  }

  editorHost = null;
  if (category.editor) {
    editorHost = el('div', { className: 'split-editor' }, el('p', { className: 'none', textContent: 'Pick a rule to edit it here, or add a new one.' }));
    body = [el('div', { className: 'split' }, el('div', { className: 'split-list' }, ...body), editorHost)];
  }
  $('sheet').classList.add('wide');
  sheet('Rules', el('div', { className: 'rules' }, nav,
    el('div', { className: 'rules-pane' },
      el('div', { className: 'pane-head' }, el('h2', { textContent: category.title }),
        category.key && !category.local && FEATURES.has(category.id) ? featureSwitch(category.id) : category.local ? highlightSwitch() : null),
      el('p', { className: 'help', textContent: category.help }), error,
      el('div', { className: `feature${category.key && !featureOn(category.id) ? ' off' : ''}` }, ...body))));
}

/* Context menu */

const COLORS = ['red', 'orange', 'yellow', 'green', 'blue', 'purple'];
let menu = null;

let subMenu = null;

function closeMenu() {
  menu?.remove();
  subMenu?.remove();
  menu = subMenu = null;
}

function commentSheet(f, ids = [f.id]) {
  const c = field('Comment', f.comment ?? '', 4);
  sheet('Comment', c.node, button('Save', async () => {
    for (const id of ids) await invoke('set_comment', { id, comment: c.input.value });
    $('sheet').close();
    await refresh();
    render();
  }, { className: 'primary' }));
}

function copy(text, what) {
  navigator.clipboard.writeText(text);
  notify(`Copied ${what}`);
}

async function mockSheet(f) {
  const kept = (f.resHeaders ?? []).filter(([k]) => !/^(content-length|content-encoding|transfer-encoding|connection|date|server)$/i.test(k));
  const mock = {
    fields: [PATTERN, ['status', 'Status', '200', { number: true }], ['headers', 'Headers', '', { area: 4, optional: true }],
      ['body', 'Body', '', { area: 10, optional: true }]],
  };
  const form = ruleForm(mock, async (item) => {
    await addRule('mocks', item);
    $('sheet').close();
    notify(`Mocking ${item.pattern}`);
  });
  const values = { pattern: urlPattern(f.url), status: f.status ?? 200, headers: headerText(kept), body: f.resBody ?? '' };
  for (const input of form.querySelectorAll('input[name], textarea[name]')) input.value = values[input.name];
  form.tools?.reset(values.body);
  form.lastChild.textContent = 'Mock this endpoint';
  sheet('Mock this endpoint',
    el('p', { className: 'help', textContent: 'Requests matching the pattern get this response instead of the real one. Edit anything below.' }),
    f.resBody === null ? el('div', { className: 'error', textContent: 'The original body is binary, so it starts empty.' }) : null,
    form);
}

function remoteSheet(f) {
  const u = URL.parse(f.url);
  const form = ruleForm({ fields: [PATTERN, ['target', 'Target URL', 'http://localhost:3000']] }, async (item) => {
    await addRule('mapRemote', item);
    $('sheet').close();
    notify(`Mapping ${item.pattern}`);
  });
  const [pattern, target] = form.querySelectorAll('input');
  pattern.value = urlPattern(f.url);
  target.value = 'http://localhost:3000';
  form.lastChild.textContent = 'Map this endpoint';
  sheet('Map remote', el('p', { className: 'help', textContent: `Send requests to ${u?.host ?? 'this host'} somewhere else.` }), form);
}

/** Repeats requests and jumps to the first new one so the result is visible. */
async function repeatIds(ids) {
  let first = 0;
  for (const id of ids) {
    const sent = await invoke('repeat', { id });
    first ||= sent;
  }
  await refresh();
  if (first) {
    picked = new Set([first]);
    await select(first);
    $('flows').querySelector('.selected')?.scrollIntoView({ block: 'nearest' });
  }
  notify(ids.length > 1 ? `Repeated ${ids.length} requests` : 'Request repeated');
}

const chosen = () => sorted().filter((f) => picked.has(f.id));
const details = (ids) => Promise.all(ids.slice(0, 300).map((id) => invoke('detail', { id })));
const cellText = (c, f) => {
  const v = c.cell(f);
  return v instanceof Node ? (v.textContent || v.title || '') : String(v ?? '');
};
const named = (h, name) => h.filter(([k]) => k.toLowerCase() === name).map(([, v]) => v).join('\n');
const COPY_AS = {
  'Request Header': (d) => headerText(d.reqHeaders).trimEnd(),
  'Request Cookie': (d) => named(d.reqHeaders, 'cookie'),
  'Request Body': (d) => d.reqBody ?? '',
  'Response Header': (d) => headerText(d.resHeaders).trimEnd(),
  'Response Set-Cookie': (d) => named(d.resHeaders, 'set-cookie'),
  'Response Body': (d) => d.resBody ?? '',
};
const table = (rows, markdown) => {
  const head = active.map((c) => c.label);
  const body = rows.map((f) => active.map((c) => cellText(c, f)));
  if (markdown) {
    const line = (cells) => `| ${cells.map((x) => x.replaceAll('|', '\\|').replace(/\s+/g, ' ')).join(' | ')} |`;
    return [line(head), line(head.map(() => '---')), ...body.map(line)].join('\n');
  }
  const csv = (x) => (/[",\n]/.test(x) ? `"${x.replaceAll('"', '""')}"` : x);
  return [head, ...body].map((r) => r.map(csv).join(',')).join('\n');
};

const copyUrls = () => {
  const rows = chosen().filter((f) => f.method !== 'CONNECT');
  if (rows.length) copy(rows.map((f) => f.url).join('\n'), rows.length > 1 ? `${rows.length} URLs` : 'URL');
};
const repeatChosen = () => repeatIds(chosen().filter((f) => f.method !== 'CONNECT').map((f) => f.id));
const exportChosen = (session) => invoke('export_flows', { ids: chosen().map((f) => f.id), session });
const commentChosen = () => {
  const rows = chosen();
  if (rows.length) commentSheet(rows.length === 1 ? rows[0] : { comment: '' }, rows.map((f) => f.id));
};
const deleteChosen = async () => {
  const ids = chosen().map((f) => f.id);
  if (!ids.length) return;
  for (const id of ids) await invoke('delete_flow', { id });
  picked = new Set();
  selected = detail = null;
  inspector();
  await refresh();
};

/** Menu for one or more selected requests. `cell` is the column under the pointer. */
function multiMenu(cell, rules) {
  const rows = chosen();
  const n = rows.length;
  const reqs = rows.filter((f) => f.method !== 'CONNECT');
  const one = n === 1;
  const noun = one ? 'Request' : `${n} Requests`;
  const hosts = new Set(rows.map((f) => parseUrl(f.url).hostname));
  const ssl = rules.sslHosts.filter((h) => hosts.has(h));
  const copyAs = (name) => [name, async () => copy((await details(rows.map((f) => f.id))).map(COPY_AS[name]).join('\n\n'), name.toLowerCase()), {}];
  const tool = (label, action, disabled) => [label, action, { disabled }];
  const f = rows[0];
  return [
    [one ? 'Copy URL' : `Copy ${n} URLs`, copyUrls, { icon: 'copy', shortcut: '⌘C', disabled: !reqs.length }],
    ['Copy cURL', async () => copy(GENERATORS.cURL(await invoke('detail', { id: f.id })), 'cURL command'), { shortcut: '⇧⌘C', disabled: !one || f.method === 'CONNECT' }],
    ['Copy Cell Value', () => copy(rows.map((r) => cellText(cell, r)).join('\n'), 'value'), { disabled: !cell }],
    ['Copy as', null, { submenu: [
      copyAs('Request Header'), copyAs('Request Cookie'), copyAs('Request Body'), '---',
      copyAs('Response Header'), copyAs('Response Set-Cookie'), copyAs('Response Body'), '---',
      ['Markdown Table', () => copy(table(rows, true), 'Markdown table'), {}],
      ['CSV', () => copy(table(rows, false), 'CSV'), {}]] }],
    '---',
    [one ? 'Repeat' : `Repeat ${n} selected Requests`, repeatChosen, { icon: 'repeat-2', shortcut: '⌘↩', disabled: !reqs.length }],
    ['Edit and Repeat…', () => composer({ method: f.method, url: f.url, headers: detail?.reqHeaders ?? [], body: detail?.reqBody, response: detail, from: f.id }), { shortcut: '⌥⌘↩', disabled: !one || f.method === 'CONNECT' || detail?.id !== f.id }],
    '---',
    [rows.every((r) => pinned.has(r.id)) ? 'Unpin' : 'Pin', () => {
      const unpin = rows.every((r) => pinned.has(r.id));
      for (const r of rows) unpin ? pinned.delete(r.id) : pinned.add(r.id);
      render();
    }, { icon: 'pin' }],
    [`Save ${noun}…`, () => exportChosen(true), { shortcut: '⇧⌘S' }],
    ['Add to Favorites', null, { icon: 'star', submenu: [
      ...(hosts.size === 1 ? [[isFav('host', [...hosts][0]) ? 'Remove Domain from Favorites' : `Pin Domain ${[...hosts][0]}`, () => toggleFav('host', [...hosts][0]), {}]] : []),
      ...(one && f.method !== 'CONNECT' ? [[isFav('req', reqKey(f)) ? 'Remove Request from Favorites' : 'Pin This Request', () => toggleFav('req', reqKey(f)), {}]] : []),
      [`Save ${noun} to Favorites…`, () => saveFavoriteSheet(rows.map((r) => r.id)), {}]] }],
    '---',
    ['Tools', null, { icon: 'settings', submenu: [
      tool('Mock This Endpoint…', () => mockSheet(f), !one || f.method === 'CONNECT'),
      tool('Map Remote…', () => remoteSheet(f), !one || f.method === 'CONNECT'),
      tool('Set Breakpoint', async () => {
        for (const r of reqs) await addRule('breakpoints', { pattern: urlPattern(r.url), request: true, response: true });
        notify('Breakpoints set');
      }, !reqs.length),
      tool('Block This URL', async () => {
        for (const r of reqs) await addRule('block', urlPattern(r.url));
        notify('Blocking');
      }, !reqs.length),
      tool('Highlight All Matching…', () => highlightSheet(f), !one || f.method === 'CONNECT'),
      tool(n === 2 ? 'Diff the 2 Requests' : 'Diff (select 2 requests)', () => diffView(rows[0].id, rows[1].id), n !== 2)] }],
    '---',
    ['Add Comment…', commentChosen, { icon: 'message-square-text', shortcut: '⌘L' }],
    ['Highlight', null, { submenu: [
      ...COLORS.map((c) => [c[0].toUpperCase() + c.slice(1), async () => {
        for (const r of rows) await invoke('set_color', { id: r.id, color: c });
        await refresh();
      }, { dot: c }]),
      '---',
      ['Remove Highlight', async () => {
        for (const r of rows) await invoke('set_color', { id: r.id, color: null });
        await refresh();
      }, {}]] }],
    '---',
    ['Export', null, { icon: 'external-link', submenu: [
      [`${noun} as HAR…`, () => exportChosen(false), {}],
      [`${noun} as ProxyDude session…`, () => exportChosen(true), {}]] }],
    '---',
    ['Disable SSL Proxying', async () => {
      await invoke('set_rules', { rules: { ...rules, sslHosts: rules.sslHosts.filter((h) => !hosts.has(h)) } });
      notify('SSL proxying disabled');
    }, { disabled: !ssl.length }],
    '---',
    ['Delete', deleteChosen, { icon: 'trash-2', shortcut: '⌫', danger: true }],
  ];
}

function menuItems(f) {
  const url = parseUrl(f.url);
  const connect = f.method === 'CONNECT';
  const visibleIds = visible().filter((x) => x.method !== 'CONNECT').map((x) => x.id);
  const marked = compare === f.id;
  const sep = '---';
  if (connect) {
    return [
      ['Enable SSL Proxying', () => enableSsl(url.hostname).then(() => notify(`SSL proxying on for ${url.hostname}`))],
      ['Block This Host', () => addRule('block', `https://${url.hostname}/*`).then(() => notify(`Blocking ${url.hostname}`))],
      ['Copy Host', () => copy(url.hostname, 'host')],
      [isFav('host', url.hostname) ? 'Remove Domain from Favorites' : 'Favorite This Domain', () => toggleFav('host', url.hostname)],
      sep,
      ['Delete', () => invoke('delete_flow', { id: f.id }).then(refresh), { danger: true }],
    ];
  }
  return [
    [isFav('req', reqKey(f)) ? 'Remove Request from Favorites' : 'Add Request to Favorites', () => toggleFav('req', reqKey(f))],
    [isFav('host', url.hostname) ? 'Remove Domain from Favorites' : 'Favorite This Domain', () => toggleFav('host', url.hostname)],
    sep,
    ['Copy URL', () => copy(f.url, 'URL')],
    ['Copy as cURL', () => copy(GENERATORS.cURL(f), 'cURL command')],
    ['Copy Request Body', () => copy(f.reqBody ?? '', 'request body'), { disabled: !f.reqBody }],
    ['Copy Response Body', () => copy(f.resBody ?? '', 'response body'), { disabled: !f.resBody }],
    sep,
    ['Repeat', () => repeatIds([f.id])],
    ['Edit & Repeat…', () => composer({ method: f.method, url: f.url, headers: f.reqHeaders, body: f.reqBody, response: f, from: f.id })],
    ['Copy as Code…', () => codeView(f)],
    sep,
    ['Highlight All Matching…', () => highlightSheet(f)],
    ['Mock This Endpoint…', () => mockSheet(f)],
    ['Map Remote…', () => remoteSheet(f)],
    ['Set Breakpoint', () => addRule('breakpoints', { pattern: urlPattern(f.url), request: true, response: true })
      .then(() => notify(`Breakpoint set on ${urlPattern(f.url)}`))],
    ['Block This URL', () => addRule('block', urlPattern(f.url)).then(() => notify(`Blocking ${urlPattern(f.url)}`))],
    sep,
    ['color'],
    [f.comment ? 'Edit Comment…' : 'Add Comment…', () => commentSheet(f)],
    [marked ? 'Unmark for Diff' : (compare ? `Diff with #${compare}` : 'Mark for Diff'), () => {
      if (compare && !marked) return diffView(compare, f.id);
      compare = marked ? null : f.id;
      inspector();
    }],
    sep,
    ['Export This Request as HAR…', () => invoke('export_flows', { ids: [f.id] })],
    ['Export Visible Requests as HAR…', () => invoke('export_flows', { ids: visibleIds })],
    ['Save Response Body…', () => invoke('save_body', { id: f.id, response: true }), { disabled: !f.status }],
    sep,
    ['Delete', () => invoke('delete_flow', { id: f.id }).then(() => {
      selected = detail = null;
      inspector();
      return refresh();
    }), { danger: true }],
  ];
}

/** Label with an optional icon on the left and shortcut hint on the right. */
const content = (label, o) => [
  o.icon || o.dot ? el('i', { className: `ic${o.dot ? ` dotc ${o.dot}` : ''}`, ...(o.dot ? { textContent: '●' } : {}) }, ...(o.dot ? [] : [icon(o.icon)])) : null,
  el('span', { className: 'lb', textContent: label }),
  o.shortcut ? el('kbd', { textContent: o.shortcut }) : null,
].filter(Boolean);

function openMenu(x, y, f, items = menuItems(f)) {
  closeMenu();
  const entries = items.map((item) => {
    if (item === '---') return el('div', { className: 'menu-sep', role: 'separator' });
    if (item[0] === 'color') {
      const swatches = COLORS.map((c) => el('button', {
        type: 'button', className: `swatch ${c}${f.color === c ? ' on' : ''}`, title: `Highlight ${c}`, ariaLabel: `Highlight ${c}`,
        onclick: run(async () => {
          closeMenu();
          for (const id of f.ids ?? [f.id]) await invoke('set_color', { id, color: c });
          await refresh();
        }),
      }));
      swatches.push(el('button', {
        type: 'button', className: 'swatch none', title: 'Remove highlight', ariaLabel: 'Remove highlight', textContent: '✕',
        onclick: run(async () => {
          closeMenu();
          for (const id of f.ids ?? [f.id]) await invoke('set_color', { id, color: null });
          await refresh();
        }),
      }));
      return el('div', { className: 'menu-colors' }, el('span', { textContent: 'Highlight' }), ...swatches);
    }
    const [label, action, o = {}] = item;
    if (o.submenu) {
      const open = (event) => {
        event.stopPropagation();
        subMenu?.remove();
        subMenu = el('div', { className: 'menu sub checks', role: 'menu' }, ...o.submenu.map((sub) =>
          sub === '---' ? el('div', { className: 'menu-sep', role: 'separator' }) : el('button', {
            type: 'button', role: 'menuitemcheckbox', disabled: !!sub[2]?.disabled, className: sub[2]?.checked ? 'checked' : '',
            onclick: run(async () => {
              closeMenu();
              await sub[1]();
            }),
          }, ...content(sub[0], sub[2] ?? {}))));
        if (!o.submenu.length) subMenu.append(el('span', { className: 'placeholder', textContent: 'No headers yet' }));
        document.body.append(subMenu);
        const at = event.currentTarget.getBoundingClientRect();
        const box = subMenu.getBoundingClientRect();
        const left = at.right + box.width + 4 > window.innerWidth ? at.left - box.width - 2 : at.right + 2;
        subMenu.style.left = `${Math.max(4, left)}px`;
        subMenu.style.top = `${Math.max(4, Math.min(at.top, window.innerHeight - box.height - 4))}px`;
      };
      return el('button', { type: 'button', role: 'menuitem', className: 'has-sub', onclick: open, onmouseenter: open }, ...content(label, o));
    }
    return el('button', {
      type: 'button', role: 'menuitem', disabled: !!o.disabled,
      className: [o.danger && 'danger', o.checked && 'checked'].filter(Boolean).join(' '), onclick: run(async () => {
        closeMenu();
        await action();
      }),
    }, ...content(label, o));
  });
  menu = el('div', { className: `menu${items.some((i) => i !== '---' && i[2]?.checked !== undefined) ? ' checks' : ''}${items.some((i) => i !== '---' && i[2]?.icon) ? ' icons' : ''}`, role: 'menu' }, ...entries);
  document.body.append(menu);
  const { width, height } = menu.getBoundingClientRect();
  menu.style.left = `${Math.max(4, Math.min(x, window.innerWidth - width - 4))}px`;
  menu.style.top = `${Math.max(4, Math.min(y, window.innerHeight - height - 4))}px`;
  menu.querySelector('button:not(:disabled)')?.focus();
}

$('list').addEventListener('selectstart', (e) => e.preventDefault());
$('list').addEventListener('mousedown', (e) => {
  if (e.button === 0 && !e.target.closest('input, textarea')) e.preventDefault();
});
$('flows').addEventListener('contextmenu', run(async (event) => {
  const tr = event.target.closest('tr');
  if (!tr) return;
  event.preventDefault();
  const { clientX, clientY } = event;
  const id = Number(tr.dataset.id);
  const td = event.target.closest('td');
  const cell = active[[...tr.children].indexOf(td)];
  if (!(picked.size > 1 && picked.has(id))) {
    picked = new Set([id]);
    paint();
    await select(id);
  }
  const rules = await invoke('get_rules');
  openMenu(clientX, clientY, { ids: [...picked] }, multiMenu(cell, rules));
}));
let pointed = null;
document.addEventListener('mousedown', (event) => { if (!menu?.contains(event.target)) pointed = event.target; }, true);
// Keep the native menu where people copy text or edit fields.
// WebKit takes seconds to build that menu for a large selection, so those get a plain Copy menu.
const NATIVE_MENU_LIMIT = 50_000;
document.addEventListener('contextmenu', (event) => {
  if (!event.target.closest('input, textarea, .content, pre, dialog')) return event.preventDefault();
  if (event.target.closest('input, textarea, dialog')) return;
  const text = window.getSelection().toString();
  if (text.length <= NATIVE_MENU_LIMIT) return;
  event.preventDefault();
  openMenu(event.clientX, event.clientY, {}, [['Copy', () => copy(text, 'selection'), { icon: 'copy', shortcut: '⌘C' }]]);
});
document.addEventListener('mousedown', (event) => {
  if (menu && !menu.contains(event.target) && !subMenu?.contains(event.target)) closeMenu();
}, true);
window.addEventListener('blur', closeMenu);
window.addEventListener('resize', closeMenu);
$('list').addEventListener('scroll', closeMenu);

/* Toolbar, keyboard, splitter */

async function clear() {
  await invoke('clear');
  selected = detail = compare = null;
  source = 'all';
  inspector();
  await refresh();
}

let lanAddress = '';
let proxyInfo = { ip: '127.0.0.1', port: 0, lan: false };

let wizardTimer = null;

async function showStatus() {
  const { port, systemProxy, lan, lanRemembered } = await invoke('status');
  const next = lan ? `${lan}:${port}` : '';
  if (lanAddress && next && next !== lanAddress) notify(`Your IP address changed. Devices must now use ${next}`);
  lanAddress = next;
  $('address').querySelector('code').textContent = lan ? lanAddress : `127.0.0.1:${port}`;
  proxyInfo = { ip: lan || '127.0.0.1', port, lan: Boolean(lan) };
  return { lan, lanRemembered };
}

let checking = false;
async function checkUpdates() {
  if (checking) return;
  checking = true;
  try {
    const next = await invoke('check_update');
    if (!next) return notify(`ProxyDude is up to date (v${await invoke('app_version')})`);
    if ($('sheet').open) $('sheet').close();
    sheet(`Version ${next} is available`,
      el('p', { className: 'help', textContent: 'The update is downloaded from the project releases and verified before it is installed. ProxyDude will restart.' }),
      el('div', { className: 'row' },
        button('Install and restart', async () => { notify('Downloading update…'); await invoke('install_update'); }, { className: 'primary' }),
        button('Later', () => $('sheet').close())));
  } finally {
    checking = false;
  }
}

function confirmClear() {
  sheet('Clean all requests?',
    el('p', { className: 'help', textContent: 'This removes every captured request from the list. Saved sessions and favorites are not affected. This cannot be undone.' }),
    el('div', { className: 'row' },
      button('Clean', async () => { $('sheet').close(); await clear(); }, { className: 'danger' }),
      button('Save, then clean…', () => saveFavoriteSheet(null, clear)),
      button('Cancel', () => $('sheet').close())));
}

$('clear').onclick = run(confirmClear);
$('compose').onclick = run(() => composer());
$('address').onclick = run((e) => {
  if (menu) return closeMenu();
  const box = $('address').getBoundingClientRect();
  const line = (label, value, copyable) => el('div', { className: 'pline' }, el('span', { textContent: label }),
    el('strong', {}, el('span', { textContent: value }),
      ...(copyable ? [button('Copy', async () => { await navigator.clipboard.writeText(value); notify(`Copied ${value}`); }, { className: 'copybtn', title: `Copy ${label}` })] : [])));
  closeMenu();
  menu = el('div', { className: 'menu popover', role: 'dialog', ariaLabel: 'Proxy status' },
    line('IP', proxyInfo.ip, true),
    line('Proxy Port', String(proxyInfo.port)),
    line('Reachable from', proxyInfo.lan ? 'Wi-Fi and this Mac' : 'This Mac only'),
    el('div', { className: 'pbtns' },
      button('Connect a device…', () => { closeMenu(); wizard(); }, { className: 'primary' }),
      button('Settings…', () => { closeMenu(); settings(); })));
  menu.style.left = `${Math.max(8, box.left + box.width / 2 - 140)}px`;
  menu.style.top = `${box.bottom + 8}px`;
  document.body.append(menu);
  e?.stopPropagation?.();
});
$('filters').onclick = () => toggleBar();
$('settings').onclick = run(() => settings());
function commandPalette() {
  const actions = [
    ['Open Rules', () => rulesView()], ['Connect a device…', () => wizard()], ['Settings…', () => settings()],
    ['Export settings…', exportSettings], ['Import settings…', importSettings], ['Compose request', () => composer()], ['Show filters', () => toggleBar()], ['Clear all requests', () => confirmClear()],
    ...CATEGORIES.map((c) => [`Rules: ${c.title}`, () => rulesView(c.id)]),
    ...savedSessions.map(({ name }) => [`Open saved: ${name}`, async () => { await invoke('saved_open', { name }); await refresh(); }]),
  ];
  const input = el('input', { type: 'search', placeholder: 'Type a command', spellcheck: false, ariaLabel: 'Command' });
  const list = el('div', { className: 'palette-list' });
  let shown = [];
  let at = 0;
  const draw = () => {
    const q = input.value.trim().toLowerCase();
    shown = actions.filter(([label]) => label.toLowerCase().includes(q));
    at = Math.min(at, Math.max(shown.length - 1, 0));
    list.replaceChildren(...shown.map(([label], i) => button(label, () => go(i), { className: `source${i === at ? ' active' : ''}` })));
  };
  const go = (i) => { const action = shown[i]?.[1]; if (!action) return; $('sheet').close(); run(action)(); };
  input.oninput = () => { at = 0; draw(); };
  input.onkeydown = (e) => {
    if (e.key === 'ArrowDown') at = Math.min(at + 1, shown.length - 1);
    else if (e.key === 'ArrowUp') at = Math.max(at - 1, 0);
    else if (e.key === 'Enter') return go(at);
    else return;
    e.preventDefault();
    draw();
  };
  sheet('Command palette', input, list);
  draw();
  input.focus();
}

window.__menu = run((id) => {
  if (id === 'filters') return toggleBar();
  if ($('sheet').open) $('sheet').close();
  return { rules: () => rulesView(), connect: () => wizard(), settings: () => settings(), update: () => checkUpdates() }[id]?.();
});
$('search').oninput = run(refresh);

document.onkeydown = run(async (e) => {
  if (menu) {
    const items = [...menu.querySelectorAll('button:not(:disabled)')];
    const at = items.indexOf(document.activeElement);
    if (e.key === 'Escape') closeMenu();
    else if (e.key === 'ArrowDown') items[(at + 1) % items.length]?.focus();
    else if (e.key === 'ArrowUp') items[(at - 1 + items.length) % items.length]?.focus();
    else return;
    return e.preventDefault();
  }
  if ($('sheet').open) return;
  const typing = e.target.closest('input, textarea, select, [contenteditable], .content, pre');
  const key = e.key.toLowerCase();
  if (e.metaKey && e.altKey && e.code === 'KeyF') { e.preventDefault(); return toggleBar(); }
  if (e.key === 'Escape' && adv.open && e.target.closest('#fbar')) { e.preventDefault(); return toggleBar(false); }
  if (e.metaKey && !typing && picked.size) {
    const hit = (cond, action) => { if (!cond) return false; e.preventDefault(); action(); return true; };
    if (hit(key === 'c' && !e.shiftKey && !window.getSelection().toString(), copyUrls)) return;
    if (hit(key === 'c' && e.shiftKey && picked.size === 1 && detail, () => copy(GENERATORS.cURL(detail), 'cURL command'))) return;
    if (hit(e.key === 'Enter' && !e.altKey, repeatChosen)) return;
    if (hit(e.key === 'Enter' && e.altKey && picked.size === 1 && detail, () => composer({ method: detail.method, url: detail.url, headers: detail.reqHeaders, body: detail.reqBody, response: detail, from: detail.id }))) return;
    if (hit(key === 's' && e.shiftKey, () => exportChosen(true))) return;
    if (hit(key === 'l', commentChosen)) return;
  }
  if ((e.key === 'Backspace' || e.key === 'Delete') && !typing && !e.metaKey && picked.size) {
    e.preventDefault();
    return deleteChosen();
  }
  // Text that is not being edited has no focus, so go by where the mouse was last used.
  const area = pointed?.isConnected && (pointed.closest('.bodybox') ?? pointed.closest('.content'));
  if (e.metaKey && e.key === 'a' && !typing && area) {
    e.preventDefault();
    return window.getSelection().selectAllChildren(area);
  }
  if (e.metaKey && e.key === 'a' && !typing) {
    e.preventDefault();
    picked = new Set(visible().map((f) => f.id));
    return paint();
  }
  if (e.metaKey && e.shiftKey && key === 'p') { e.preventDefault(); return commandPalette(); }
  const command = { k: confirmClear, n: () => composer(), f: () => $('search').focus() }[e.key];
  if (e.metaKey && command) {
    e.preventDefault();
    return command();
  }
  const step = { ArrowUp: -1, ArrowDown: 1 }[e.key];
  if (!step || e.target.closest('input, textarea')) return;
  e.preventDefault();
  const rows = sorted();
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
run(loadSaved)();
const lanChoice = () => (['on', 'off'].includes(localStorage.getItem('lanChoice')) ? localStorage.getItem('lanChoice') : 'ask');
run(async () => {
  const imported = sessionStorage.getItem('imported');
  sessionStorage.removeItem('imported');
  if (imported) notify('Settings imported');
  const { lan, lanRemembered } = await showStatus();
  if (lan) return;
  const choice = lanChoice();
  if (choice === 'on') {
    await invoke('set_lan', { on: true });
    await showStatus();
    return notify('Wi-Fi access is on');
  }
  if (choice === 'off' || imported) return; // not asked again after the reload
  const remember = el('input', { type: 'checkbox' });
  const decide = (on) => async () => {
    if (remember.checked) localStorage.setItem('lanChoice', on ? 'on' : 'off');
    await invoke('set_lan', { on });
    if (on) await showStatus();
    $('sheet').close();
    if (on) wizard('ios');
  };
  sheet('Connect real devices?',
    el('p', { className: 'help', textContent: 'To capture traffic from a real iPhone, iPad or Android phone, ProxyDude must accept connections from your Wi-Fi network. This is off by default, and anyone on the same network could use the proxy while it is on. Turn it on only on a network you trust.' }),
    el('p', { className: 'help', textContent: 'Choosing Turn on opens the Connect a Device guide next. If you only debug this Mac or a simulator, choose Not now.' }),
    el('label', { className: 'check' }, remember, ' Remember my choice (change it in Settings)'),
    el('div', { className: 'row' },
      button('Turn on and connect a device', decide(true), { className: 'primary' }),
      button('Not now', decide(false))));
})();

const tick = run(refresh);
(async function poll() {
  await tick();
  setTimeout(poll, 1000);
})();

/* Connect a device */

const PLATFORMS = [['ios', 'iPhone / iPad'], ['simulator', 'iOS Simulator'], ['android', 'Android'], ['mac', 'This Mac']];
let platform = 'ios';

const step = (n, done, title, text, action) =>
  el('li', { className: `step${done ? ' done' : ''}` }, el('span', { className: 'n', textContent: done ? '✓' : n }),
    el('b', { textContent: title }), action ? el('span', { className: 'act' }, action) : null,
    el('p', {}, ...[].concat(text)));
const code = (text) => el('code', { textContent: text });

function toggleLan(on) {
  const apply = async () => {
    await invoke('set_lan', { on });
    await showStatus();
  };
  if (!on) return apply();
  sheet('Allow other devices?',
    el('p', { className: 'help', textContent: 'Anyone on your Wi-Fi network will be able to send traffic through ProxyDude and see it here. Devices cannot reach services on this Mac through it. Only turn this on on a network you trust. It switches off when you quit.' }),
    button('Allow Wi-Fi access', async () => {
      await apply();
      wizard();
    }, { className: 'primary' }));
}

async function wizard(which = platform) {
  platform = which;
  clearInterval(wizardTimer);
  const { port, systemProxy, lan } = await invoke('status');
  await refresh();
  const peers = [...new Set(flows.map((f) => f.app).filter(isDevice))];
  const seen = (names, hint) => step(4, names.length > 0, 'Check the connection',
    names.length ? `Receiving traffic from ${names.join(', ')}.` : hint);
  let qr = null;
  if (lan) {
    const svg = await invoke('setup_qr', { ios: which === 'ios' }).catch(() => null);
    if (svg) qr = el('img', { className: 'qr', alt: 'QR code of the setup page', src: `data:image/svg+xml;utf8,${encodeURIComponent(svg)}` });
  }
  const setupUrl = `http://${lan}:${port}/`;
  const copy = button('Copy link', async () => { await navigator.clipboard.writeText(setupUrl); notify('Link copied'); });
  const install = (how) => step(3, false, 'Install the certificate on the phone', lan
    ? [el('span', {}, 'On the phone, scan this code with the camera, or open ', code(setupUrl), '. Then tap the download button on that page.'), qr, copy, how]
    : 'Needs the address from step 1.');
  const sim = flows.some((f) => /simulator|mobilesafari/i.test(f.app ?? ''));
  const wifi = step(1, !!lan, 'Allow Wi-Fi access',
    lan ? ['Listening on ', code(`${lan}:${port}`), '. Phone and Mac must be on the same network.'] : 'Lets devices on your network connect. Off by default; you confirm first.',
    lan ? null : button('Enable', () => toggleLan(true), { className: 'primary' }));
  let phones = null;
  if (which === 'android') phones = await invoke('adb_devices').catch((e) => String(e));
  const auto = () => {
    const rows = Array.isArray(phones) ? phones : [];
    const detail = !Array.isArray(phones) ? phones
      : rows.length ? 'Connected over USB or wireless debugging. Sets the proxy and copies the certificate to Downloads; you still tap Install in Android Settings.'
        : 'Connect the phone with USB debugging on, then accept the prompt on the phone.';
    return step('A', rows.some((d) => d.state === 'device'), 'One-click setup (adb)', detail,
      el('span', {}, ...rows.flatMap((d) => d.state === 'device' ? [
        button(`Set up ${d.label}`, async () => { await invoke('adb_setup', { serial: d.serial, on: true }); notify('Proxy set; finish installing the certificate on the phone'); }, { className: 'primary' }),
        button('Clear proxy', async () => { await invoke('adb_setup', { serial: d.serial, on: false }); notify('Proxy cleared'); })]
        : [el('span', { textContent: `${d.label}: ${d.state} (accept the debugging prompt on the phone)` })])));
  };
  const steps = {
    ios: [wifi,
      step(2, false, 'Set the proxy on the iPhone', lan
        ? ['Settings > Wi-Fi > (i) next to your network > Configure Proxy > Manual. Server ', code(lan), ', port ', code(port), '. iOS does not let a profile or app set this for you.'] : 'Needs the address from step 1.'),
      step(3, false, 'Download the certificate profile', lan
        ? [el('span', {}, 'Scan this code with the iPhone Camera and open the link in Safari, or open ', code(`${setupUrl}ProxyDude.mobileconfig`), '. Tap Allow when Safari asks to download a configuration profile.'), qr, copy]
        : 'Needs the address from step 1.'),
      step(4, false, 'Install the profile', 'Open Settings. Tap Profile Downloaded near the top, or go to General > VPN & Device Management > ProxyDude certificate. Tap Install, enter your passcode, then Install again. It says "Not Signed"; that is expected.'),
      step(5, false, 'Trust the certificate', 'Settings > General > About > Certificate Trust Settings > turn on ProxyDude Root CA, then tap Continue. Without this, HTTPS stays unreadable.'),
      step(6, peers.length > 0, 'Check the connection', peers.length ? `Receiving traffic from ${peers.join(', ')}.` : 'Open any app or website on the iPhone; it appears here.')],
    android: [auto(), wifi,
      step(2, false, 'Set the proxy on the phone', lan
        ? ['Settings > Wi-Fi > your network > Advanced > Proxy > Manual. Host ', code(lan), ', port ', code(port), '.'] : 'Needs the address from step 1.'),
      install(el('span', {}, 'Android: tap Download certificate (saved to Downloads). Then Settings > Security > Encryption and credentials > Install a certificate > CA certificate > Install anyway, and pick ProxyDude.crt. Apps that only trust system certificates will not be decrypted.')),
      seen(peers, 'Open any website on the phone; it appears here.')],
    simulator: [
      step(1, false, 'Install the certificate in the Simulator', 'Boot a simulator first. This trusts the ProxyDude certificate in it.',
        button('Install', async () => { await invoke('trust_simulator'); notify('Certificate installed in the Simulator'); }, { className: 'primary' })),
      step(2, systemProxy, 'Turn on System proxy', 'The Simulator uses this Mac\'s proxy settings.',
        systemProxy ? null : button('Turn on', async () => { await invoke('set_system_proxy', { on: true }); await showStatus(); wizard(); }, { className: 'primary' })),
      step(3, sim, 'Check the connection', sim ? 'Receiving traffic from the Simulator.' : 'Open Safari in the Simulator; requests appear here.')],
    mac: [
      step(1, false, 'Trust the certificate on this Mac', 'Adds the ProxyDude certificate to your login keychain so HTTPS can be decrypted. macOS asks for your password.',
        button('Trust', async () => { await invoke('trust_ca'); notify('Certificate trusted'); }, { className: 'primary' })),
      step(2, systemProxy, 'Turn on System proxy', 'Routes this Mac\'s traffic through ProxyDude.',
        systemProxy ? null : button('Turn on', async () => { await invoke('set_system_proxy', { on: true }); await showStatus(); wizard(); }, { className: 'primary' })),
      step(3, flows.length > 0, 'Check the connection', flows.length ? 'Traffic is being captured.' : 'Open a website; requests appear here.')],
  }[which];
  $('sheet').classList.remove('wide');
  sheet('Connect a device',
    el('div', { className: 'platforms' }, ...PLATFORMS.map(([id, label]) =>
      button(label, () => wizard(id), { className: id === which ? 'active' : '' }))),
    el('ol', { className: 'steps' }, ...steps));
  wizardTimer = setInterval(() => {
    if (!$('sheet').open || !$('sheet').querySelector('.steps')) return clearInterval(wizardTimer);
    wizard(platform);
  }, 3000);
}
$('sheet').addEventListener('close', () => clearInterval(wizardTimer));

/* Settings */

/* Settings file: export and import */

// What travels in the file. Wi-Fi access, the system proxy, traffic history and the certificate stay per Mac.
const PREFERENCES = ['theme', 'accent', 'font', 'cols2', 'sort', 'bodyMode', 'highlights', 'highlightsOn', 'savedFilters', 'favorites', 'sideOrder', 'sideCollapsed'];
const preferences = () => Object.fromEntries(PREFERENCES.map((key) => [key, localStorage.getItem(key)]).filter(([, value]) => value !== null));
const writePreferences = (values) => {
  for (const key of PREFERENCES) {
    if (Object.hasOwn(values, key)) localStorage.setItem(key, values[key]);
    else localStorage.removeItem(key);
  }
};
// Errors go in a sheet: the footer is hidden behind the one the button was pressed in.
const inSheet = (title, action) => async () => {
  try {
    await action();
  } catch (err) {
    sheet(title, el('p', { className: 'help', textContent: err.message ?? String(err) }));
  }
};
const exportSettings = inSheet('Could not export settings', async () => {
  if (await invoke('export_settings', { preferences: preferences() })) notify('Settings exported. The file includes any tokens in your rules.');
});
const importSettings = inSheet('Could not import settings', async () => {
  const file = await invoke('open_settings');
  if (file) confirmImport(file);
});

/** Lists what an imported file can do to this Mac's traffic and files, before anything changes. */
function confirmImport({ rules, preferences: incoming }) {
  const counts = CATEGORIES.filter((c) => c.key && !c.local && rules[c.key].length).map((c) => `${c.title}: ${rules[c.key].length}`);
  const risks = [
    ...rules.mapLocal.map((r) => (r.file ? `Answers ${r.pattern} with ${r.dir ? 'the files in' : 'the file'} ${r.file}` : null)),
    ...rules.mapRemote.map((r) => `Sends ${r.pattern} to ${r.target}`),
    ...rules.reverse.map((r) => `Opens local port ${r.port} for ${r.target}`),
    ...rules.dns.filter((r) => r.address).map((r) => `Resolves ${r.host} to ${r.address}`),
    ...rules.scripts.map((r) => `Runs a script on ${r.pattern}`),
    rules.upstream ? `Sends all traffic through the proxy ${rules.upstream}` : null,
    rules.socksPort ? `Opens a SOCKS5 server on local port ${rules.socksPort}` : null,
    rules.sslHosts.length ? `Decrypts HTTPS for ${rules.sslHosts.join(', ')}` : null,
  ].filter(Boolean);
  sheet('Import settings?',
    el('p', { className: 'help', textContent: 'This replaces your current rules and interface preferences. Only import a file you trust.' }),
    el('p', { textContent: counts.length ? counts.join(' · ') : 'The file has no rules.' }),
    ...(risks.length ? [el('h3', { textContent: 'Check these' }), el('ul', { className: 'import-risks' }, ...risks.map((text) => el('li', { textContent: text })))] : []),
    el('div', { className: 'row' },
      button('Replace my settings', inSheet('Could not import settings', () => applyImport(rules, incoming)), { className: 'danger' }),
      button('Export current first…', exportSettings),
      button('Cancel', () => $('sheet').close())));
}

async function applyImport(rules, incoming) {
  const previous = { rules: await invoke('get_rules'), preferences: preferences() };
  await invoke('set_rules', { rules }); // checks them again and changes nothing if it fails
  try {
    writePreferences(incoming);
  } catch (err) {
    try {
      await invoke('set_rules', { rules: previous.rules });
    } finally {
      writePreferences(previous.preferences); // restored even if the rules could not be
    }
    throw err;
  }
  sessionStorage.setItem('imported', '1');
  location.reload(); // preferences are read at load
}

async function settings() {
  const { port, systemProxy, lan } = await invoke('status');
  const keepHistory = await invoke('get_keep_history');
  const memoryLimit = await invoke('get_memory_limit');
  const version = await invoke('app_version');
  const githubButton = button('', () => invoke('open_repo'), { className: 'tool icon', title: 'ProxyDude on GitHub', ariaLabel: 'ProxyDude on GitHub' });
  githubButton.append(icon('github'));
  const row = (title, text, control) =>
    el('div', { className: 'setting' }, el('div', {}, el('b', { textContent: title }), el('p', { textContent: text })), control);
  const switchFor = (checked, onchange) => {
    const input = el('input', { type: 'checkbox', checked });
    input.setAttribute('role', 'switch');
    input.onchange = run(async () => { await onchange(input.checked); });
    return el('label', { className: 'switch' }, input);
  };
  sheet('Settings', el('div', { className: 'settings' },
    el('h3', { textContent: 'Capture' }),
    row('System proxy', 'Route this Mac\'s traffic through ProxyDude.', switchFor(systemProxy, async (on) => {
      await invoke('set_system_proxy', { on });
      await showStatus();
    })),
    row('Wi-Fi access', lan ? `Devices can connect to ${lan}:${port}.` : 'Let phones and other devices on your network connect. Off by default.',
      switchFor(!!lan, async (on) => { await toggleLan(on); if (!on) settings(); })),
    row('Wi-Fi access at launch', 'What to do with Wi-Fi access each time ProxyDude starts.', (() => {
      const select = el('select', {}, el('option', { value: 'ask', textContent: 'Ask me' }), el('option', { value: 'on', textContent: 'Always turn on' }), el('option', { value: 'off', textContent: 'Always leave off' }));
      select.value = lanChoice();
      select.onchange = () => (select.value === 'ask' ? localStorage.removeItem('lanChoice') : localStorage.setItem('lanChoice', select.value));
      return select;
    })()),
    row('Keep traffic after restart', 'Save captured requests to this Mac (readable only by you) and load them next time. Off by default, since they can contain tokens and passwords.',
      switchFor(keepHistory, (on) => invoke('set_keep_history', { on }))),
    row('Memory limit', 'How much captured body data to hold before the oldest requests are dropped. At most 1,000 requests are kept either way.', (() => {
      const sizes = [256, 512, 1024, 2048, 4096, 8192];
      if (!sizes.includes(memoryLimit)) sizes.push(memoryLimit);
      const select = el('select', {}, ...sizes.sort((a, b) => a - b).map((mb) => el('option', { value: mb, textContent: mb < 1024 ? `${mb} MB` : `${mb / 1024} GB` })));
      select.value = memoryLimit;
      select.onchange = run(async () => { await invoke('set_memory_limit', { megabytes: Number(select.value) }); await refresh(); });
      return select;
    })()),
    el('h3', { textContent: 'Appearance' }),
    row('Font', 'IDE uses a monospace code font; System uses the macOS interface font.', (() => {
      const select = el('select', {}, el('option', { value: 'ide', textContent: 'IDE (monospace)' }), el('option', { value: 'system', textContent: 'System' }));
      select.value = localStorage.getItem('font') === 'system' ? 'system' : 'ide';
      select.onchange = () => { localStorage.setItem('font', select.value); applyFont(); };
      return select;
    })()),
    row('Theme', 'Colour scheme for the whole app, including the body viewers.', null),
    themePicker(),
    el('h3', { textContent: 'Certificate' }),
    row('Trust on this Mac', 'Add the ProxyDude certificate to your login keychain.', button('Trust', async () => { await invoke('trust_ca'); notify('Certificate trusted'); })),
    row('Trust in iOS Simulator', 'Install it in the booted simulator.', button('Install', async () => { await invoke('trust_simulator'); notify('Certificate installed in the Simulator'); })),
    row('Other devices', 'Step-by-step setup for iPhone, Android, Simulator and Mac.', button('Connect a device…', () => wizard())),
    el('h3', { textContent: 'Backup' }),
    row('Export settings', 'Save your rules and preferences to one file. It contains your rules as written, including any tokens or passwords in them. The certificate key and captured traffic are never included.', button('Export…', exportSettings)),
    row('Import settings', 'Replace your rules and preferences with a file. Wi-Fi access, system proxy, traffic history and the certificate stay as they are on this Mac.', button('Import…', importSettings)),
    el('h3', { textContent: 'About' }),
    row('Created by Hasan Alsehlawi', 'Open source under the MIT licence.', githubButton),
    row(`Version ${version}`, 'Updates come from the GitHub releases page and are signature-checked.', button('Check for updates', () => checkUpdates())),
    row('Proxy address', lan ? `Listening on ${lan}:${port}, and on 127.0.0.1:${port} on this Mac.` : `Listening on 127.0.0.1:${port}, on this Mac only.`, null)));
}

/* Columns: choose, resize and sort */

function applyColumns() {
  const table = document.querySelector('#list table');
  const cols = columns();
  table.style.width = `${cols.reduce((n, c) => n + widthOf(c), 0)}px`;
  table.querySelectorAll('col').forEach((col, i) => (col.style.width = `${widthOf(cols[i])}px`));
}

let suppressClick = false;

function buildHead() {
  const table = document.querySelector('#list table');
  const cols = (active = columns());
  table.querySelector('colgroup')?.remove();
  table.prepend(el('colgroup', {}, ...cols.map(() => el('col'))));
  $('head').replaceChildren(...cols.map((c) => {
    const th = el('th', { textContent: c.label, title: c.label });
    th.classList.toggle('sorted', c.id === sort.key);
    th.dataset.dir = c.id === sort.key ? sort.dir : '';
    const grip = el('span', { className: 'grip', title: 'Drag to resize, double-click to reset' });
    grip.onclick = (e) => e.stopPropagation();
    grip.onpointerdown = (e) => {
      e.preventDefault();
      grip.setPointerCapture(e.pointerId);
      const start = e.clientX;
      const base = widthOf(c);
      grip.onpointermove = (m) => {
        layout.widths[c.id] = Math.max(40, base + m.clientX - start);
        applyColumns();
      };
      grip.onpointerup = () => {
        grip.onpointermove = grip.onpointerup = null;
        saveLayout();
      };
    };
    grip.ondblclick = () => {
      delete layout.widths[c.id];
      saveLayout();
      applyColumns();
    };
    th.append(grip);
    th.onpointerdown = (down) => {
      if (down.button !== 0 || down.target === grip) return;
      const cells = [...$('head').children];
      const from = cells.indexOf(th);
      let ghost = null;
      let line = null;
      let to = from;
      let frame = 0;
      let last = down;
      const place = () => {
        frame = 0;
        const rects = cells.map((t) => t.getBoundingClientRect());
        const mine = rects[from];
        const x = last.clientX;
        to = rects.findIndex((r) => x < r.right);
        if (to < 0) to = cells.length - 1;
        ghost.style.transform = `translate3d(${last.clientX - down.clientX}px, 0, 0)`;
        // Headers between the old and new slot slide aside, so the gap shows where it will land.
        cells.forEach((t, i) => {
          const shift = from < to && i > from && i <= to ? -mine.width : from > to && i < from && i >= to ? mine.width : 0;
          t.style.transform = shift ? `translate3d(${shift}px, 0, 0)` : '';
        });
        const edge = to > from ? rects[to].right : rects[to].left;
        const list = $('list').getBoundingClientRect();
        line.style.transform = `translate3d(${edge - 1}px, ${mine.top}px, 0)`;
        line.style.height = `${list.bottom - mine.top}px`;
      };
      const start = () => {
        const r = th.getBoundingClientRect();
        ghost = th.cloneNode(true);
        ghost.classList.add('ghost');
        ghost.style.cssText = `left:${r.left}px;top:${r.top}px;width:${r.width}px;height:${r.height}px`;
        line = el('div', { className: 'drop-line' });
        document.body.append(ghost, line);
        th.classList.add('lifted');
        $('head').classList.add('reordering');
        document.body.classList.add('dragging');
      };
      const move = (e) => {
        last = e;
        window.getSelection()?.removeAllRanges();
        if (!ghost) {
          if (Math.abs(e.clientX - down.clientX) < 6) return;
          start();
        }
        if (!frame) frame = requestAnimationFrame(place);
      };
      const up = () => {
        window.removeEventListener('pointermove', move);
        window.removeEventListener('pointerup', up);
        cancelAnimationFrame(frame);
        if (!ghost) return;
        ghost.remove();
        line.remove();
        document.body.classList.remove('dragging');
        $('head').classList.remove('reordering');
        cells.forEach((t) => (t.style.transform = ''));
        th.classList.remove('lifted');
        suppressClick = true;
        setTimeout(() => (suppressClick = false));
        if (to === from) return;
        layout.visible.splice(to, 0, ...layout.visible.splice(from, 1));
        changeColumns();
      };
      window.addEventListener('pointermove', move);
      window.addEventListener('pointerup', up);
    };
    th.onclick = () => {
      if (suppressClick) return;
      sort = c.id === sort.key ? { key: c.id, dir: sort.dir === 'asc' ? 'desc' : 'asc' }
        : { key: c.id, dir: c.id === 'time' || c.id === 'id' ? 'desc' : 'asc' };
      localStorage.setItem('sort', JSON.stringify(sort));
      buildHead();
      render();
    };
    return th;
  }));
  applyColumns();
}

const changeColumns = async () => {
  saveLayout();
  buildHead();
  await refresh();
  render();
};

async function columnMenu(x, y) {
  const names = await invoke('header_names').catch(() => ({ req: [], res: [] }));
  const toggle = (id) => async () => {
    const at = layout.visible.indexOf(id);
    if (at >= 0 && layout.visible.length > 1) layout.visible.splice(at, 1);
    else if (at < 0) layout.visible.push(id);
    await changeColumns();
  };
  const submenu = (side) => [...new Set([...names[side], ...headerNames(side)])].sort()
    .map((name) => [name, toggle(`${side}:${name}`), { checked: layout.visible.includes(`${side}:${name}`) }]);
  const entry = (d) => [d.label, toggle(d.id), { checked: layout.visible.includes(d.id) }];
  const upto = (id) => COLUMN_DEFS.slice(0, COLUMN_DEFS.findIndex((d) => d.id === id) + 1);
  openMenu(x, y, {}, [
    ...upto('comment').map(entry),
    '---',
    entry(COLUMN_DEFS.find((d) => d.id === 'gql')),
    '---',
    ['Request Headers', null, { submenu: submenu('req') }],
    ['Response Headers', null, { submenu: submenu('res') }],
    '---',
    ['Reset all columns', async () => {
      layout.visible = [...DEFAULT_COLUMNS];
      layout.widths = {};
      sort = { key: 'id', dir: 'asc' };
      localStorage.setItem('sort', JSON.stringify(sort));
      await changeColumns();
    }],
  ]);
}

document.querySelector('#list thead').addEventListener('contextmenu', run(async (e) => {
  e.preventDefault();
  await columnMenu(e.clientX, e.clientY);
}));
buildHead();

/* Status indicators */

let newVersion = null;
async function indicators() {
  const [rules, state] = await Promise.all([invoke('get_rules'), invoke('system_proxy_state')]);
  const chip = (text, tone, title, onclick) =>
    el('button', { type: 'button', className: `ind ${tone}`, textContent: text, title, onclick: run(onclick) });
  const live = (id, list) => (rules.off.includes(id) ? 0 : list.filter((r) => r.enabled !== false).length);
  const local = live('mapLocal', rules.mapLocal) + live('mocks', rules.mocks);
  const remote = live('mapRemote', rules.mapRemote);
  const stops = live('breakpoints', rules.breakpoints);
  const sys = { on: ['System proxy on', 'green', 'ProxyDude is the system proxy'],
    overridden: ['System proxy overridden', 'orange', 'Another app or setting changed the system proxy. Click to set it again.'],
    bypassed: ['Proxy bypassed (VPN?)', 'orange', 'The active connection is not using ProxyDude, usually because of a VPN. Click for details.'],
    off: ['System proxy off', 'off', 'Click to open Settings'] }[state] ?? ['System proxy off', 'off', ''];
  $('indicators').replaceChildren(
    ...(newVersion ? [chip(`Update ${newVersion} available`, 'blue', 'See the new version', checkUpdates)] : []),
    chip(...sys, async () => {
      if (state === 'overridden') {
        await invoke('set_system_proxy', { on: true });
        await showStatus();
        return indicators();
      }
      if (state === 'bypassed') {
        return sheet('Traffic is bypassing ProxyDude',
          el('p', { className: 'help', textContent: 'ProxyDude is set as the system proxy, but macOS is not using it for the active connection. This usually means a VPN applies its own settings, so some or all requests are not captured. Disconnect the VPN, or set its HTTP and HTTPS proxy to 127.0.0.1 and the ProxyDude port if it has that option.' }));
      }
      return settings();
    }),
    chip(`Map Local ${local || 'off'}`, local ? 'blue' : 'off', 'Mock and Map Local rules', () => rulesView(rules.mapLocal.length || !rules.mocks.length ? 'mapLocal' : 'mocks')),
    chip(`Map Remote ${remote || 'off'}`, remote ? 'blue' : 'off', 'Map Remote rules', () => rulesView('mapRemote')),
    chip(`Breakpoints ${stops || 'off'}`, stops ? 'purple' : 'off', 'Breakpoint rules', () => rulesView('breakpoints')),
    chip(rules.noCache ? 'Caching disabled' : 'Caching on', rules.noCache ? 'orange' : 'off',
      'Click to turn cache bypass on or off', async () => {
        const latest = await invoke('get_rules'); // another edit may have landed since this was drawn
        await invoke('set_rules', { rules: { ...latest, noCache: !rules.noCache } });
        return indicators();
      }));
}
run(indicators)();
// Looks for a new version once, in the background. Nothing is installed, and being
// offline or up to date says nothing.
invoke('check_update').then((next) => {
  if (!next) return;
  newVersion = next;
  notify(`ProxyDude ${next} is available`);
  return run(indicators)();
}, () => {});
setInterval(run(indicators), 4000);
setInterval(run(showStatus), 4000); // picks up a new Wi-Fi address

/* Theme */

const KEYS = ['bg', 'panel', 'line', 'text', 'dim', 'accent', 'green', 'orange', 'red', 'purple', 'teal'];
const palette = (scheme, ...v) => ({ scheme, vars: Object.fromEntries(KEYS.map((k, i) => [k, v[i]])) });
const THEMES = {
  system: { label: 'System' },
  light: { label: 'Light', scheme: 'light' },
  dark: { label: 'Dark', scheme: 'dark' },
  dracula: { label: 'Dracula', ...palette('dark', '#282a36', '#21222c', '#44475a', '#f8f8f2', '#9aa3c7', '#bd93f9', '#50fa7b', '#ffb86c', '#ff5555', '#ff79c6', '#8be9fd') },
  nord: { label: 'Nord', ...palette('dark', '#2e3440', '#3b4252', '#4c566a', '#eceff4', '#a3adc2', '#88c0d0', '#a3be8c', '#d08770', '#bf616a', '#b48ead', '#8fbcbb') },
  onedark: { label: 'One Dark', ...palette('dark', '#282c34', '#21252b', '#3e4451', '#abb2bf', '#7f848e', '#61afef', '#98c379', '#d19a66', '#e06c75', '#c678dd', '#56b6c2') },
  monokai: { label: 'Monokai', ...palette('dark', '#272822', '#1e1f1c', '#3e3d32', '#f8f8f2', '#a59f85', '#66d9ef', '#a6e22e', '#fd971f', '#f92672', '#ae81ff', '#a1efe4') },
  githubdark: { label: 'GitHub Dark', ...palette('dark', '#0d1117', '#161b22', '#30363d', '#e6edf3', '#8b949e', '#2f81f7', '#3fb950', '#d29922', '#f85149', '#a371f7', '#56d4dd') },
  solardark: { label: 'Solarized Dark', ...palette('dark', '#002b36', '#073642', '#12505f', '#93a1a1', '#7a9094', '#268bd2', '#859900', '#cb4b16', '#dc322f', '#6c71c4', '#2aa198') },
  githublight: { label: 'GitHub Light', ...palette('light', '#ffffff', '#f6f8fa', '#d0d7de', '#1f2328', '#656d76', '#0969da', '#1a7f37', '#bc4c00', '#cf222e', '#8250df', '#1b7c83') },
  solarlight: { label: 'Solarized Light', ...palette('light', '#fdf6e3', '#eee8d5', '#ddd6c1', '#586e75', '#7b8e93', '#268bd2', '#6f7f00', '#b5400f', '#dc322f', '#6c71c4', '#1f8a82') },
};
const themeChoice = () => (THEMES[localStorage.getItem('theme')] ? localStorage.getItem('theme') : 'system');
const accentChoice = () => (/^#[0-9a-f]{6}$/i.test(localStorage.getItem('accent') ?? '') ? localStorage.getItem('accent') : '');

function applyTheme() {
  const root = document.documentElement;
  const id = themeChoice();
  const theme = THEMES[id];
  root.dataset.theme = id;
  for (const key of KEYS) root.style.removeProperty(`--${key}`);
  root.style.removeProperty('--hover');
  root.style.colorScheme = theme.scheme ?? 'light dark';
  if (theme.vars) {
    for (const [key, value] of Object.entries(theme.vars)) root.style.setProperty(`--${key}`, value);
    root.style.setProperty('--hover', theme.scheme === 'dark' ? '#ffffff0d' : '#00000009');
  }
  const accent = accentChoice();
  if (accent) root.style.setProperty('--accent', accent);
}
applyTheme();

function themePicker() {
  const grid = el('div', { className: 'themes' });
  const swatches = (id) => {
    const t = THEMES[id];
    const v = t.vars ?? (t.scheme === 'dark'
      ? { bg: '#1e1e20', text: '#e8e8ea', accent: '#0a84ff', green: '#32d74b', orange: '#ff9f0a' }
      : { bg: '#ffffff', text: '#1d1d1f', accent: '#0a6cff', green: '#1a8f3c', orange: '#b86200' });
    return t.scheme || t.vars ? [v.bg, v.accent, v.green, v.orange, v.text] : ['#ffffff', '#1e1e20', '#0a84ff', '#32d74b', '#ff9f0a'];
  };
  const mark = () => grid.querySelectorAll('button').forEach((b) => b.classList.toggle('on', b.dataset.id === themeChoice()));
  for (const id of Object.keys(THEMES)) {
    const card = el('button', { type: 'button', className: 'theme', title: THEMES[id].label },
      el('span', { className: 'chips' }, ...swatches(id).map((c) => el('i', { style: `background:${c}` }))),
      el('span', { textContent: THEMES[id].label }));
    card.dataset.id = id;
    card.onclick = () => {
      localStorage.setItem('theme', id);
      applyTheme();
      mark();
    };
    grid.append(card);
  }
  mark();
  const picker = el('input', { type: 'color', value: accentChoice() || '#0a84ff', title: 'Accent colour' });
  picker.oninput = () => {
    localStorage.setItem('accent', picker.value);
    applyTheme();
  };
  const reset = button('Reset accent', () => {
    localStorage.removeItem('accent');
    applyTheme();
  });
  return el('div', {}, grid, el('div', { className: 'accentrow' }, el('span', { textContent: 'Accent colour' }), picker, reset));
}

/* Font */

const applyFont = () => { document.documentElement.dataset.font = localStorage.getItem('font') === 'system' ? 'system' : 'ide'; };
applyFont();
