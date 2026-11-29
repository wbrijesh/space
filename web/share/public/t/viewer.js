// A shared Space thread, read-only. The link names a secret GitHub gist after the `#`
// (`/t#<owner>/<gist id>`, and `/<message>` to point at one), so this site's server never
// learns which thread is read: the browser fetches the gist's raw files itself.
//
// The gist (see plugins/share): `thread.jsonl`, a header line then one transcript item per line
// (as Space's `TranscriptItem` serializes), and each image (`<name>.b64`) and long paste
// (`<name>`) it shows. Layout and folding follow crates/space-ui/src/components/
// {transcript,turns}.rs.

'use strict';

const RAW = 'https://gist.githubusercontent.com';
const VERSION = 1;

const GAP = 'g18';        // between items
const GAP_TIGHT = 'g2';   // between one-line rows (tools, thoughts, sections)
const GAP_AFTER_ROW = 'g6';
const TOOL_MAX_LINES = 40;

// ----- the link -----------------------------------------------------------------------------------

/** `#<owner>/<gist id>[/<message>]`, or null. */
function readHash() {
  const [owner, gist, message] = decodeURIComponent(location.hash.slice(1)).split('/');
  if (!/^[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})$/.test(owner || '') || !/^[0-9a-f]{20,40}$/i.test(gist || '')) return null;
  return { owner, gist, message: /^m\d+$/.test(message || '') ? message : null };
}

const share = readHash();
const rawUrl = (file) => `${RAW}/${share.owner}/${share.gist}/raw/${encodeURIComponent(file)}`;

// ----- icons --------------------------------------------------------------------------------------

function icon(name, size = 14, cls = '') {
  const body = LUCIDE[name] || '';
  return `<svg class="icon ${cls}" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" `
    + `stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;
}

const TOOL_ICONS = { execute: 'Terminal', read: 'FileText', edit: 'Pencil', delete: 'Pencil', move: 'Pencil',
  search: 'Search', fetch: 'Globe', think: 'Brain' };

// ----- the thread's items -------------------------------------------------------------------------

/** One serialized `TranscriptItem` as the page uses it (null: one this page doesn't know). */
function readItem(v) {
  if (typeof v !== 'object' || v === null) return null;
  const [kind] = Object.keys(v);
  const x = v[kind];
  switch (kind) {
    case 'User':
      return { t: 'user', text: x.text || '', quote: x.quote, images: x.images || [], texts: x.texts || [],
        attachments: x.attachments || [], at: x.at_ms, id: x.id };
    case 'Agent': return { t: 'agent', text: String(x ?? '') };
    case 'Thought': return { t: 'thought', text: String(x ?? '') };
    case 'Tool': return { t: 'tool', ...x, title: x.title || '', output: x.output || '', locations: x.locations || [] };
    case 'Permission': return { t: 'permission', request: x.request || {}, resolved: x.resolved };
    case 'Plan': return { t: 'plan', entries: Array.isArray(x) ? x : [] };
    case 'Error': return { t: 'error', text: String(x ?? '') };
    case 'TurnEnd': return { t: 'end', reason: x.reason, at: x.at_ms, usage: x.usage };
    default: return null;
  }
}

// A turn's work folds into sections: each run of work between two pieces of text is one row in
// its place among the replies. Text with nothing visible doesn't split a section. A section is
// open while live and at the end of a stopped or failed turn; opening or folding one sticks.
const isWork = (i) => i.t === 'thought' || i.t === 'tool' || i.t === 'plan' || (i.t === 'permission' && i.resolved);
const isBlankReply = (i) => i.t === 'agent' && !i.text.trim();

function workSections(items, running) {
  const out = [];
  let gathering = null;
  let turnFirst = 0;
  items.forEach((item, ix) => {
    if (isWork(item)) { gathering = [gathering ? gathering[0] : ix, ix]; return; }
    if (isBlankReply(item)) return;
    if (gathering) { out.push({ start: gathering[0], end: gathering[1] + 1, live: false, stopped: false }); gathering = null; }
    if (item.t === 'user') turnFirst = out.length;
    if (item.t === 'end') {
      const last = out.slice(turnFirst).pop();
      if (item.reason !== 'end_turn' && item.reason !== 'new-session' && last) last.stopped = true;
      turnFirst = out.length;
    }
  });
  if (gathering) out.push({ start: gathering[0], end: gathering[1] + 1, live: false, stopped: false });
  const last = out.slice(turnFirst).pop();
  if (running && last && items.slice(last.end).every((i) => isBlankReply(i) || (i.t === 'permission' && !i.resolved))) last.live = true;
  return out;
}

const sectionOpen = (s) => state.sectionOverrides.get(s.start) ?? (s.live || s.stopped);

/** "Read 4 files, searched 2 patterns, ran 3 commands +2 more" (all parts once open), and how
 *  many of its tool calls failed. */
function sectionSummary(items, all) {
  const parts = new Map();
  let failed = 0;
  for (const item of items) {
    let kind = null;
    if (item.t === 'thought') kind = 'think';
    else if (item.t === 'plan') kind = 'plan';
    else if (item.t === 'tool') {
      if (item.status === 'Failed') failed++;
      kind = item.subagent ? 'agent'
        : ['read', 'edit', 'delete', 'move', 'search', 'execute', 'fetch', 'think'].includes(item.kind) ? item.kind : 'other';
    }
    if (kind) parts.set(kind, (parts.get(kind) || 0) + 1);
  }
  const plural = (n, one, many) => (n === 1 ? `1 ${one}` : `${n} ${many}`);
  const words = [...parts].map(([kind, n]) => ({
    think: 'thought', plan: 'updated the plan',
    read: `read ${plural(n, 'file', 'files')}`, edit: `edited ${plural(n, 'file', 'files')}`,
    delete: `deleted ${plural(n, 'file', 'files')}`, move: `moved ${plural(n, 'file', 'files')}`,
    search: `searched ${plural(n, 'pattern', 'patterns')}`, execute: `ran ${plural(n, 'command', 'commands')}`,
    fetch: `fetched ${plural(n, 'page', 'pages')}`, agent: `ran ${plural(n, 'subagent', 'subagents')}`,
  })[kind] ?? `used ${plural(n, 'tool', 'tools')}`);
  const SHOWN = 3;
  let label = all || words.length <= SHOWN ? words.join(', ') : `${words.slice(0, SHOWN).join(', ')} +${words.length - SHOWN} more`;
  label = label.charAt(0).toUpperCase() + label.slice(1);
  return [label, failed];
}

const compact = (i) => i.t === 'tool' || i.t === 'thought' || i.t === 'section' || (i.t === 'permission' && i.resolved);

// ----- formatting ---------------------------------------------------------------------------------

const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);

function shortSpan(ms) {
  const s = Math.floor(ms / 1000);
  if (s < 1) return '<1s';
  if (s < 60) return `${s}s`;
  if (s < 3600) return s % 60 ? `${Math.floor(s / 60)}m ${s % 60}s` : `${s / 60}m`;
  const m = Math.floor((s % 3600) / 60);
  return m ? `${Math.floor(s / 3600)}h ${m}m` : `${Math.floor(s / 3600)}h`;
}

function clock(ms) {
  if (!ms) return '';
  const d = new Date(ms);
  const time = d.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' });
  return `${d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })}, ${time}`;
}

function toolParts(title) {
  const at = title.indexOf(': ');
  if (at > 0) {
    const name = title.slice(0, at);
    if (!name.includes(' ')) return [name[0].toUpperCase() + name.slice(1), title.slice(at + 2)];
  }
  return [title, ''];
}

const LANGS = { rs: 'Rust', rust: 'Rust', ts: 'TypeScript', tsx: 'TSX', typescript: 'TypeScript', js: 'JavaScript',
  javascript: 'JavaScript', jsx: 'JSX', sh: 'Shell', bash: 'Shell', zsh: 'Shell', shell: 'Shell', console: 'Shell',
  json: 'JSON', jsonl: 'JSONL', toml: 'TOML', yaml: 'YAML', yml: 'YAML', md: 'Markdown', markdown: 'Markdown',
  py: 'Python', python: 'Python', go: 'Go', html: 'HTML', css: 'CSS', diff: 'Diff', sql: 'SQL', swift: 'Swift', text: 'Text', txt: 'Text' };
const langName = (l) => LANGS[l?.toLowerCase()] || (l ? l[0].toUpperCase() + l.slice(1) : 'Text');

// ----- markdown -----------------------------------------------------------------------------------

const copyTexts = new Map();
let copySeq = 0;
function copyButton(text, label) {
  const id = `c${copySeq++}`;
  copyTexts.set(id, text);
  return `<button class="act" data-copy="${id}" aria-label="${label}" title="${label}">${icon('Copy', 12)}</button>`;
}

marked.use({
  gfm: true,
  renderer: {
    code({ text, lang }) {
      const language = (lang || '').trim().split(/\s+/)[0];
      const html = language && hljs.getLanguage(language)
        ? hljs.highlight(text, { language, ignoreIllegals: true }).value
        : esc(text);
      return `<div class="code"><div class="code-head"><span>${esc(langName(language))}</span>${copyButton(text, 'Copy code')}</div>`
        + `<pre><code>${html}</code></pre></div>`;
    },
  },
});

// Links open in a new tab, without telling the other site where they came from.
DOMPurify.addHook('afterSanitizeAttributes', (node) => {
  if (node.tagName === 'A') {
    node.setAttribute('target', '_blank');
    node.setAttribute('rel', 'noopener noreferrer');
  }
});

const mdCache = new Map();
function markdown(text) {
  // No images or form controls: a reply can't make the page fetch anything or ask for input.
  if (!mdCache.has(text)) {
    const html = DOMPurify.sanitize(marked.parse(text), {
      ADD_ATTR: ['target'], FORBID_ATTR: ['style'], FORBID_TAGS: ['img', 'picture', 'source', 'video', 'audio', 'form', 'input', 'textarea', 'select'],
    });
    mdCache.set(text, html);
  }
  return mdCache.get(text);
}

// ----- state & render -----------------------------------------------------------------------------

const state = {
  items: [], sections: [], sectionOverrides: new Map(), open: new Set(), longOpen: new Set(), toolFull: new Set(),
  /** Images by their file's name: a data URL, or null while loading / when gone. */
  pics: new Map(),
  /** The message a link pointed at, lit for a moment (kept across redraws). */
  lit: null,
};

function statusEl(call) {
  if (call.blocked) return `<span class="status warn">Blocked ${icon('ShieldAlert', 12)}</span>`;
  switch (call.status) {
    case 'Completed': return '<span class="dot ok"></span>';
    case 'Failed': return '<span class="status bad">Failed <span class="dot bad"></span></span>';
    default: return '<span class="dot idle"></span>';
  }
}

function toolRow(ix, call) {
  const [name, detail] = toolParts(call.title || call.id || '');
  const hasBody = call.output.trim() || call.locations.length;
  const open = state.open.has(ix);
  let body = '';
  if (open && hasBody) {
    const lines = call.output.replace(/\s+$/, '').split('\n');
    const shown = state.toolFull.has(ix) ? lines : lines.slice(0, TOOL_MAX_LINES);
    const more = lines.length - shown.length;
    body = '<div class="tool-body">'
      + (call.locations.length ? `<div class="muted">${esc(call.locations.join('\n'))}</div>` : '')
      + (shown.join('').length ? `<div>${esc(shown.join('\n'))}</div>` : '')
      + (more > 0 ? `<button class="more" data-full="${ix}">… ${more} more lines</button>` : '')
      + '</div>';
  }
  const reason = call.blocked ? `<div class="reason">${esc(call.blocked)}</div>` : '';
  return `<div class="${open ? 'open' : ''}">`
    + `<div class="row tool ${hasBody ? 'clickable' : ''}" ${hasBody ? `data-toggle="${ix}" role="button" tabindex="0" aria-expanded="${open}"` : ''}>`
    + `<span class="tool-icon">${icon(TOOL_ICONS[call.kind] || 'Wrench', 14)}</span>`
    + `<span class="tool-name">${esc(name)}</span>`
    + `<span class="tool-detail">${esc(detail)}</span>`
    + statusEl(call)
    + (hasBody ? `<span class="tool-icon">${icon('ChevronRight', 12, 'chev')}</span>` : '')
    + `</div>${reason}${body}</div>`;
}

function thoughtRow(ix, text) {
  const open = state.open.has(ix);
  return `<div class="${open ? 'open' : ''}">`
    + `<div class="row soft clickable" data-toggle="${ix}" role="button" tabindex="0" aria-expanded="${open}">`
    + `${icon('Brain', 14)}<span>Thought briefly</span>${icon('ChevronRight', 12, 'chev')}</div>`
    + (open ? `<div class="thought-body">${esc(text.trim())}</div>` : '')
    + '</div>';
}

function sectionRow(sec, open) {
  const [label, failed] = sectionSummary(state.items.slice(sec.start, sec.end), open);
  return `<div class="row section-row soft clickable" data-section="${sec.start}" role="button" tabindex="0" aria-expanded="${open}">`
    + icon('ListChecks', 14)
    + `<span>${esc(label)}</span>`
    + (failed ? `<span class="failed">· ${failed} failed</span>` : '')
    + icon('ChevronRight', 12, `chev ${open ? 'down' : ''}`) + '</div>';
}

const isLong = (text) => text.split('\n').reduce((n, l) => n + 1 + Math.floor(l.length / 64), 0) > 12;

function picEl(image) {
  const src = state.pics.get(image.path);
  const name = esc(image.name || 'Image');
  if (src) return `<button class="pic" data-pic="${esc(image.path)}" aria-label="${name}" title="${name}"><img src="${src}" alt="${name}"></button>`;
  return `<span class="pic missing" title="${name}">${icon('Image', 16)}</span>`;
}

function userBlock(ix, item, n) {
  const long = isLong(item.text);
  const expanded = state.longOpen.has(ix);
  const pics = item.images.length ? `<div class="pics">${item.images.map(picEl).join('')}</div>` : '';
  const chips = [
    ...item.attachments.map((p) => `<span class="chip">${esc(String(p).split('/').pop())}</span>`),
    ...item.texts.map((t) => `<button class="chip" data-paste="${esc(t.path)}">${icon('FileType', 12)}Pasted text · ${Number(t.chars) || 0} chars</button>`),
  ].join('');
  const quote = item.quote ? `<div class="quote">${esc(item.quote)}</div>` : '';
  const text = item.text.trim()
    ? long && !expanded
      ? `<div class="clamp">${esc(item.text)}</div><button class="more" data-long="${ix}">Show more</button>`
      : `<div>${esc(item.text)}</div>${long ? `<button class="more" data-long="${ix}">Show less</button>` : ''}`
    : '';
  return `<div class="msg" id="m${n}">${pics}`
    + `<div class="bubble-wrap"><div class="bubble${state.lit === `m${n}` ? ' target' : ''}">${chips ? `<div class="chips">${chips}</div>` : ''}${quote}${text}</div></div>`
    + '<div class="actions end">'
    + `<span class="time">${esc(clock(item.at))}</span>`
    + `<a class="act" href="#${share.owner}/${share.gist}/m${n}" data-link="m${n}" aria-label="Copy link to this message" title="Copy link">${icon('Link', 12)}</a>`
    + copyButton(item.text, 'Copy message')
    + '</div></div>';
}

function permissionRow(item) {
  const [name] = toolParts(item.request.tool_call?.title || 'Permission');
  const picked = item.resolved?.Selected;
  const options = item.request.options || [];
  const answer = picked != null
    ? (options.find((o) => (o.option_id ?? o.optionId ?? o.id) === picked)?.name || picked)
    : 'Cancelled';
  return `<div class="row soft">${icon('ShieldAlert', 14)}<span>${esc(name)}</span><span>· ${esc(answer)}</span></div>`;
}

function planCard(entries) {
  const step = (status) => (status === 'completed' ? ['done', 'Check'] : status === 'in_progress' ? ['now', 'ArrowRight'] : ['todo', 'Minus']);
  return `<div class="card"><div class="card-head">${icon('ListChecks', 14)}Plan</div>`
    + entries.map((e) => {
      const [cls, ic] = step(e.status);
      return `<div class="step ${cls}">${icon(ic, 14)}<span>${esc(e.content)}</span></div>`;
    }).join('') + '</div>';
}

function dividerNote(reason) {
  switch (reason) {
    case 'cancelled': return 'Stopped';
    case 'max_tokens': case 'max_turn_requests': return 'Reply stopped at the output limit';
    case 'refusal': return 'The model declined to continue';
    case 'new-session': return 'Continuing in a new session, without the earlier context';
    default: return `Turn ended: ${reason}`;
  }
}

function render() {
  const { items } = state;
  const sections = new Map(state.sections.map((x) => [x.start, x]));
  const marker = { t: 'section' };
  const out = [];
  let turn = [];
  let reply = null;
  let prev = null;
  let afterRow = false;
  let userN = 0;
  let turnStarted = null;
  let section = null;
  const gapBefore = (item) => (prev == null ? 'g0' : afterRow ? GAP_AFTER_ROW : compact(prev) && compact(item) ? GAP_TIGHT : GAP);
  const push = (html, item) => {
    const el = `<div class="${gapBefore(item)}">${html}</div>`;
    if (section?.open) section.items.push(el); else turn.push(el);
    prev = item; afterRow = false;
  };
  const closeSection = () => {
    if (section?.open) turn.push(`<div class="section-body">${section.items.join('')}</div>`);
    section = null;
  };
  const closeTurn = (end) => {
    const hasRow = end && (reply || end.at);
    if (turn.length) {
      const took = end && turnStarted && end.at ? end.at - turnStarted : null;
      const row = hasRow
        ? `<div class="actions">${reply ? copyButton(reply.trim(), 'Copy reply') : ''}`
          + (took != null ? `<span class="time" title="How long it worked">${icon('Clock', 12)}${esc(shortSpan(took))}</span>` : '')
          + `<span class="time">${esc(clock(end.at))}</span></div>`
        : '';
      out.push(`<div class="msg">${turn.join('')}${row}</div>`);
      turn = [];
    }
    if (hasRow) afterRow = true;
    reply = null;
  };

  items.forEach((item, ix) => {
    if (section && ix >= section.sec.end) closeSection();
    if (isBlankReply(item)) return;
    const sec = sections.get(ix);
    if (sec) {
      const open = sectionOpen(sec);
      push(sectionRow(sec, open), marker);
      section = { sec, open, items: [] };
    }
    if (section && !section.open) return;
    switch (item.t) {
      case 'user':
        if (turn.length) closeTurn(null);
        out.push(`<div class="${gapBefore(item)}">${userBlock(ix, item, ++userN)}</div>`);
        prev = item; afterRow = true; reply = null; turnStarted = item.at;
        break;
      case 'agent':
        push(`<div class="md">${markdown(item.text)}</div>`, item);
        reply = item.text;
        break;
      case 'thought':
        if (item.text.trim()) push(thoughtRow(ix, item.text), item);
        break;
      case 'tool': push(toolRow(ix, item), item); break;
      case 'plan': push(planCard(item.entries), item); break;
      case 'permission': push(permissionRow(item), item); break;
      case 'error':
        push(`<div class="error-card">${icon('CircleAlert', 16)}<div>${esc(item.text)}</div></div>`, item);
        break;
      case 'end':
        if (!['end_turn', 'error'].includes(item.reason)) push(`<div class="divider">${esc(dividerNote(item.reason))}</div>`, item);
        closeTurn(item);
        prev = item;
        break;
    }
  });
  closeSection();
  // A turn that hadn't ended when the thread was shared.
  if (turn.length) {
    turn.push(`<div class="g6 row soft">${icon('Clock', 14)}<span>Still working when this was shared</span></div>`);
    out.push(`<div class="msg">${turn.join('')}</div>`);
  }
  document.getElementById('transcript').innerHTML = out.join('');
}

// ----- interaction --------------------------------------------------------------------------------

function toast(text) {
  const t = document.getElementById('toast');
  t.textContent = text;
  t.classList.add('shown');
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => t.classList.remove('shown'), 1400);
}

function flipCopied(btn) {
  const before = btn.innerHTML;
  btn.innerHTML = icon('Check', 12);
  setTimeout(() => { btn.innerHTML = before; }, 1200);
}

function rerender(anchor) {
  // Keep the clicked row where it was on screen.
  const attr = anchor && [...anchor.attributes].find((a) => a.name.startsWith('data-'));
  const top = anchor?.getBoundingClientRect().top;
  render();
  if (attr && top != null) {
    const again = document.querySelector(`[${attr.name}="${CSS.escape(attr.value)}"]`);
    if (again) window.scrollBy(0, again.getBoundingClientRect().top - top);
  }
  updateToggleAll();
}

function showViewer(html) {
  const v = document.getElementById('viewer');
  v.innerHTML = html;
  v.hidden = false;
}

function closeViewer() {
  const v = document.getElementById('viewer');
  v.hidden = true;
  v.innerHTML = '';
}

async function openPaste(name) {
  showViewer('<div class="paste">Loading…</div>');
  try {
    const res = await fetch(rawUrl(name));
    if (!res.ok) throw new Error();
    const text = await res.text();
    if (!document.getElementById('viewer').hidden) showViewer(`<div class="paste">${esc(text)}</div>`);
  } catch {
    showViewer('<div class="paste">This paste couldn’t be loaded.</div>');
  }
}

document.addEventListener('click', async (e) => {
  const viewer = document.getElementById('viewer');
  if (!viewer.hidden) {
    if (!e.target.closest('.paste')) closeViewer();
    return;
  }
  const el = e.target.closest('[data-copy],[data-link],[data-toggle],[data-section],[data-long],[data-full],[data-pic],[data-paste]');
  if (!el) return;
  const d = el.dataset;
  if (d.copy) {
    await navigator.clipboard.writeText(copyTexts.get(d.copy) || '');
    flipCopied(el);
    return;
  }
  if (d.link) {
    e.preventDefault();
    history.replaceState(null, '', `#${share.owner}/${share.gist}/${d.link}`);
    await navigator.clipboard.writeText(location.href);
    toast('Link copied');
    return;
  }
  if (d.pic) {
    showViewer(`<img src="${state.pics.get(d.pic)}" alt="">`);
    return;
  }
  if (d.paste) {
    openPaste(d.paste);
    return;
  }
  const flip = (set, key) => (set.has(key) ? set.delete(key) : set.add(key));
  if (d.toggle) flip(state.open, +d.toggle);
  if (d.section) {
    const sec = state.sections.find((x) => x.start === +d.section);
    if (sec) state.sectionOverrides.set(sec.start, !sectionOpen(sec));
  }
  if (d.long) flip(state.longOpen, +d.long);
  if (d.full) state.toolFull.add(+d.full);
  rerender(el);
});

document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && !document.getElementById('viewer').hidden) {
    closeViewer();
    return;
  }
  if ((e.key === 'Enter' || e.key === ' ') && e.target.matches?.('[role="button"]')) {
    e.preventDefault();
    e.target.click();
  }
});

const toggleAll = document.getElementById('toggle-all');
const allOpen = () => state.sections.every(sectionOpen);
function updateToggleAll() {
  toggleAll.hidden = !state.sections.length;
  toggleAll.textContent = allOpen() ? 'Collapse all' : 'Expand all';
}
toggleAll.addEventListener('click', () => {
  const open = !allOpen();
  state.sections.forEach((x) => state.sectionOverrides.set(x.start, open));
  rerender(null);
});

// The bar stays out of the way while the big title is on screen, and slides in once it's gone.
function watchTitle() {
  const bar = document.getElementById('bar');
  const heading = document.querySelector('#intro h1');
  new IntersectionObserver(([e]) => {
    const on = !e.isIntersecting && e.boundingClientRect.top < 0;
    bar.classList.toggle('shown', on);
    bar.setAttribute('aria-hidden', String(!on));
  }).observe(heading);
}

function revealMessage() {
  const target = share.message && document.getElementById(share.message);
  if (!target) return;
  state.lit = share.message;
  target.querySelector('.bubble')?.classList.add('target');
  target.scrollIntoView({ block: 'center' });
  setTimeout(() => {
    state.lit = null;
    document.querySelector(`#${share.message} .bubble`)?.classList.remove('target');
  }, 1600);
}

/** Each image, from its own file, once the page shows. */
function loadPics() {
  const names = new Map();
  for (const item of state.items) if (item.t === 'user') for (const image of item.images) names.set(image.path, image.mime);
  for (const [name, mime] of names) {
    if (!/^image\/(png|jpeg|gif|webp)$/.test(mime || '')) continue;
    fetch(rawUrl(`${name}.b64`))
      .then((res) => (res.ok ? res.text() : Promise.reject()))
      .then((b64) => {
        const clean = b64.trim();
        if (!/^[A-Za-z0-9+/=\s]+$/.test(clean)) return;
        state.pics.set(name, `data:${mime};base64,${clean}`);
        rerender(null);
      })
      .catch(() => {});
  }
}

// ----- load ---------------------------------------------------------------------------------------

function showState(title, detail) {
  document.title = 'Space';
  document.getElementById('transcript').innerHTML =
    `<div class="state">${esc(title)}${detail ? `<br><span class="muted">${esc(detail)}</span>` : ''}</div>`;
}

async function load() {
  if (!share) {
    showState('Nothing to show here', 'Open a link someone shared from Space to read the thread.');
    return;
  }
  let res;
  try {
    res = await fetch(rawUrl('thread.jsonl'));
  } catch {
    showState('This thread couldn’t be loaded', 'Check your connection and reload.');
    return;
  }
  if (res.status === 404) {
    showState('This thread is no longer shared');
    return;
  }
  if (!res.ok) {
    showState('This thread couldn’t be loaded', `GitHub answered ${res.status}. Reload to try again.`);
    return;
  }
  const lines = (await res.text()).split('\n').filter(Boolean).flatMap((l) => {
    try { return [JSON.parse(l)]; } catch { return []; }
  });
  const header = lines[0];
  if (!header || header.space !== 'thread') {
    showState('This isn’t a Space thread');
    return;
  }
  if (Number(header.version) > VERSION) {
    showState('This thread needs a newer viewer', 'Reload the page; if it still says this, it was shared from a newer Space.');
    return;
  }
  const items = lines.slice(1).map(readItem).filter(Boolean);
  state.items = items;
  const lastUser = items.map((i) => i.t).lastIndexOf('user');
  const running = lastUser >= 0 && !items.slice(lastUser).some((i) => i.t === 'end');
  state.sections = workSections(items, running);

  const title = String(header.title || '').trim() || items.find((i) => i.t === 'user')?.text.slice(0, 80) || 'Thread';
  document.title = `${title} · Space`;
  document.getElementById('bar-title').textContent = title;
  const messages = items.filter((i) => i.t === 'user').length;
  const facts = [
    header.project && `<span class="fact">${icon('Folder', 12)}${esc(header.project)}</span>`,
    header.model && esc(header.model),
    header.createdMs && esc(new Date(header.createdMs).toLocaleDateString(undefined, { month: 'long', day: 'numeric', year: 'numeric' })),
    `${messages} message${messages === 1 ? '' : 's'}`,
  ].filter(Boolean);
  document.getElementById('intro').innerHTML = `<h1>${esc(title)}</h1>`
    + `<div class="facts">${facts.join('<span class="sep">·</span>')}</div>`;

  render();
  updateToggleAll();
  document.getElementById('footer').hidden = false;
  watchTitle();
  revealMessage();
  loadPics();
}

window.addEventListener('hashchange', () => location.reload());
load().catch((err) => showState('This thread couldn’t be shown', String(err?.message || err)));
