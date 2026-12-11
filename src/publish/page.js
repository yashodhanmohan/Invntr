/* invntr publish: the page. Everything it shows is read from the JSON in #bench-data, which
 * `invntr publish` wrote from the lab's journal; nothing here computes a result. */
(function () {
  'use strict';
  const D = JSON.parse(document.getElementById('bench-data').textContent);
  const RUNS = D.runs || {};
  const STUBS = D.stubs || {};
  const UT = D.unit_table || [];
  const app = document.getElementById('app');

  // ---------------------------------------------------------------------------------------------
  // Little tools

  function el(tag, attrs) {
    const e = document.createElement(tag);
    if (attrs) for (const k in attrs) {
      const v = attrs[k];
      if (v === undefined || v === null || v === false) continue;
      if (k === 'class') e.className = v;
      else if (k === 'text') e.textContent = v;
      else if (k === 'html') e.innerHTML = v;
      else if (k.slice(0, 2) === 'on') e.addEventListener(k.slice(2), v);
      else e.setAttribute(k, v === true ? '' : v);
    }
    for (let i = 2; i < arguments.length; i++) add(e, arguments[i]);
    return e;
  }
  /** Appends every argument after the first: nodes, text, arrays of them; null and false skipped. */
  function add(e) {
    for (let i = 1; i < arguments.length; i++) add1(e, arguments[i]);
    return e;
  }
  function add1(e, c) {
    if (c === undefined || c === null || c === false) return;
    if (Array.isArray(c)) { c.forEach(function (x) { add1(e, x); }); return; }
    e.appendChild(typeof c === 'string' || typeof c === 'number' ? document.createTextNode(String(c)) : c);
  }
  function esc(s) { return String(s).replace(/[&<>"]/g, function (c) { return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]; }); }
  function plural(n, one, many) { return n + ' ' + (n === 1 ? one : (many || one + 's')); }
  function store(k, v) { try { if (v === undefined) return localStorage.getItem(k); localStorage.setItem(k, v); } catch (e) { return null; } }

  /** present.rs's fmt_num: `digits` significant figures, plain between 1e-4 and 1e7. */
  function fmtNum(x, digits) {
    if (typeof x !== 'number' || !isFinite(x)) return '-';
    if (x === 0) return '0';
    digits = Math.min(Math.max(digits || 4, 1), 12);
    const mag = Math.floor(Math.log10(Math.abs(x)));
    if (mag < -4 || mag >= 7) return x.toExponential(digits - 1).replace('e+', 'e');
    const dec = Math.max(digits - 1 - mag, 0);
    let v = x;
    if (dec === 0) { const step = Math.pow(10, mag + 1 - digits); v = Math.round(x / step) * step; }
    let s = v.toFixed(dec);
    if (s.indexOf('.') >= 0) s = s.replace(/0+$/, '').replace(/\.$/, '');
    if (mag >= 4 && s.indexOf('.') < 0) {
      const neg = s[0] === '-'; const d = neg ? s.slice(1) : s; let o = '';
      for (let i = 0; i < d.length; i++) { if (i > 0 && (d.length - i) % 3 === 0) o += ' '; o += d[i]; }
      return neg ? '-' + o : o;
    }
    return s;
  }
  /** present.rs's `at`: a key holding dots is tried whole first. */
  function at(v, path) {
    if (v === null || typeof v !== 'object') return undefined;
    if (Object.prototype.hasOwnProperty.call(v, path)) return v[path];
    // Keys may hold dots themselves (a sweep's stats are keyed "measures.p_store"): at each level
    // the longest key that exists wins.
    const parts = String(path).split('.');
    for (let i = parts.length - 1; i >= 1; i--) {
      const head = parts.slice(0, i).join('.');
      if (Object.prototype.hasOwnProperty.call(v, head)) {
        const x = at(v[head], parts.slice(i).join('.'));
        if (x !== undefined) return x;
      }
    }
    return undefined;
  }
  function date(t, withTime) {
    if (typeof t !== 'number') return '';
    const d = new Date(t * 1000);
    const M = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
    let s = d.getUTCDate() + ' ' + M[d.getUTCMonth()] + ' ' + d.getUTCFullYear();
    if (withTime) s += ' ' + String(d.getUTCHours()).padStart(2, '0') + ':' + String(d.getUTCMinutes()).padStart(2, '0') + ' UTC';
    return s;
  }
  const PREFIXABLE = /^(W|V|A|F|Hz|N|m|Pa|J|s|ohm|Ω|g|H|C|S|Wh)$/;
  /** 0.000138 W as 138 µW: an SI prefix for a plain unit, the number itself unchanged. */
  function eng(x, unit, digits) {
    if (typeof x !== 'number' || !isFinite(x) || x === 0 || !unit || !PREFIXABLE.test(unit)) return null;
    const P = [[1e9, 'G'], [1e6, 'M'], [1e3, 'k'], [1, ''], [1e-3, 'm'], [1e-6, 'µ'], [1e-9, 'n'], [1e-12, 'p']];
    const a = Math.abs(x);
    for (let i = 0; i < P.length; i++) if (a >= P[i][0] * 0.9999999) { if (unit === 'g' && P[i][1] === 'k') break; return [fmtNum(x / P[i][0], digits || 5), P[i][1] + unit]; }
    return null;
  }
  /** A unit the run states itself beside a reading: values.<group>.<name>.unit or values.<x>_units.<name>. */
  function statedUnit(values, path) {
    const name = String(path).split('.').pop();
    for (const k in values) {
      const g = values[k];
      if (!g || typeof g !== 'object' || Array.isArray(g)) continue;
      if (g[name] && typeof g[name] === 'object' && typeof g[name].unit === 'string' && g[name].unit) return [g[name].unit, k + '.' + name + '.unit'];
      if (/_units$/.test(k) && typeof g[name] === 'string') return [g[name], k + '.' + name];
    }
    return null;
  }
  function dur(s) { return typeof s === 'number' ? (s < 1 ? fmtNum(s * 1000, 3) + ' ms' : fmtNum(s, 3) + ' s') : ''; }
  function short(h) { return h ? String(h).slice(0, 12) : ''; }
  function bytes(n) { return n >= 1e6 ? fmtNum(n / 1e6, 3) + ' MB' : fmtNum(n / 1e3, 3) + ' kB'; }
  function rec(id) { return RUNS[id] || STUBS[id] || null; }
  function instOf(r) { return r.kind === 'sweep' || r.kind === 'calibration' ? r.of : r.instrument; }
  function isMember(r) { return !!r.sweep; }

  // ---------------------------------------------------------------------------------------------
  // State and the hash (deep links: #run=r0001&key=path, #sweep=, #theme=, #style=, #view=, #scene=)

  const S = { theme: 'dark', style: 'hologram', filter: '', inst: '', failed: false, stack: [] };
  function readHash() {
    const o = {};
    String(location.hash || '').replace(/^#/, '').split('&').forEach(function (kv) {
      if (!kv) return;
      const i = kv.indexOf('=');
      o[decodeURIComponent(i < 0 ? kv : kv.slice(0, i))] = i < 0 ? '' : decodeURIComponent(kv.slice(i + 1));
    });
    return o;
  }
  function writeHash(o) {
    const s = Object.keys(o).filter(function (k) { return o[k] !== undefined && o[k] !== null && o[k] !== ''; }).map(function (k) { return encodeURIComponent(k) + '=' + encodeURIComponent(o[k]); }).join('&');
    try { history.replaceState(null, '', s ? '#' + s : location.pathname + location.search); } catch (e) { /* a sandboxed frame */ }
  }
  const H = readHash();
  S.theme = H.theme || store('bench-theme') || 'dark';
  S.style = H.style || 'hologram';
  document.documentElement.setAttribute('data-theme', S.theme);

  // ---------------------------------------------------------------------------------------------
  // Plain words for the receipts

  const UNIT_WORDS = {
    checked: ['ok', 'unit checked'],
    converted: ['info', 'converted'],
    unchecked: ['dim', 'unit not checkable'],
    overridden: ['warn', 'passed unchecked on request'],
    refused: ['bad', 'refused'],
  };
  function unitSide(s) {
    if (!s || typeof s !== 'object') return '';
    return s.unit ? s.unit : 'unknown';
  }
  function unitText(u) {
    if (!u || typeof u !== 'object') return { cls: 'dim', label: 'no unit record', why: 'this run was made before the kernel checked the units of references' };
    const w = UNIT_WORDS[u.status] || ['dim', u.status];
    let why = '';
    if (u.status === 'checked') {
      if (u.counts) why = u.counts.checked + ' numbers, each in the unit the input takes';
      else why = unitSide(u.from) + ' into ' + unitSide(u.to) + ': the reading is in the unit the input takes';
    } else if (u.status === 'converted') {
      why = '×' + fmtNum(u.factor, 6) + ' (' + unitSide(u.from) + ' → ' + (u.as || '') + ')' + (u.value !== undefined && typeof u.value === 'number' ? ': ' + fmtNum(u.value, 6) + ' ' + unitSide(u.from) + ' became ' + fmtNum(u.converted, 6) + ' ' + (u.as || '') : '');
      if (u.why) why += '. ' + u.why;
    } else {
      why = u.why || '';
    }
    return { cls: w[0], label: w[1], why: why };
  }
  function sandboxWords(r) {
    const s = r.sandbox;
    if (s === 'macos-seatbelt') return { cls: 'ok', short: 'sandboxed', plain: 'Ran with no network access, able to write only to its own scratch folder (macOS Seatbelt).' };
    if (s === 'linux-bwrap') return { cls: 'ok', short: 'sandboxed', plain: 'Ran with no network access, able to write only to its own scratch folder, the home folder hidden (Linux bubblewrap).' };
    if (s === 'linux-landlock') return { cls: 'ok', short: 'sandboxed', plain: 'Ran with no network access, able to write only to its own scratch folder and read only system folders and its instrument (Linux Landlock).' };
    if (s === 'disabled') return { cls: 'warn', short: 'no sandbox', plain: 'Ran without the sandbox: it was switched off for this run (INVNTR_SANDBOX=0).' };
    if (s === 'unsupported') return { cls: 'warn', short: 'no sandbox', plain: 'Ran on a system where Invntr has no sandbox yet.' };
    return { cls: 'dim', short: 'sandbox not recorded', plain: 'Not recorded: this run was made before the kernel recorded the sandbox each run used.' };
  }
  function staleWords(r) {
    const v = r.stale;
    if (!v) return null;
    if (v.state === 'stale') return { cls: 'warn', short: 'stale', plain: 'Stale: ' + (v.reasons || []).join('; ') + '. Its numbers may not be what the instrument gives today; replaying it would say.' };
    if (v.state === 'unknown') return { cls: 'dim', short: 'cannot check', plain: 'Cannot be checked: ' + (v.reasons || []).join('; ') + '.' };
    return { cls: 'ok', short: 'current', plain: 'Current: the instrument that made it is unchanged since, and so is every run the kernel follows upstream of it.' };
  }
  function replayWords(r) {
    const reps = r.replays || [];
    if (!reps.length) return { cls: 'dim', short: 'not replayed', plain: 'Not replayed yet. invntr replay ' + r.id + ' runs it again from its journalled inputs and compares the output hash.' };
    const x = reps[reps.length - 1];
    if (x.status !== 'ok') return { cls: 'bad', short: 'replay failed', plain: 'Replayed as ' + x.id + ', which did not finish: ' + (x.error || x.status) + '.' };
    if (x.identical) return { cls: 'ok', short: 'replayed: bit-identical', plain: 'Replayed on ' + date(x.time, true) + ' as ' + x.id + ': every output byte the same (output hash ' + short(x.output_hash) + ' = ' + short(r.output_hash) + ').' };
    if (x.within_tolerance) return { cls: 'ok', short: 'replayed: within tolerance', plain: 'Replayed as ' + x.id + ': not byte for byte, but every reading within the instrument\'s replay tolerance (' + fmtNum(x.replay_rel_tol, 3) + ' relative).' };
    return { cls: 'warn', short: 'replay differs', plain: 'Replayed as ' + x.id + ': differs in ' + (x.differences || []).map(function (d) { return d.value || d.file; }).slice(0, 8).join(', ') + (x.instrument_changed ? ' (the instrument has changed since)' : '') + '.' };
  }
  function trustOf(r) { return r.trust ? (D.trust || {})[r.trust] : null; }
  function trustWords(t) {
    if (!t) return null;
    if (t.graded) {
      const n = (t.cases || []).length;
      const p = t.passed || 0;
      const found = (t.cases || []).filter(function (c) { return c.found; }).length;
      let plain = 'Checked against ' + plural(n, 'known answer') + ' (textbook formulas and published values) before it was allowed to run: ' + (p === n ? 'it passed all ' + n + '.' : p + ' of ' + n + ' passed here' + (found < n ? ', ' + (n - found) + ' not found in this journal' : '') + '.');
      return { cls: p === n ? 'ok' : 'warn', short: p + '/' + n + ' known answers', plain: plain };
    }
    return { cls: 'dim', short: t.installed === 'changed' ? 'admitted; changed since' : 'checks not readable', plain: (t.why_not_graded || 'Its known-answer cases cannot be read here.') };
  }

  // ---------------------------------------------------------------------------------------------
  // Numbers: each one a button that opens its receipt

  function numEl(runId, path, text, unit, hint) {
    const b = el('span', { class: 'num', role: 'button', tabindex: '0', 'data-run': runId, 'data-path': path, 'data-unit': hint || null, title: 'Where does this number come from?' }, text);
    const wrap = unit ? el('span', null, b, el('span', { class: 'u' }, unit)) : b;
    return wrap;
  }
  document.addEventListener('click', function (e) {
    if (!e.target.closest) return;
    const n = e.target.closest('.num');
    if (n && n.dataset.run) { openReceipt(n.dataset.run, n.dataset.path, n); return; }
    const c = e.target.closest('[data-open]');
    if (c) { e.preventDefault(); openReceipt(c.getAttribute('data-open')); }
  });
  document.addEventListener('keydown', function (e) {
    if ((e.key === 'Enter' || e.key === ' ') && e.target.classList && (e.target.classList.contains('num') || e.target.hasAttribute('data-open'))) { e.preventDefault(); e.target.click(); }
  });
  function chip(id, extra) {
    const r = rec(id);
    if (!r) return el('span', { class: 'chip plain', title: 'not in this lab\'s journal' }, id);
    return el('span', { class: 'chip', role: 'button', tabindex: '0', 'data-open': id, title: r.title || '' }, id, extra ? el('span', { class: 'i' }, extra) : null);
  }

  // ---------------------------------------------------------------------------------------------
  // Top bar, hero, viewer

  const top = el('div', { class: 'top' },
    el('div', { class: 'brand' }, el('b', null, 'Invntr'), ' · receipts'),
    el('div', { class: 'study' }, D.study.name),
    el('div', { class: 'tools' },
      el('button', { class: 'btn', id: 'theme', onclick: function () { setTheme(S.theme === 'dark' ? 'light' : 'dark'); } }, 'Light')));
  add(app, top);
  function setTheme(t) {
    S.theme = t; document.documentElement.setAttribute('data-theme', t); store('bench-theme', t);
    document.getElementById('theme').textContent = t === 'dark' ? 'Light' : 'Dark';
  }
  setTheme(S.theme);

  const heroRun = D.hero ? RUNS[D.hero] : null;
  const canvas = el('canvas', { 'aria-label': '3D view of the design: drag to turn, scroll or pinch to zoom, right-drag or two fingers to pan' });
  const status = el('div', { class: 'status' }, heroRun ? 'Unpacking the 3D scene…' : 'This study has no 3D scene.');
  const legendBox = el('div', { class: 'legend hide' });
  const caption = el('div', { class: 'caption' });
  const styleBtns = el('div', { class: 'seg' },
    el('button', { class: 'btn', 'data-style': 'hologram', onclick: function () { setStyle('hologram'); } }, 'Hologram'),
    el('button', { class: 'btn', 'data-style': 'studio', onclick: function () { setStyle('studio'); } }, 'Studio'));
  const viewBtns = el('div', { class: 'seg' }, ['iso', 'front', 'top', 'right'].map(function (v) {
    return el('button', { class: 'btn', onclick: function () { if (viewer) { viewer.view(v); viewer.setSpin(false); syncSpin(); } } }, v === 'iso' ? 'Iso' : v[0].toUpperCase() + v.slice(1));
  }));
  const spinBtn = el('button', { class: 'btn', 'aria-pressed': 'true', onclick: function () { if (viewer) { viewer.setSpin(!viewer.spin); syncSpin(); } } }, 'Turn');
  const backBtn = el('button', { class: 'btn hide', onclick: function () { showScene(D.hero); } }, 'Back to the design');
  const hero = el('section', { class: 'hero' }, canvas,
    el('div', { class: 'overlay' },
      el('div', { class: 'title' },
        el('div', { class: 'kicker' }, 'Designed with Invntr · every number has a receipt'),
        el('h1', null, D.study.name),
        D.study.note ? el('div', { class: 'question' }, D.study.note) : null),
      el('div', { class: 'controls' }, el('div', { class: 'row' }, styleBtns), el('div', { class: 'row' }, viewBtns, spinBtn), el('div', { class: 'row' }, backBtn)),
      caption, legendBox, status));
  add(app, hero);

  let viewer = null;
  let sceneRun = null;
  try {
    viewer = new window.BenchViewer.Viewer(canvas, { style: S.style, spin: H.spin !== '0', preserve: true, onChange: syncSpin, onError: function (e) { status.textContent = String(e.message || e); } });
  } catch (e) {
    status.textContent = String(e.message || e);
  }
  function syncSpin() { if (viewer) spinBtn.setAttribute('aria-pressed', viewer.spin ? 'true' : 'false'); }
  function setStyle(s) {
    S.style = s;
    if (viewer) viewer.setStyle(s);
    syncStyle();
  }
  function syncStyle() {
    const legend = viewer && viewer.scene && viewer.scene.legend;
    hero.classList.toggle('studio', !!legend || S.style === 'studio');
    Array.prototype.forEach.call(styleBtns.children, function (b) {
      b.setAttribute('aria-pressed', (legend ? 'studio' : S.style) === b.dataset.style ? 'true' : 'false');
      b.disabled = !!legend && b.dataset.style === 'hologram';
      b.title = legend ? 'The colours of this scene are a reading: it is drawn as computed' : '';
    });
  }
  function showLegend(lg) {
    legendBox.innerHTML = '';
    if (!lg) { legendBox.classList.add('hide'); return; }
    const bands = Math.max(lg.bands || 12, 2);
    const bar = el('div', { class: 'bar' });
    for (let i = 0; i < bands; i++) { const c = window.BenchViewer.bandColor((i + 0.5) / bands, bands); add(bar, el('i', { style: 'background: rgb(' + c.join(',') + ')' })); }
    add(legendBox, bar, el('div', { class: 'ticks' },
      el('div', { class: 'lt' }, (lg.title || '') + (lg.unit ? ' (' + lg.unit + ')' : '')),
      el('div', null, fmtNum(lg.max, 4)), el('div', null, fmtNum((lg.max + lg.min) / 2, 4)), el('div', null, fmtNum(lg.min, 4))));
    legendBox.classList.remove('hide');
  }
  const sceneCache = {};
  function showScene(id) {
    const r = RUNS[id];
    if (!r || !r.scene || !viewer) return;
    sceneRun = id;
    backBtn.classList.toggle('hide', id === D.hero);
    status.textContent = 'Unpacking the 3D scene…';
    status.classList.remove('hide');
    const p = sceneCache[r.scene] || (sceneCache[r.scene] = window.BenchViewer.sceneBytes(r.scene).then(window.BenchViewer.parseGLB));
    p.then(function (sc) {
      if (sceneRun !== id) return;
      viewer.setScene(sc);
      if (H.view) viewer.view(H.view);
      status.classList.add('hide');
      showLegend(sc.legend);
      syncStyle(); syncSpin();
      caption.innerHTML = '';
      add(caption, chip(id, ' ' + instOf(r)), el('span', null, (sc.name || r.title) + (sc.unit ? ' · ' + sc.unit : '') + ' · ' + sc.triangles.toLocaleString('en-US') + ' triangles'),
        el('span', { class: 'hint' }, 'drag to turn · scroll to zoom · right-drag to pan'));
    }).catch(function (e) { status.textContent = String(e.message || e); });
  }
  if (heroRun) showScene(D.hero);
  syncStyle();

  // ---------------------------------------------------------------------------------------------
  // How to read this, and the summary strip

  const sm = D.summary;
  const u = sm.units || {};
  const nRefs = Object.keys(u).reduce(function (s, k) { return s + u[k]; }, 0);
  const sbx = sm.sandbox || {};
  const nSbx = (sbx['macos-seatbelt'] || 0) + (sbx['linux-bwrap'] || 0) + (sbx['linux-landlock'] || 0);
  const rp = sm.replay || {};
  const intro = el('section', { class: 'wrap intro' },
    el('div', { class: 'howto' }, el('span', { class: 'dot' }),
      el('div', null,
        el('p', null, 'An AI designed this with Invntr, a lab where every calculation is done by an instrument that first had to reproduce textbook answers, and every run is recorded as it happens. No number on this page was typed into it: each is read from the lab\'s journal. ', el('b', null, 'Click any number'), ' to see its receipt: the run that made it, the runs that fed it, the unit check at every step, and the checks its instrument passed.'),
        el('p', null, 'Underlined numbers open receipts. Run ids such as ', el('span', { class: 'mono' }, D.hero || D.study.top.find(function (i) { return RUNS[i] && RUNS[i].status === 'ok'; }) || 'r0001'), ' open the run.'))));
  add(app, intro);
  function tile(k, v, s, cls) { return el('div', { class: 'tile' + (cls ? ' ' + cls : '') }, el('div', { class: 'k' }, k), el('div', { class: 'v' }, v), s ? el('div', { class: 's' }, s) : null); }
  const unchecked = (u.unchecked || 0) + (u.overridden || 0) + (u.refused || 0);
  // Links made before the kernel kept references (file references still in the inputs).
  let legacy = 0;
  D.study.top.forEach(function (id) { const r = RUNS[id]; if (r && r.status === 'ok') (r.upstream || []).forEach(function (e) { if (e.legacy) legacy++; }); });
  const notOk = (sm.refused || 0) + (sm.invalid || 0) + (sm.failed || 0);
  const strip = el('div', { class: 'strip' },
    tile('Runs', String(sm.runs), (sm.members ? '+ ' + sm.members + (sm.calibrations ? ' sweep members and calibration trials' : ' sweep members') + ' · ' : '') + (notOk ? notOk + ' did not finish' : 'all finished')),
    tile('Instruments', String((sm.instruments || []).length), (sm.instruments || []).join(', ')),
    tile('Links between runs', String(nRefs + legacy), (nRefs ? (u.checked || 0) + ' unit-checked · ' + (u.converted || 0) + ' converted · ' + unchecked + ' not checkable' : '') + (legacy ? (nRefs ? ' · ' : '') + legacy + ' file links from runs made before units were checked' : '') + (sm.units_predate ? ' · ' + sm.units_predate + ' runs predate the check' : '') || 'every input given directly', nRefs && !legacy ? 'good' : ''),
    tile('Sandboxed', nSbx + ' <small>of ' + sm.sandbox_of + '</small>', nSbx ? 'ran with no network access' : 'not recorded: these runs predate the sandbox'),
    tile('Replayed', (rp.identical || 0) + ' <small>of ' + rp.runs + '</small>', rp.replayed ? 'bit-identical' + (rp.within_tolerance ? ', ' + rp.within_tolerance + ' within tolerance' : '') + (rp.differ ? ', ' + rp.differ + ' differ' : '') + (rp.failed ? ', ' + rp.failed + ' failed' : '') : 'not replayed yet', rp.replayed && rp.identical === rp.replayed ? 'good' : ''),
    tile('Stale', String(sm.stale || 0), sm.stale ? 'made by an instrument that has changed since' : 'every run current', sm.stale ? 'warn' : 'good'),
    tile('Made', date(sm.from) === date(sm.to) ? date(sm.from) : date(sm.from).replace(/ \d{4}$/, '') + ' – ' + date(sm.to), 'UTC, from the journal', 'date'));
  strip.querySelectorAll('.v').forEach(function (v) { if (v.textContent.indexOf('<small>') >= 0) v.innerHTML = v.textContent; });
  add(intro, strip);

  // ---------------------------------------------------------------------------------------------
  // The Attack Report: the claims, and what a blind reviewer did to them, as the lab checked it.
  // Everything the reviewer wrote is shown as text, never as markup.

  const CLAIMS = D.claims || [];
  const REVIEWS = D.reviews || [];
  const VWORD = { survived: ['ok', 'survived'], weakened: ['warn', 'weakened'], collapsed: ['bad', 'collapsed'], not_tested: ['dim', 'not tested'], unsupported: ['unsup', 'unsupported'] };
  function txt(x) { return x === undefined || x === null ? '' : String(x); }
  function qty(x, unit) { const e = eng(x, unit); return e ? e[0] + ' ' + e[1] : fmtNum(x, 5) + (unit && unit !== '1' ? ' ' + unit : ''); }
  /** A journalled number with its SI prefix, opening its receipt when the page carries the run. */
  function numQ(run, path, x, unit) {
    if (typeof x !== 'number') return el('span', { class: 'mono' }, txt(x));
    const e = eng(x, unit);
    const text = e ? e[0] : fmtNum(x, 5), u = e ? e[1] : (unit && unit !== '1' ? unit : null);
    if (RUNS[run]) return numEl(run, path, text, u, unit);
    return el('span', null, text, u ? el('span', { class: 'u' }, u) : null);
  }
  function boundText(c) {
    const u = c.unit, b = c.bound || {};
    if (typeof b.min === 'number' && typeof b.max === 'number') return 'must stay between ' + qty(b.min, u) + ' and ' + qty(b.max, u);
    if (typeof b.min === 'number') return 'must be at least ' + qty(b.min, u);
    if (typeof b.max === 'number') return 'must be at most ' + qty(b.max, u);
    return '';
  }
  function unitPill(c) {
    const uc = c.unit_check || {}, from = uc.from || {};
    const map = { checked: ['ok', 'unit checked'], converted: ['info', 'unit converted'], none: ['dim', 'no unit given'], unchecked: ['dim', 'unit not checkable'], refused: ['bad', 'unit refused'] };
    const w = map[uc.status] || ['dim', txt(uc.status)];
    const why = txt(uc.why) + (from.source ? ' · the reading: ' + (from.unit || 'unit unknown') + ', ' + from.source : '');
    return el('span', { class: 'pill ' + w[0], title: why }, w[1] + (from.stated_by_run && (uc.status === 'checked' || uc.status === 'converted') ? ' (as the run states it)' : ''));
  }
  function claimBound(c) {
    return el('div', { class: 'cbound' }, chip(c.run), el('code', null, txt(c.reading)), el('span', null, '= '), numQ(c.run, c.reading, c.value, c.unit),
      el('span', { class: 'muted' }, boundText(c)),
      el('span', { class: 'pill ' + (c.holds ? 'ok' : 'bad') }, c.holds ? 'holds on the record' : 'fails on the record'), unitPill(c));
  }
  function attackEl(a, c) {
    const d = a.decides || {};
    // A statistic of the claim's own reading is in the claim's unit when the kernel knows no other.
    const du = d.unit || (a.bound_here && c ? c.unit : null);
    const ok = a.checked === 'supported';
    let dec = null;
    if (d.run) {
      const shown = typeof d.journal === 'number' && d.matches ? numQ(d.run, d.reading, d.journal, du) : el('span', { class: 'mono' }, txt(d.value));
      dec = el('div', { class: 'dec' }, el('span', { class: 'muted' }, 'Decided by'), chip(d.run), el('code', null, txt(d.reading)), el('span', null, '= '), shown,
        a.bound_here ? el('span', { class: 'pill ' + (a.bound_here === 'holds' ? 'ok' : 'bad') }, 'the claim\'s bound ' + a.bound_here + ' here') : null);
    }
    const runs = (a.runs || []).filter(function (r) { return r !== d.run; });
    return el('li', { class: 'attack' + (ok ? '' : ' unsup') },
      el('div', { class: 'hyp' }, txt(a.hypothesis) || '(the reviewer gave no hypothesis)'),
      a.result ? el('div', { class: 'res' }, txt(a.result)) : null,
      dec,
      runs.length ? el('div', { class: 'fed' }, el('span', null, 'Also cites'), runs.map(function (r) { return chip(r); })) : null,
      ok ? null : el('div', { class: 'prob' }, el('span', { class: 'pill bad' }, 'unsupported'), el('span', null, (a.problems || []).join('; '))));
  }
  function claimCard(c, rc) {
    const label = rc ? rc.label : null;
    const w = label ? (VWORD[label] || ['dim', label]) : null;
    const card = el('div', { class: 'card claim' + (label ? ' v-' + label : ''), id: 'claim-' + c.id },
      el('div', { class: 'head' }, w ? el('span', { class: 'vbadge ' + w[0] }, w[1]) : null, el('h3', null, txt(c.text) || c.id), el('span', { class: 'meta mono' }, 'claim ' + c.id)),
      c.status === 'ok' ? claimBound(c) : el('div', { class: 'err' }, c.status + ': ' + txt(c.error)));
    if (rc) {
      if (label === 'unsupported' && rc.verdict && rc.verdict !== 'unsupported')
        add(card, el('div', { class: 'prob' }, el('span', { class: 'pill bad' }, 'not backed'), el('span', null, 'The reviewer said "' + txt(rc.verdict).replace('_', ' ') + '", but the lab could not back it: ' + (rc.reasons || []).join('; ') + '.')));
      if (rc.set_by_lab) add(card, el('div', { class: 'prob dim' }, (rc.reasons || []).join('; ') + '.'));
      if (rc.summary) add(card, el('p', { class: 'rsum' }, txt(rc.summary)));
      (rc.lab_notes || []).forEach(function (n) { add(card, el('div', { class: 'labnote' }, 'The lab notes: ' + n + '.')); });
      if ((rc.attacks || []).length) add(card, el('ol', { class: 'attacks' }, rc.attacks.map(function (a) { return attackEl(a, c); })));
    }
    return card;
  }
  let attackSec = null;
  if (CLAIMS.length || REVIEWS.length) {
    attackSec = el('section', { class: 'wrap attack', id: 'attack' });
    const done = REVIEWS.filter(function (r) { return r.status === 'ok' && r.checked; });
    const last = done.length ? done[done.length - 1] : null;
    const lastAny = REVIEWS.length ? REVIEWS[REVIEWS.length - 1] : null;
    const okClaims = CLAIMS.filter(function (c) { return c.status === 'ok'; });
    if (last) {
      const ck = last.checked, n = last.counts || {}, b = last.budget || {};
      const who = last.reviewer === 'claude' ? 'The reviewer, an AI (' + ((last.models_used || [])[0] || last.model || 'Claude') + '),' : 'The reviewer, a program run as a custom command,';
      add(attackSec, el('div', { class: 'kicker' }, 'Attack Report · review ', el('span', { class: 'rid' }, last.id)),
        el('h2', null, txt(last.headline)),
        el('div', { class: 'vstrip' }, ['survived', 'weakened', 'collapsed', 'not_tested', 'unsupported'].map(function (k) {
          return el('div', { class: 'vtile ' + VWORD[k][0] + (n[k] ? '' : ' zero') }, el('div', { class: 'v' }, String(n[k] || 0)), el('div', { class: 'k' }, VWORD[k][1]));
        })),
        el('p', { class: 'lead' }, who + ' was given the lab and nothing else: the requirement, the ' + plural(okClaims.length, 'claim') + ' and the study\'s runs as facts, never the designer\'s notes or reports. ' +
          (last.reviewer === 'claude' ? 'It could act only through Invntr\'s tools, with no file, shell or web access, within a budget the lab enforced: it used ' : 'It reached the lab only through Invntr\'s tools (a custom command is a program of its own: the lab vouches for what it served, not for what else the program read), within a budget the lab enforced: it used '),
          el('b', null, (b.runs_used || 0) + ' of ' + (b.max_runs || '?') + ' runs'), ' and ', el('b', null, fmtNum(b.minutes_used || 0, 3) + ' of ' + (b.max_minutes || '?') + ' instrument-minutes'), (b.refused_calls ? ' (' + plural(b.refused_calls, 'call') + ' refused)' : '') + ', over ' + dur(last.duration_s) + '. ',
          'Its runs are ordinary journalled runs, in the study "' + txt(last.review_study) + '". Every run id and number it cites was checked against the journal; what the journal does not hold is marked unsupported' + (ck.unsupported_statements ? ' (' + ck.unsupported_statements + ' here)' : ' (none here)') + '.'));
      if (ck.summary) add(attackSec, el('blockquote', { class: 'rquote' }, el('span', { class: 'muted' }, 'In the reviewer\'s words: '), txt(ck.summary)));
    } else {
      add(attackSec, el('div', { class: 'kicker' }, 'Claims'), el('h2', null, 'What this design claims'),
        el('p', { class: 'lead' }, 'Each claim is tied to one reading of one run and checked by the lab on the spot. ' +
          (lastAny ? 'A blind review (' + lastAny.id + ') was attempted and did not finish: ' + txt(lastAny.error || lastAny.status) : 'No independent review yet.')));
    }
    const byClaim = {};
    if (last) (last.checked.claims || []).forEach(function (x) { byClaim[x.claim] = x; });
    add(attackSec, el('div', { class: 'claims' }, CLAIMS.map(function (c) { return claimCard(c, byClaim[c.id]); })));
    if (last) {
      const ck = last.checked;
      const cons = ck.concerns || [];
      if (cons.length) add(attackSec, el('h3', { class: 'sub3' }, 'Assumptions the reviewer doubts'), el('ul', { class: 'concerns' }, cons.map(function (x) {
        const st = x.checked === 'supported' ? ['ok', 'backed by runs'] : x.checked === 'untested' ? ['dim', 'untested'] : ['bad', 'unsupported'];
        return el('li', null, el('span', { class: 'pill ' + st[0] }, st[1]), el('span', null, txt(x.text)), (x.runs || []).map(function (r) { return chip(r); }),
          x.checked === 'unsupported' ? el('div', { class: 'prob' }, (x.problems || []).join('; ')) : null);
      })));
      const unk = ck.unknown_claims || [];
      if (unk.length) add(attackSec, el('div', { class: 'prob' }, el('span', { class: 'pill bad' }, 'unsupported'),
        el('span', null, 'The report also gave verdicts on claims this study does not have: ' + unk.map(function (u) { return txt(u.claim) || '(no id)'; }).join(', ') + '.')));
      const older = REVIEWS.filter(function (r) { return r !== last; });
      add(attackSec, el('p', { class: 'tech' }, 'Review ' + last.id + ' · ' + date(last.time, true) + ' · the packet the reviewer was given: sha256 ' + short(last.packet_hash) + '… (invntr file ' + last.id + ' packet.json) · instruments it could use: ' + (last.instruments || []).join(', ') +
        ' · tools: ' + (last.tools ? (last.tools.length + ' (' + last.tools.map(function (t) { return String(t).replace(/^mcp__bench__/, ''); }).join(', ') + ')') : 'as the lab listed them') +
        (older.length ? ' · other reviews: ' + older.map(function (r) { return r.id + ' (' + r.status + ')'; }).join(', ') : '') + '.'));
    }
    add(app, attackSec);
  }


  // ---------------------------------------------------------------------------------------------
  // Calibration: an instrument's uncertain inputs fitted to measurements. Measured against
  // predicted before and after fitting, the fitted values with their bands, the held-out
  // comparisons (never fitted). Every number opens its receipt.

  const CALS = (D.calibrations || []).filter(function (id) { return RUNS[id] && RUNS[id].values; });
  let calSec = null;
  function cvNum(cid, path, x, unit, digits) {
    if (typeof x !== 'number' || !isFinite(x)) return el('span', { class: 'muted' }, '-');
    return numEl(cid, path, fmtNum(x, digits || 4), unit || null);
  }
  function niceTicks(lo, hi, log) {
    const t = [];
    if (log) {
      for (let e = Math.floor(Math.log10(lo)); e <= Math.ceil(Math.log10(hi)); e++) [1, 2, 5].forEach(function (m) { const v = m * Math.pow(10, e); if (v >= lo && v <= hi) t.push(v); });
      return t;
    }
    const span = hi - lo; if (!(span > 0)) return [lo];
    const mag = Math.pow(10, Math.floor(Math.log10(span / 5)));
    const step = [1, 2, 2.5, 5, 10].map(function (m) { return m * mag; }).find(function (st) { return span / st <= 6; }) || mag * 10;
    for (let v = Math.ceil(lo / step) * step; v <= hi + 1e-9 * step; v += step) t.push(v);
    return t;
  }
  function calPlot(cid, name, c) {
    const W = 520, Hh = 236, pl = 50, pr = 10, pt = 10, pb = 30;
    const pts = function (a) { return (Array.isArray(a) ? a : []).filter(function (p) { return Array.isArray(p) && isFinite(p[0]) && isFinite(p[1]); }); };
    const M = pts(c.measured), B = pts(c.before), A = pts(c.after);
    if (!M.length) return null;
    const log = !!c.log_y;
    let x0 = Math.min.apply(null, M.map(function (p) { return p[0]; })), x1 = Math.max.apply(null, M.map(function (p) { return p[0]; }));
    if (!(x1 > x0)) { x0 -= 0.5; x1 += 0.5; }
    const inX = M.concat(B, A).filter(function (p) { return p[0] >= x0 && p[0] <= x1 && (!log || p[1] > 0); });
    let y0 = Math.min.apply(null, inX.map(function (p) { return p[1]; })), y1 = Math.max.apply(null, inX.map(function (p) { return p[1]; }));
    if (!(y1 > y0)) y1 = y0 + Math.abs(y0 || 1) * 1e-3 + 1e-12;
    if (log) { y0 /= 1.25; y1 *= 1.25; } else { const pad = 0.06 * (y1 - y0); y0 -= pad; y1 += pad; }
    const sx = function (x) { return pl + (x - x0) / (x1 - x0) * (W - pl - pr); };
    const sy = function (y) { const t = log ? (Math.log(Math.max(y, 1e-300)) - Math.log(y0)) / (Math.log(y1) - Math.log(y0)) : (y - y0) / (y1 - y0); return pt + (1 - t) * (Hh - pt - pb); };
    const g = svg('svg', { viewBox: '0 0 ' + W + ' ' + Hh, role: 'img', 'aria-label': name + ': measured against the model before and after fitting' });
    niceTicks(x0, x1, false).forEach(function (t) { add(g, svg('line', { class: 'grid', x1: sx(t), x2: sx(t), y1: pt, y2: Hh - pb }), svg('text', { x: sx(t), y: Hh - pb + 14, 'text-anchor': 'middle' }, fmtNum(t, 4))); });
    niceTicks(y0, y1, log).forEach(function (t) { add(g, svg('line', { class: 'grid', x1: pl, x2: W - pr, y1: sy(t), y2: sy(t) }), svg('text', { x: pl - 5, y: sy(t) + 3.5, 'text-anchor': 'end' }, fmtNum(t, 3))); });
    add(g, svg('rect', { class: 'frame', x: pl, y: pt, width: W - pl - pr, height: Hh - pt - pb }));
    // The measured quantity names the axes (records before model_x existed named the model's columns).
    const ml = /^(.+) against (.+) \(/.exec(c.measured_label || '');
    const xl = c.model_x === undefined && ml ? ml[2] : (c.x_label || 'x'), yl = c.model_y === undefined && ml ? ml[1] : (c.y_label || 'y');
    add(g, svg('text', { x: (pl + W - pr) / 2, y: Hh - 4, 'text-anchor': 'middle' }, xl));
    add(g, svg('text', { x: 11, y: (pt + Hh - pb) / 2, transform: 'rotate(-90 11 ' + (pt + Hh - pb) / 2 + ')', 'text-anchor': 'middle' }, yl + (log ? ' (log)' : '')));
    const line = function (P, cls) {
      const q = P.filter(function (p) { return p[0] >= x0 && p[0] <= x1 && (!log || p[1] > 0); });
      if (q.length < 2) return null;
      return svg('polyline', { class: cls, points: q.map(function (p) { return sx(p[0]).toFixed(1) + ',' + sy(p[1]).toFixed(1); }).join(' ') });
    };
    const step = Math.max(1, Math.floor(M.length / 300));
    M.forEach(function (p, i) { if (i % step === 0 && (!log || p[1] > 0)) add(g, svg('circle', { class: 'cm', cx: sx(p[0]).toFixed(1), cy: sy(p[1]).toFixed(1), r: 1.9 })); });
    add(g, line(B, 'cb'), line(A, 'ca'));
    return g;
  }
  function calComparison(cid, name, c, rv) {
    const isVal = c.role === 'validate';
    const base = isVal ? 'validation.' + name : 'misfit.by_comparison.' + name;
    const mb = at(rv, base + '.before'), ma = at(rv, base + '.after');
    const head = el('div', { class: 'pt' }, el('b', null, name),
      el('span', { class: 'pill ' + (isVal ? 'warn' : 'info') }, isVal ? 'held out: never fitted' : 'fitted'));
    const mis = el('div', { class: 'cmis' }, el('span', { class: 'muted' }, (c.metric || 'misfit') + ': '), cvNum(cid, base + '.before', mb, null, 3),
      el('span', { class: 'muted' }, ' before → '), cvNum(cid, base + '.after', ma, null, 3), el('span', { class: 'muted' }, ' after'),
      typeof mb === 'number' && typeof ma === 'number' ? el('span', { class: 'pill ' + (ma < mb ? 'ok' : ma === mb ? 'dim' : 'bad') }, ma === 0 && mb > 0 ? 'exact after fitting' : ma < mb ? (mb / ma >= 1.995 ? fmtNum(mb / ma, 3) + '× closer' : fmtNum(100 * (1 - ma / mb), 2) + ' % closer') : ma === mb ? 'unchanged' : fmtNum(ma / mb, 3) + '× further after fitting') : null);
    const who = el('div', { class: 'fed' }, el('span', null, 'Measured'), c.measured_run ? chip(c.measured_run, ' ' + ((rec(c.measured_run) || {}).instrument || '')) : el('span', { class: 'muted' }, c.measured_label || ''),
      el('span', null, 'before'), c.before_run ? chip(c.before_run) : el('span', { class: 'muted' }, '-'),
      el('span', null, 'after'), c.after_run ? chip(c.after_run) : el('span', { class: 'muted' }, '-'));
    if (c.scalar) {
      return el('div', { class: 'plot cplot' }, head, el('div', { class: 'cscalar' },
        el('div', null, el('div', { class: 'l' }, 'measured'), el('div', { class: 'x mono' }, fmtNum(c.measured && c.measured[0], 5))),
        el('div', null, el('div', { class: 'l' }, 'before'), el('div', { class: 'x mono' }, fmtNum(c.before, 5))),
        el('div', null, el('div', { class: 'l' }, 'after'), el('div', { class: 'x mono' }, fmtNum(c.after, 5)))), mis, who);
    }
    return el('div', { class: 'plot cplot' }, head, calPlot(cid, name, c),
      el('div', { class: 'clegend' }, el('span', null, el('i', { class: 'm' }), 'measured'), el('span', null, el('i', { class: 'b' }), 'model before fitting'), el('span', null, el('i', { class: 'a' }), 'model after fitting')),
      mis, who);
  }
  function profilePlot(cid, name, p, limit) {
    const pr = (p.profile || []).filter(function (q) { return typeof q.misfit === 'number'; });
    if (pr.length < 2) return null;
    const W = 520, Hh = 200, pl = 50, pr_ = 10, pt = 10, pb = 26;
    const xs = pr.map(function (q) { return q.value; }).concat([p.value]), ys = pr.map(function (q) { return q.misfit; }).concat([limit / ((D.runs[cid].values || {}).band_factor || 1.1), limit]);
    const lg = !!p.log;
    const tx = function (x) { return lg ? Math.log(x) : x; };
    let x0 = Math.min.apply(null, xs.map(tx)), x1 = Math.max.apply(null, xs.map(tx)), y0 = 0, y1 = Math.max.apply(null, ys) * 1.08;
    if (!(x1 > x0)) x1 = x0 + 1;
    const sx = function (x) { return pl + (tx(x) - x0) / (x1 - x0) * (W - pl - pr_); }, sy = function (y) { return pt + (1 - (y - y0) / (y1 - y0)) * (Hh - pt - pb); };
    const g = svg('svg', { viewBox: '0 0 ' + W + ' ' + Hh, role: 'img', 'aria-label': 'profile of ' + name });
    const b = p.band || [];
    if (typeof b[0] === 'number' && typeof b[1] === 'number') add(g, svg('rect', { class: 'band', x: sx(b[0]), y: pt, width: Math.max(sx(b[1]) - sx(b[0]), 1), height: Hh - pt - pb }));
    add(g, svg('line', { class: 'bandl', x1: pl, x2: W - pr_, y1: sy(limit), y2: sy(limit) }));
    const all = pr.concat([{ value: p.value, misfit: limit / ((D.runs[cid].values || {}).band_factor || 1.1) }]).sort(function (a, c) { return a.value - c.value; });
    add(g, svg('polyline', { class: 'ca', points: all.map(function (q) { return sx(q.value).toFixed(1) + ',' + sy(q.misfit).toFixed(1); }).join(' ') }));
    all.forEach(function (q) { add(g, svg('circle', { class: 'cm', cx: sx(q.value).toFixed(1), cy: sy(q.misfit).toFixed(1), r: 2.6 }, svg('title', {}, name + ' = ' + fmtNum(q.value, 5) + ': misfit ' + fmtNum(q.misfit, 4)))); });
    add(g, svg('text', { x: pl, y: Hh - 6 }, fmtNum(Math.min.apply(null, xs), 3)), svg('text', { x: W - pr_, y: Hh - 6, 'text-anchor': 'end' }, fmtNum(Math.max.apply(null, xs), 3)),
      svg('text', { x: pl - 4, y: sy(limit) + 3, 'text-anchor': 'end' }, fmtNum(limit, 3)));
    return el('div', { class: 'plot cplot' }, el('div', { class: 'pt' }, el('b', null, 'Profile of ' + name), el('span', null, 'misfit, the others re-fitted at each point; the band shaded, its limit dashed')), g);
  }
  function calSection(cid) {
    const r = RUNS[cid], v = r.values || {}, m = v.misfit || {}, ps = v.parameters || {}, curves = v.curves || {};
    const box = el('div', { class: 'cal', id: 'cal-' + cid });
    const nVal = Object.keys(v.validation || {}).length;
    add(box, el('div', { class: 'kicker' }, 'Calibration · ', chip(cid, ' ' + (r.of || ''))),
      el('h2', null, 'Predicted against measured: the misfit went from ', cvNum(cid, 'misfit.before', m.before, null, 3), ' to ', cvNum(cid, 'misfit.after', m.after, null, 3)),
      el('p', { class: 'lead' }, 'The inputs of ', el('b', null, r.of || 'the instrument'), ' that nobody could know from the drawing were fitted, by the lab, to measurements. "Before" is the model with its inputs as they stood before this fit' + (r.inputs && r.inputs.base && Object.keys(r.inputs.base).some(function (k) { return /^@r\d+:/.test(String(r.inputs.base[k])); }) ? ' (some taken from earlier runs: see "Where it came from" in its receipt)' : '') + '; "after" is the model with the fitted values. Every trial is an ordinary journalled run of ',
        el('b', null, r.of || ''), ' in this study (', cvNum(cid, 'runs', v.runs, null, 4), ' runs of the ', cvNum(cid, 'max_runs', v.max_runs, null, 4), ' the lab allowed; ' + ((v.search || {}).converged ? 'the search converged' : 'the search stopped: ' + ((v.search || {}).stopped || '?')) + '). ' +
        (nVal ? 'The ' + plural(nVal, 'comparison') + ' marked "held out" were never fitted: they show whether the fit holds on data it did not see.' : 'No held-out comparison was given.')));
    // In the spec's order.
    const order = ((r.inputs || {}).compare || []).concat((r.inputs || {}).validate || []).map(function (c, k) { return c.name; });
    const rank = function (k) { const i = order.indexOf(k); return i < 0 ? 1e9 : i; };
    const keys = Object.keys(curves).sort(function (a, b) { return rank(a) - rank(b) || (a < b ? -1 : 1); });
    const fitN = keys.filter(function (k) { return curves[k].role !== 'validate'; }), valN = keys.filter(function (k) { return curves[k].role === 'validate'; });
    add(box, el('div', { class: 'plots cplots' }, fitN.map(function (k) { return calComparison(cid, k, curves[k], v); })));
    if (valN.length) add(box, el('h3', { class: 'sub3' }, 'Held out: never fitted'), el('div', { class: 'plots cplots' }, valN.map(function (k) { return calComparison(cid, k, curves[k], v); })));
    // The fitted values.
    const names = Object.keys(ps);
    const badCor = (v.correlations || []).some(function (c) { return !(Math.abs(c.rho) <= 1); });
    add(box, el('h3', { class: 'sub3' }, 'The fitted values and their bands'),
      el('p', { class: 'tech' }, 'A band is where the misfit stays within ' + fmtNum(v.band_factor || 1.1, 3) + ' times its minimum: a slice moves one input with the others held at the fit (it understates a band when inputs trade off); a profile re-fits the others at each point. A band that never closes is a range the data cannot pin.'),
      el('div', { class: 'tscroll' }, el('table', { class: 't ctab' },
        el('thead', null, el('tr', null, ['Input', 'Before', 'Fitted', 'Band', 'By', 'Bounds', ''].map(function (h) { return el('th', null, h); }))),
        el('tbody', null, names.map(function (n) {
          const p = ps[n], b = p.band || [], cl = p.band_closed || [true, true];
          const flags = [];
          if (p.at_bound) flags.push(el('span', { class: 'pill bad' }, 'at a bound'));
          if (!cl[0] || !cl[1]) flags.push(el('span', { class: 'pill warn' }, !cl[0] && !cl[1] ? 'not pinned' : 'open on the ' + (!cl[0] ? 'low' : 'high') + ' side'));
          if (p.kind === 'scale') flags.push(el('span', { class: 'pill dim', title: 'multiplies the model curve of ' + (p.comparisons || []).join(', ') }, 'a factor on the model'));
          if (!badCor && typeof p.widening === 'number' && p.widening > 1.5 && p.band_from === 'slice') flags.push(el('span', { class: 'pill warn', title: 'from the misfit\'s curvature: with the other inputs free the band would be this much wider' }, '×' + fmtNum(p.widening, 2) + ' wider if re-fitted'));
          return el('tr', null, el('td', null, el('code', null, n)), el('td', null, cvNum(cid, 'parameters.' + n + '.before', p.before, null, 4)),
            el('td', null, cvNum(cid, 'fitted.' + n, (v.fitted || {})[n], null, 5)),
            el('td', null, cvNum(cid, 'parameters.' + n + '.band.0', b[0], null, 5), el('span', { class: 'muted' }, ' to '), cvNum(cid, 'parameters.' + n + '.band.1', b[1], null, 5)),
            el('td', null, p.band_from || ''), el('td', { class: 'muted' }, fmtNum(p.min, 3) + ' – ' + fmtNum(p.max, 3) + (p.log ? ' (log)' : '')), el('td', null, el('span', { class: 'flags' }, flags)));
        })))));
    const prof = names.filter(function (n) { return (ps[n].profile || []).length; });
    if (prof.length) add(box, el('div', { class: 'plots cplots' }, prof.map(function (n) { return profilePlot(cid, n, ps[n], (m.after || 0) * (v.band_factor || 1.1)); })));
    prof.forEach(function (n) {
      const pr = (ps[n].profile || []).filter(function (q) { return typeof q.misfit === 'number'; });
      if (pr.length < 2) return;
      const lo = pr[0], hi = pr[pr.length - 1];
      const moved = Object.keys(lo.others || {}).filter(function (k) { const a = lo.others[k], c = hi.others[k]; return typeof a === 'number' && typeof c === 'number' && Math.abs(c - a) > 0.05 * Math.max(Math.abs(a), Math.abs(c)); });
      if (moved.length) add(box, el('p', { class: 'tech' }, 'Along the profile of ' + n + ' (' + fmtNum(lo.value, 3) + ' to ' + fmtNum(hi.value, 3) + '), the re-fitted inputs move: ' + moved.map(function (k) { return k + ' ' + fmtNum(lo.others[k], 3) + ' → ' + fmtNum(hi.others[k], 3); }).join(', ') + '. They trade off.'));
    });
    // A correlation outside [-1, 1] means the curvature was not a bowl (a kernel before the
    // positive-definite check recorded it anyway): the page says so instead of showing trade-offs.
    const cor = badCor ? [] : (v.correlations || []).filter(function (c) { return Math.abs(c.rho) >= 0.5; });
    if (badCor) add(box, el('p', { class: 'tech cbad' }, el('span', { class: 'pill warn' }, 'curvature not a bowl'), ' The misfit\'s curvature at the fit is not positive definite (its recorded correlations reach ' + fmtNum(Math.max.apply(null, v.correlations.map(function (c) { return Math.abs(c.rho); })), 3) + ', and a correlation cannot exceed 1): the fit sits in a flat or noisy valley, not at a clean minimum. The correlations, the "wider if re-fitted" factors and the trade-off warnings drawn from them are not meaningful; the slice bands understate how far each input can move with the others re-fitted. This record was made before the kernel checked for this.'));
    else if (cor.length) add(box, el('p', { class: 'tech' }, 'From the misfit\'s curvature at the fit: ' + cor.map(function (c) { return c.a + ' and ' + c.b + ' correlate ' + fmtNum(c.rho, 2); }).join('; ') + '.'));
    const w = (v.warnings || []).filter(function (x) { return !(badCor && / trade off \(correlation /.test(x)); });
    if (w.length) add(box, el('ul', { class: 'warnings cwarn' }, w.map(function (x) { return el('li', null, x); })));
    const best = v.best_runs || {};
    add(box, el('div', { class: 'fed' }, el('span', null, 'Best runs'), Object.keys(best).map(function (k) { return chip(best[k], ' ' + k); })),
      el('p', { class: 'tech' }, 'Search: ' + ((v.search || {}).method || '') + ', ' + plural((v.search || {}).iterations || 0, 'iteration') + ', ' + plural(v.trials || 0, 'trial') + ' (a trial whose runs were already made costs none)' + ((v.search || {}).starts ? ', ' + v.search.starts + ' seeded random starts (seed ' + v.search.seed + ')' : '') + '. Files: predicted_vs_measured.csv, trials.csv, plot.svg (invntr file ' + cid + ' …).'));
    return box;
  }
  if (CALS.length) {
    calSec = el('section', { class: 'wrap calib bench-calibration', id: 'calibration' });
    CALS.forEach(function (id) { add(calSec, calSection(id)); });
    add(app, calSec);
  }

  // ---------------------------------------------------------------------------------------------
  // The narrative (Markdown, rendered here; HTML in it is shown as text)

  function inline(s) {
    // Code spans first, so nothing inside them is touched.
    const codes = [];
    s = s.replace(/`([^`]+)`/g, function (_, c) { codes.push(c); return '\u0000' + (codes.length - 1) + '\u0000'; });
    s = esc(s);
    s = s.replace(/!\[([^\]]*)\]\(\s*(&lt;[^)]*&gt;|[^)\s]+)(?:\s+&quot;[^)]*&quot;)?\s*\)/g, function (_, alt, src) {
      src = src.replace(/^&lt;|&gt;$/g, '');
      const img = D.narrative && D.narrative.images ? D.narrative.images[src.replace(/&amp;/g, '&')] : null;
      return img ? '<img alt="' + alt + '" src="' + img + '">' : '<span class="inert" title="image not embedded: ' + src + '">[' + (alt || 'image') + ']</span>';
    });
    s = s.replace(/\[([^\]]+)\]\(\s*([^)\s]+)(?:\s+&quot;[^)]*&quot;)?\s*\)/g, function (_, t, href) {
      if (/^https?:\/\//.test(href)) return '<a href="' + href + '" target="_blank" rel="noopener noreferrer">' + t + '</a>';
      if (href[0] === '#') return '<span class="inert" title="a heading of the original file">' + t + '</span>';
      return '<span class="inert" title="a file beside the dossier, not part of this page: ' + href + '">' + t + '</span>';
    });
    s = s.replace(/\*\*([^*]+)\*\*/g, '<b>$1</b>').replace(/__([^_]+)__/g, '<b>$1</b>');
    s = s.replace(/(^|[^*\w])\*([^*\s][^*]*?)\*(?!\*)/g, '$1<i>$2</i>').replace(/(^|[^\w])_([^_\s][^_]*?)_(?!\w)/g, '$1<i>$2</i>');
    s = s.replace(/\u0000(\d+)\u0000/g, function (_, i) { return '<code>' + esc(codes[+i]) + '</code>'; });
    return runChips(s);
  }
  /** Run ids in text (outside tags) become chips; a range r1071-r1735 links both ends. */
  function runChips(html) {
    return html.split(/(<[^>]+>)/).map(function (part, i) {
      if (i % 2 === 1) return part;
      return part.replace(/\b(r\d{4,})\b/g, function (m) {
        return rec(m) ? '<span class="chip" role="button" tabindex="0" data-open="' + m + '">' + m + '</span>' : '<span class="chip plain" title="not in this lab\'s journal">' + m + '</span>';
      });
    }).join('');
  }
  function markdown(src) {
    const lines = src.replace(/\r\n?/g, '\n').split('\n');
    const out = [];
    let i = 0;
    function isTableSep(l) { return /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/.test(l); }
    function cells(l) { return l.trim().replace(/^\|/, '').replace(/\|$/, '').split(/(?<!\\)\|/).map(function (c) { return c.trim().replace(/\\\|/g, '|'); }); }
    while (i < lines.length) {
      const l = lines[i];
      if (/^\s*$/.test(l)) { i++; continue; }
      let m;
      if ((m = /^```/.exec(l))) {
        const buf = []; i++;
        while (i < lines.length && !/^```/.test(lines[i])) buf.push(lines[i++]);
        i++;
        out.push('<pre><code>' + esc(buf.join('\n')) + '</code></pre>');
        continue;
      }
      if ((m = /^(#{1,6})\s+(.*)$/.exec(l))) { const n = m[1].length; out.push('<h' + n + '>' + inline(m[2].replace(/\s*#+\s*$/, '')) + '</h' + n + '>'); i++; continue; }
      if (/^\s*(\*\s*\*\s*\*|-\s*-\s*-|_\s*_\s*_)[\s*_-]*$/.test(l)) { out.push('<hr>'); i++; continue; }
      if (/^\s*\|/.test(l) && i + 1 < lines.length && isTableSep(lines[i + 1])) {
        const head = cells(l); i += 2;
        const rows = [];
        while (i < lines.length && /^\s*\|/.test(lines[i])) rows.push(cells(lines[i++]));
        out.push('<div class="tbl"><table><thead><tr>' + head.map(function (c) { return '<th>' + inline(c) + '</th>'; }).join('') + '</tr></thead><tbody>' +
          rows.map(function (r) { return '<tr>' + r.map(function (c) { return '<td>' + inline(c) + '</td>'; }).join('') + '</tr>'; }).join('') + '</tbody></table></div>');
        continue;
      }
      if (/^\s*>/.test(l)) {
        const buf = [];
        while (i < lines.length && /^\s*>/.test(lines[i])) buf.push(lines[i++].replace(/^\s*>\s?/, ''));
        out.push('<blockquote>' + markdown(buf.join('\n')) + '</blockquote>');
        continue;
      }
      if (/^\s*([-*+]|\d+[.)])\s+/.test(l)) {
        const ordered = /^\s*\d+[.)]/.test(l);
        const items = [];
        while (i < lines.length && (/^\s*([-*+]|\d+[.)])\s+/.test(lines[i]) || (/^\s{2,}\S/.test(lines[i]) && items.length))) {
          if (/^\s*([-*+]|\d+[.)])\s+/.test(lines[i])) items.push(lines[i].replace(/^\s*([-*+]|\d+[.)])\s+/, ''));
          else items[items.length - 1] += ' ' + lines[i].trim();
          i++;
        }
        const tag = ordered ? 'ol' : 'ul';
        out.push('<' + tag + '>' + items.map(function (t) { return '<li>' + inline(t) + '</li>'; }).join('') + '</' + tag + '>');
        continue;
      }
      const buf = [];
      while (i < lines.length && !/^\s*$/.test(lines[i]) && !/^(#{1,6})\s/.test(lines[i]) && !/^```/.test(lines[i]) && !/^\s*>/.test(lines[i]) &&
             !(/^\s*\|/.test(lines[i]) && i + 1 < lines.length && isTableSep(lines[i + 1])) && !(buf.length && /^\s*([-*+]|\d+[.)])\s+/.test(lines[i]))) buf.push(lines[i++]);
      out.push('<p>' + inline(buf.join(' ')) + '</p>');
    }
    return out.join('\n');
  }
  if (D.narrative && D.narrative.text) {
    const md = el('div', { class: 'md', html: markdown(D.narrative.text) });
    const box = el('div', { class: 'narr folded' }, md);
    const more = el('button', { class: 'btn more', onclick: function () { box.classList.remove('folded'); more.remove(); } }, 'Read the whole dossier');
    add(box, more);
    add(app, el('section', { class: 'wrap', id: 'dossier' },
      el('h2', null, 'The dossier'),
      el('p', { class: 'lead' }, 'Written by the designer' + (D.narrative.file ? ' (' + D.narrative.file + ')' : '') + '. Its prose is a person\'s summary; run ids in it open the journalled runs, and the cards below are read from the journal alone.'),
      box));
    if (H.dossier === 'open') { box.classList.remove('folded'); more.remove(); }
  }

  // ---------------------------------------------------------------------------------------------
  // The runs

  const runsSec = el('section', { class: 'wrap', id: 'runs' });
  add(app, runsSec);
  add(runsSec, el('h2', null, 'The runs, in the order they were made'),
    el('p', { class: 'lead' }, plural(sm.runs, 'run') + (sm.members ? ', and ' + sm.members + ' more folded under their ' + (sm.calibrations ? (sm.sweeps ? 'sweeps and calibrations' : 'calibrations') : 'sweeps') : '') + '. Runs that did not finish are kept, folded: a lab that hides its failures cannot be checked.'));
  const instCounts = {};
  D.study.top.forEach(function (id) { const r = RUNS[id]; if (r) { const k = instOf(r) || r.kind; instCounts[k] = (instCounts[k] || 0) + 1; } });
  const sel = el('select', { 'aria-label': 'instrument', onchange: function () { S.inst = sel.value; applyFilter(); } },
    el('option', { value: '' }, 'Every instrument'),
    Object.keys(instCounts).sort().map(function (k) { return el('option', { value: k }, k + ' (' + instCounts[k] + ')'); }));
  const search = el('input', { type: 'search', placeholder: 'Search runs: id, title, instrument, result…', oninput: function () { S.filter = search.value.toLowerCase(); applyFilter(); } });
  const failedBox = el('input', { type: 'checkbox', onchange: function () { S.failed = failedBox.checked; applyFilter(); } });
  const count = el('span', { class: 'count' });
  add(runsSec, el('div', { class: 'filters' }, search, sel, notOk ? el('label', null, failedBox, 'open the ' + plural(notOk, 'run') + ' that did not finish') : null, count));
  const cards = el('div', { class: 'cards' });
  add(runsSec, cards);

  function keyGrid(r) {
    const d = r.display || {};
    const keys = d.keys || [];
    if (!keys.length) return null;
    return el('div', { class: 'keys' }, keys.map(function (k) {
      return el('div', { class: 'key' }, el('div', { class: 'l' }, k.label),
        el('div', { class: 'x' }, k.num ? numEl(r.id, k.path, k.text, k.unit) : el('span', null, k.text, k.unit ? el('span', { class: 'u' }, k.unit) : null)));
    }));
  }
  function tables(r) {
    const d = r.display || {};
    return (d.tables || []).map(function (t) {
      const isHero = r.id === sceneRun;
      return el('div', null, el('div', { class: 'ttitle' }, t.title || ''),
        el('div', { class: 'tscroll' }, el('table', { class: 't' },
          el('thead', null, el('tr', null, el('th', null, t.row || ''), t.columns.map(function (c) { return el('th', null, c); }))),
          el('tbody', null, t.rows.map(function (row) {
            const tr = el('tr', { class: row.bad ? 'bad' : '' }, el('td', null, row.name), row.cells.map(function (c) {
              return el('td', null, c.length > 1 ? numEl(r.id, c[1], c[0]) : c[0]);
            }));
            if (r.scene) {
              tr.addEventListener('mouseenter', function () { if (viewer && sceneRun === r.id) viewer.highlight(row.name); });
              tr.addEventListener('mouseleave', function () { if (viewer && sceneRun === r.id) viewer.highlight(null); });
            }
            return tr;
          })))));
    });
  }
  function readingsList(r) {
    const list = r.readings || [];
    if (!list.length) return null;
    const box = el('div', { class: 'readings' });
    let built = false;
    const det = el('details', { class: 'fold', ontoggle: function () {
      if (!det.open || built) return;
      built = true;
      list.forEach(function (x) {
        const p = x[0], ut = UT[x[1]] || [], unit = ut[0];
        const v = at(r.values, p);
        let shown;
        if (x[2]) shown = el('span', { class: 'muted' }, x[2].n + ' numbers, ' + fmtNum(x[2].min, 4) + ' to ' + fmtNum(x[2].max, 4) + (unit ? ' ' + unit : ''));
        else shown = numEl(r.id, p, fmtNum(v, 6) + (unit && unit !== '1' ? ' ' + unit : ''));
        add(box, el('div', null, el('span', { class: 'p', title: p }, p), shown));
      });
    } }, el('summary', null, 'Every reading (' + list.length + (list.length >= 400 ? ', the first 400' : '') + ')'), box);
    return det;
  }
  function inputsFold(r) {
    const det = el('details', { class: 'fold' }, el('summary', null, 'Every input, as journalled'));
    let built = false;
    det.addEventListener('toggle', function () { if (det.open && !built) { built = true; add(det, el('pre', { class: 'json' }, JSON.stringify(r.inputs, null, 2).slice(0, 60000))); } });
    return det;
  }
  function badges(r) {
    const out = [];
    const st = staleWords(r); if (st) out.push(el('span', { class: 'pill ' + st.cls, title: st.plain }, st.short));
    const t = trustWords(trustOf(r)); if (t) out.push(el('span', { class: 'pill ' + t.cls, title: t.plain }, t.short));
    if (r.kind !== 'sweep' && r.kind !== 'calibration') { const rw = replayWords(r); out.push(el('span', { class: 'pill ' + rw.cls, title: rw.plain }, rw.short)); }
    if (r.kind !== 'sweep' && r.kind !== 'calibration') { const sb = sandboxWords(r); out.push(el('span', { class: 'pill ' + sb.cls, title: sb.plain }, sb.short)); }
    return out;
  }
  function fedBy(r) {
    const ups = (r.upstream || []).filter(function (e) { return e.kind !== 'member' && e.kind !== 'trial'; });
    if (!ups.length) return null;
    const by = {};
    ups.forEach(function (e) { (by[e.from] = by[e.from] || []).push(e); });
    return el('div', { class: 'fed' }, el('span', null, 'Fed by'), Object.keys(by).map(function (f) {
      const es = by[f], fr = rec(f);
      const what = es[0].kind === 'base' ? 'base inputs' : es[0].kind === 'replay' ? 'replays it' : es.length + (es[0].kind === 'file' ? ' file' : ' reading') + (es.length > 1 ? 's' : '');
      return chip(f, ' ' + (fr ? instOf(fr) || fr.kind : '') + ' · ' + what);
    }));
  }
  function scenePill(r) {
    if (!r.scene) return null;
    const sc = (D.scenes || {})[r.scene];
    if (sc && sc.embedded) return el('button', { class: 'btn', onclick: function () { showScene(r.id); hero.scrollIntoView({ behavior: 'smooth' }); } }, 'View in 3D');
    return el('button', { class: 'btn', disabled: true, title: 'left out of this page to keep it under its size budget' }, '3D left out (' + bytes(sc ? sc.bytes : 0) + ')');
  }
  function headOf(r) {
    const n = D.study.top.indexOf(r.id);
    return el('div', null,
      el('div', { class: 'head' }, chip(r.id), el('h3', null, r.title || r.id),
        el('span', { class: 'meta' }, (instOf(r) || r.kind) + (r.version ? ' ' + (r.kind === 'sweep' ? r.swept_version || '' : r.kind === 'calibration' ? r.calibrated_version || '' : r.version) : '') + ' · ' + date(r.time, true) + (r.duration_s ? ' · ' + dur(r.duration_s) : '') + (n >= 0 ? ' · #' + (n + 1) : ''))),
      r.subtitle ? el('div', { class: 'sub' }, r.subtitle) : null);
  }
  function runCard(r) {
    if (r.status !== 'ok') {
      const c = el('div', { class: 'card collapsed', id: 'card-' + r.id, 'data-failed': '1' }, headOf(r),
        el('div', { class: 'err' }, r.status + ': ' + (r.error || '')), r.hint ? el('div', { class: 'hint' }, 'Hint: ' + r.hint) : null, inputsFold(r));
      return c;
    }
    if (r.kind === 'sweep') return sweepCard(r);
    if (r.kind === 'calibration') return calCard(r);
    const d = r.display || {};
    const c = el('div', { class: 'card', id: 'card-' + r.id }, headOf(r));
    if (d.verdict) {
      add(c, el('div', { class: 'verdict' + (d.verdict.ok ? '' : ' fail') }, el('span', { class: 'mark' }), el('span', null, d.verdict.head)));
      if ((d.verdict.warnings || []).length) add(c, el('ul', { class: 'warnings' }, d.verdict.warnings.slice(0, 6).map(function (w) { return el('li', null, w); })));
    } else if (r.line) add(c, el('div', { class: 'verdict' }, el('span', { class: 'mark' }), el('span', null, r.line)));
    add(c, keyGrid(r));
    if (!(d.keys || []).length && r.readings && r.readings.length) {
      // No present block: the first plain readings, as the report shows them.
      add(c, el('div', { class: 'keys' }, r.readings.filter(function (x) { return !x[2]; }).slice(0, 8).map(function (x) {
        const ut = UT[x[1]] || []; const v = at(r.values, x[0]);
        return el('div', { class: 'key' }, el('div', { class: 'l' }, x[0]), el('div', { class: 'x' }, numEl(r.id, x[0], fmtNum(v, 5), ut[0] && ut[0] !== '1' ? ut[0] : null)));
      })));
    }
    add(c, fedBy(r));
    add(c, el('div', { class: 'badges' }, badges(r), scenePill(r)));
    const tb = tables(r);
    if (tb.length) add(c, el('details', { class: 'fold', open: tb.length === 1 && (d.tables[0].rows || []).length <= 8 ? true : null }, el('summary', null, 'Tables (' + tb.length + ')'), tb));
    add(c, readingsList(r), inputsFold(r));
    return c;
  }

  // Sweeps: one card, members folded; a histogram of each reading with its criterion, and the
  // reading against each varied input.
  function valuesOf(cell) { if (typeof cell === 'number') return [cell]; if (Array.isArray(cell)) return cell.filter(function (x) { return typeof x === 'number'; }); return []; }
  function critFor(r, pat) { const c = r.values.criterion; if (!c) return null; return (c.within || []).find(function (w) { return w.path === pat; }) || null; }
  function svg(tag, attrs) { const e = document.createElementNS('http://www.w3.org/2000/svg', tag); for (const k in attrs) e.setAttribute(k, attrs[k]); for (let i = 2; i < arguments.length; i++) add(e, arguments[i]); return e; }
  function patUnit(rows, pat) {
    for (let i = 0; i < rows.length; i++) {
      const m = RUNS[rows[i][0]];
      if (!m || m.status !== 'ok') continue;
      const concrete = pat.indexOf('*') < 0 ? pat : null;
      if (concrete) {
        const ent = (m.readings || []).find(function (x) { return x[0] === concrete; });
        const ut = ent ? UT[ent[1]] || [] : [];
        if (ut[0] && ut[0] !== '1') return ut[0];
        const st = statedUnit(m.values || {}, concrete);
        return st ? st[0] : '';
      }
      const re = new RegExp('^' + pat.split('.').map(function (x) { return x === '*' ? '[^.]+' : x.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'); }).join('\\.') + '$');
      const ent = (m.readings || []).find(function (x) { return re.test(x[0]); });
      const ut = ent ? UT[ent[1]] || [] : [];
      return ut[0] && ut[0] !== '1' ? ut[0] : '';
    }
    return '';
  }
  /** An axis label: with an SI prefix when the unit takes one. */
  function tick(x, unit) { const e = eng(x, unit, 4); return e ? e[0] + ' ' + e[1] : fmtNum(x, 4) + (unit && unit !== '1' ? ' ' + unit : ''); }
  function histogram(r, pat, rows) {
    const xs = [];
    rows.forEach(function (row) { valuesOf(row[1][pat]).forEach(function (x) { if (isFinite(x)) xs.push(x); }); });
    if (!xs.length) return null;
    const W = 320, Hh = 130, padL = 6, padB = 20;
    let lo = Math.min.apply(null, xs), hi = Math.max.apply(null, xs);
    const cr = critFor(r, pat);
    if (cr) { if (typeof cr.min === 'number') lo = Math.min(lo, cr.min); if (typeof cr.max === 'number') hi = Math.max(hi, cr.max); }
    if (!(hi > lo)) { hi = lo + Math.abs(lo || 1) * 1e-6; }
    const nb = Math.min(24, Math.max(6, Math.round(Math.sqrt(xs.length) * 1.6)));
    const cnt = new Array(nb).fill(0);
    xs.forEach(function (x) { cnt[Math.min(nb - 1, Math.floor((x - lo) / (hi - lo) * nb))]++; });
    const top = Math.max.apply(null, cnt);
    const sx = function (x) { return padL + (x - lo) / (hi - lo) * (W - 2 * padL); };
    const g = svg('svg', { viewBox: '0 0 ' + W + ' ' + Hh, role: 'img', 'aria-label': 'histogram of ' + pat });
    if (cr) {
      const a = sx(typeof cr.min === 'number' ? cr.min : lo), b = sx(typeof cr.max === 'number' ? cr.max : hi);
      add(g, svg('rect', { class: 'band', x: a, y: 0, width: Math.max(b - a, 1), height: Hh - padB }));
      if (typeof cr.min === 'number') add(g, svg('line', { class: 'bandl', x1: a, x2: a, y1: 0, y2: Hh - padB }));
      if (typeof cr.max === 'number') add(g, svg('line', { class: 'bandl', x1: b, x2: b, y1: 0, y2: Hh - padB }));
    }
    for (let i = 0; i < nb; i++) {
      if (!cnt[i]) continue;
      const x0 = padL + i / nb * (W - 2 * padL), bw = (W - 2 * padL) / nb;
      const mid = lo + (i + 0.5) / nb * (hi - lo);
      const inside = !cr || ((typeof cr.min !== 'number' || mid >= cr.min) && (typeof cr.max !== 'number' || mid <= cr.max));
      const hgt = cnt[i] / top * (Hh - padB - 8);
      add(g, svg('rect', { class: 'bar' + (inside ? '' : ' out'), x: x0 + 0.6, y: Hh - padB - hgt, width: Math.max(bw - 1.2, 0.8), height: hgt }, svg('title', {}, fmtNum(lo + i / nb * (hi - lo), 4) + ' to ' + fmtNum(lo + (i + 1) / nb * (hi - lo), 4) + ': ' + cnt[i])));
    }
    const unit = patUnit(rows, pat);
    add(g, svg('line', { class: 'ax', x1: padL, x2: W - padL, y1: Hh - padB, y2: Hh - padB }));
    add(g, svg('text', { x: padL, y: Hh - 5 }, tick(lo, unit)), svg('text', { x: W - padL, y: Hh - 5, 'text-anchor': 'end' }, tick(hi, unit)));
    const st = (r.values.stats || {})[pat] || {};
    const sn = function (k) { return st[k] !== undefined ? numEl(r.id, 'stats.' + pat + '.' + k, tick(st[k], unit), null, unit) : '-'; };
    return el('div', { class: 'plot' }, el('div', { class: 'pt' }, el('b', null, pat), el('span', null, xs.length + ' values' + (unit ? ' · ' + unit : ''))), g,
      el('div', { class: 'pt' }, el('span', null, '5 %: ', sn('p5')), el('span', null, 'median: ', sn('p50')), el('span', null, '95 %: ', sn('p95'))));
  }
  function scatter(r, pat, inp, rows) {
    const pts = [];
    rows.forEach(function (row) { const x = row[1][inp]; if (typeof x !== 'number') return; valuesOf(row[1][pat]).forEach(function (y) { pts.push([x, y, row[0], row[1].meets]); }); });
    if (pts.length < 2) return null;
    const W = 320, Hh = 150, pl = 8, pb = 20, pt = 8;
    let x0 = Infinity, x1 = -Infinity, y0 = Infinity, y1 = -Infinity;
    pts.forEach(function (p) { x0 = Math.min(x0, p[0]); x1 = Math.max(x1, p[0]); y0 = Math.min(y0, p[1]); y1 = Math.max(y1, p[1]); });
    const cr = critFor(r, pat);
    if (cr) { if (typeof cr.min === 'number') y0 = Math.min(y0, cr.min); if (typeof cr.max === 'number') y1 = Math.max(y1, cr.max); }
    if (!(x1 > x0)) x1 = x0 + 1; if (!(y1 > y0)) y1 = y0 + Math.abs(y0 || 1) * 1e-6;
    const sx = function (x) { return pl + (x - x0) / (x1 - x0) * (W - 2 * pl); };
    const sy = function (y) { return pt + (1 - (y - y0) / (y1 - y0)) * (Hh - pb - pt); };
    const g = svg('svg', { viewBox: '0 0 ' + W + ' ' + Hh, role: 'img', 'aria-label': pat + ' against ' + inp });
    if (cr) {
      const a = sy(typeof cr.max === 'number' ? cr.max : y1), b = sy(typeof cr.min === 'number' ? cr.min : y0);
      add(g, svg('rect', { class: 'band', x: pl, y: a, width: W - 2 * pl, height: Math.max(b - a, 1) }));
    }
    add(g, svg('line', { class: 'ax', x1: pl, x2: W - pl, y1: Hh - pb, y2: Hh - pb }));
    const unit = patUnit(rows, pat);
    const grid = (r.inputs.grid || {})[inp] && !Object.keys(r.inputs.random || {}).length && (r.values.varied || []).length === 1;
    if (grid) {
      // A one-input grid is a curve: its points joined in input order.
      const line = pts.slice().sort(function (a, b) { return a[0] - b[0]; });
      add(g, svg('polyline', { points: line.map(function (p) { return sx(p[0]) + ',' + sy(p[1]); }).join(' '), fill: 'none', stroke: 'var(--accent)', 'stroke-width': 1.4, opacity: 0.55 }));
    }
    const rad = pts.length > 150 ? 2.4 : 3.6;
    pts.forEach(function (p) {
      const d = svg('circle', { class: 'dot' + (p[3] === false ? ' out' : ''), cx: sx(p[0]), cy: sy(p[1]), r: rad }, svg('title', {}, p[2] + ': ' + inp + ' = ' + fmtNum(p[0], 5) + ', ' + pat + ' = ' + fmtNum(p[1], 5)));
      d.addEventListener('click', function () { openReceipt(p[2], pat.indexOf('*') >= 0 ? null : pat); });
      add(g, d);
    });
    add(g, svg('text', { x: pl, y: Hh - 5 }, fmtNum(x0, 4)), svg('text', { x: W - pl, y: Hh - 5, 'text-anchor': 'end' }, fmtNum(x1, 4)),
      svg('text', { x: pl + 2, y: pt + 9 }, tick(y1, unit)), svg('text', { x: pl + 2, y: Hh - pb - 4 }, tick(y0, unit)));
    return el('div', { class: 'plot' }, el('div', { class: 'pt' }, el('b', null, pat), el('span', null, 'against ', el('b', null, inp))), g);
  }
  function sweepCard(r) {
    const v = r.values || {};
    const c = el('div', { class: 'card sweep', id: 'card-' + r.id }, headOf(r));
    const spec = r.inputs || {};
    const varied = v.varied || [];
    const collected = v.collected || [];
    const vd = varied.map(function (p) {
      const g = (spec.grid || {})[p], d = (spec.random || {})[p];
      if (g) return p + ': a grid of ' + (Array.isArray(g) ? g.length + ' values, ' + fmtNum(Math.min.apply(null, g.filter(Number.isFinite)), 4) + ' to ' + fmtNum(Math.max.apply(null, g.filter(Number.isFinite)), 4) : g.n + ' values from ' + fmtNum(g.from, 4) + ' to ' + fmtNum(g.to, 4));
      if (d && d.uniform) return p + ': uniform between ' + fmtNum(d.uniform[0], 5) + ' and ' + fmtNum(d.uniform[1], 5);
      if (d && d.normal) return p + ': normal, mean ' + fmtNum(d.normal[0], 5) + ', standard deviation ' + fmtNum(d.normal[1], 4);
      return p;
    });
    add(c, el('div', { class: 'verdict' + (v.failed ? ' fail' : '') }, el('span', { class: 'mark' }),
      el('span', null, numEl(r.id, 'completed', String(v.completed)), ' of ', numEl(r.id, 'members', String(v.members)), ' members finished', v.failed ? ' (' + v.failed + ' did not; they are counted, not dropped)' : '', '. Varied: ' + vd.join('; ') + (spec.random && Object.keys(spec.random).length ? ' (seed ' + spec.seed + ')' : '') + '.')));
    if (spec.base_run) add(c, el('div', { class: 'fed' }, el('span', null, 'Base inputs from'), chip(spec.base_run, ' ' + ((rec(spec.base_run) || {}).instrument || ''))));
    const cr = v.criterion;
    if (cr) {
      const w = (cr.within || []).map(function (x) { return (typeof x.min === 'number' ? fmtNum(x.min, 6) + ' ≤ ' : '') + x.path + (typeof x.max === 'number' ? ' ≤ ' + fmtNum(x.max, 6) : ''); }).join(' and ');
      add(c, el('div', { class: 'plot', style: 'margin-top:12px' }, el('div', { class: 'frac' }, 'Criterion ', el('span', { class: 'mono' }, w), ': ',
        el('b', null, numEl(r.id, 'criterion.fraction', fmtNum(100 * (cr.fraction || 0), 3) + ' %')), ' of the finished members meet it (', String(cr.meeting), ' of ', String(cr.judged), '; 95 % interval ',
        numEl(r.id, 'criterion.fraction_ci95.0', fmtNum(100 * cr.fraction_ci95[0], 3)), '–', numEl(r.id, 'criterion.fraction_ci95.1', fmtNum(100 * cr.fraction_ci95[1], 3) + ' %'), ').')));
    }
    const rows = Object.keys(v.table || {}).map(function (k) { return [k, v.table[k]]; }).sort(function (a, b) { return (a[1].n || 0) - (b[1].n || 0); });
    const plots = el('div', { class: 'plots' });
    const many = collected.length * varied.length > 4;
    collected.forEach(function (pat) {
      add(plots, histogram(r, pat, rows));
      if (!many) varied.forEach(function (inp) { add(plots, scatter(r, pat, inp, rows)); });
    });
    add(c, plots);
    if (many) {
      // Many pairs: the spread first, each reading against each varied input one click away.
      const more = el('div', { class: 'plots' });
      const det = el('details', { class: 'fold' }, el('summary', null, 'Each reading against each varied input (' + collected.length * varied.length + ' plots)'), more);
      let built = false;
      det.addEventListener('toggle', function () {
        if (!det.open || built) return;
        built = true;
        collected.forEach(function (pat) { varied.forEach(function (inp) { add(more, scatter(r, pat, inp, rows)); }); });
      });
      add(c, det);
    }
    add(c, fedBy(r));
    add(c, el('div', { class: 'badges' }, badges(r)));
    // Members, folded.
    const det = el('details', { class: 'fold' }, el('summary', null, 'Every member (' + rows.length + ')'));
    let built = false;
    det.addEventListener('toggle', function () {
      if (!det.open || built) return;
      built = true;
      const cols = varied.concat(collected);
      const units = {};
      collected.forEach(function (cn) { units[cn] = patUnit(rows, cn); });
      add(det, el('div', { class: 'tscroll' }, el('table', { class: 't' },
        el('thead', null, el('tr', null, el('th', null, 'run'), el('th', null, 'n'), el('th', null, 'status'), cols.map(function (cn) { return el('th', null, cn); }), cr ? el('th', null, 'meets') : null)),
        el('tbody', null, rows.map(function (row) {
          const m = row[1];
          return el('tr', null, el('td', null, chip(row[0])), el('td', null, String(m.n)), el('td', null, m.status),
            cols.map(function (cn) {
              const x = m[cn];
              if (typeof x === 'number' && RUNS[row[0]] && collected.indexOf(cn) >= 0 && cn.indexOf('*') < 0) return el('td', null, numEl(row[0], cn, fmtNum(x, 5), null, units[cn]));
              return el('td', null, Array.isArray(x) ? x.map(function (y) { return fmtNum(y, 5); }).join(', ') : typeof x === 'number' ? fmtNum(x, 5) : x === undefined || x === null ? '-' : String(x));
            }), cr ? el('td', null, m.meets === true ? 'yes' : m.meets === false ? 'no' : '-') : null);
        })))));
    });
    add(c, det);
    return c;
  }


  function calCard(r) {
    const v = r.values || {}, m = v.misfit || {};
    const c = el('div', { class: 'card calcard', id: 'card-' + r.id }, headOf(r));
    add(c, el('div', { class: 'verdict' + (v.ok === false ? ' fail' : '') }, el('span', { class: 'mark' }),
      el('span', null, 'Misfit ', cvNum(r.id, 'misfit.before', m.before, null, 3), ' before fitting, ', cvNum(r.id, 'misfit.after', m.after, null, 3), ' after; ' + plural(v.runs || 0, 'trial run') + ' folded under it.')));
    add(c, el('div', { class: 'keys' }, Object.keys(v.fitted || {}).map(function (n) {
      return el('div', { class: 'key' }, el('div', { class: 'l' }, n), el('div', { class: 'x' }, cvNum(r.id, 'fitted.' + n, v.fitted[n], null, 5)));
    })));
    add(c, fedBy(r));
    add(c, el('div', { class: 'badges' }, badges(r), calSec ? el('button', { class: 'btn', onclick: function () { const t = document.getElementById('cal-' + r.id); if (t) t.scrollIntoView({ behavior: 'smooth' }); } }, 'Measured against predicted') : null));
    add(c, readingsList(r), inputsFold(r));
    return c;
  }

  const cardEls = [];
  D.study.top.forEach(function (id) {
    const r = RUNS[id];
    if (!r) return;
    const c = runCard(r);
    c._r = r;
    c._text = [r.id, r.title, r.subtitle, instOf(r), r.line, r.status].join(' ').toLowerCase();
    cardEls.push(c);
    add(cards, c);
  });
  function applyFilter() {
    let shown = 0;
    cardEls.forEach(function (c) {
      const r = c._r;
      const okInst = !S.inst || (instOf(r) || r.kind) === S.inst;
      const okText = !S.filter || c._text.indexOf(S.filter) >= 0;
      const vis = okInst && okText;
      c.classList.toggle('hide', !vis);
      if (vis) shown++;
      if (c.dataset.failed) c.querySelectorAll('details').forEach(function (d) { d.open = S.failed; });
    });
    count.textContent = shown + ' of ' + cardEls.length + ' shown' + (notOk ? ' · ' + notOk + ' did not finish, kept folded' : '');
  }
  applyFilter();

  // ---------------------------------------------------------------------------------------------
  // Footer

  const scenes = D.scenes || {};
  const sk = Object.keys(scenes);
  const left = sk.filter(function (h) { return !scenes[h].embedded; });
  const upstreamOnly = Object.keys(RUNS).filter(function (id) { return !RUNS[id].in_study; }).length;
  add(app, el('footer', { class: 'wrap' },
    el('p', null, 'Generated by invntr publish (kernel ' + D.kernel + ') on ' + D.generated.slice(0, 10) + ' from the lab\'s journal. The page carries ' + Object.keys(RUNS).length + ' journal records: the study\'s ' + D.study.runs.length + ' runs' + (upstreamOnly ? ' and ' + upstreamOnly + ' runs upstream of them, named in the dossier, tied to a claim or made by a reviewer' : '') + '; ' + Object.keys(STUBS).length + ' later runs they fed are named only.'),
    el('p', null, 'It makes no network requests: its data, scripts, styles and 3D scenes are inside this one file, and its content security policy forbids anything else. Scenes are embedded byte for byte (deflated), never simplified.'),
    sk.length ? el('p', null, (sk.length - left.length) + ' of ' + sk.length + ' 3D scenes embedded' + (left.length ? '; left out to keep the page small: ' + left.map(function (h) { return scenes[h].runs.slice(0, 3).join(', ') + (scenes[h].runs.length > 3 ? '…' : '') + ' (' + bytes(scenes[h].bytes) + ')'; }).join('; ') + '.' : '.')) : null,
    el('p', null, 'Paths under the owner\'s home folder are shown as ~. Hashes are SHA-256 of the files and of the instrument folders.')));

  // ---------------------------------------------------------------------------------------------
  // The receipt

  const scrim = el('div', { class: 'scrim', onclick: closeReceipt });
  const dBack = el('button', { class: 'btn', onclick: function () { S.stack.pop(); const p = S.stack.pop(); if (p) openReceipt(p[0], p[1]); else closeReceipt(); } }, 'Back');
  const dWhat = el('div', { class: 'what' }, 'Receipt');
  const dBody = el('div', { class: 'db' });
  const drawer = el('aside', { class: 'drawer', role: 'dialog', 'aria-label': 'Receipt' },
    el('div', { class: 'dh' }, dBack, dWhat, el('button', { class: 'btn', onclick: closeReceipt }, 'Close')), dBody);
  add(document.body, scrim); add(document.body, drawer);
  document.addEventListener('keydown', function (e) { if (e.key === 'Escape') closeReceipt(); });
  let picked = null;
  function closeReceipt() {
    drawer.classList.remove('on'); scrim.classList.remove('on'); S.stack = [];
    if (picked) picked.classList.remove('picked');
    writeHash(Object.assign({}, baseHash()));
  }
  function baseHash() { const o = {}; if (S.theme !== 'dark') o.theme = S.theme; if (S.style !== 'hologram') o.style = S.style; return o; }

  /** Every run upstream of `id`, with the edges between them. */
  function ancestry(id, limit) {
    const nodes = [id], edges = [], seen = {}; seen[id] = 1;
    for (let k = 0; k < nodes.length && nodes.length <= limit; k++) {
      const r = rec(nodes[k]);
      (r && r.upstream || []).forEach(function (e) {
        edges.push(e);
        if (!seen[e.from]) { seen[e.from] = 1; nodes.push(e.from); }
      });
    }
    return { nodes: nodes, edges: edges, cut: nodes.length > limit };
  }
  function edgeClass(es) {
    const k = es[0].kind;
    if (k === 'member' || k === 'base' || k === 'replay') return k;
    if (k === 'trial') return 'member';
    if (k === 'file') return 'file';
    const st = es.map(function (e) { return e.unit && e.unit.status; });
    if (st.indexOf('overridden') >= 0) return 'overridden';
    if (st.indexOf('unchecked') >= 0 || st.indexOf(undefined) >= 0 || st.indexOf(null) >= 0) return st.every(function (s) { return s === 'unchecked' || !s; }) ? 'unchecked' : (st.indexOf('converted') >= 0 ? 'converted' : 'checked');
    if (st.indexOf('converted') >= 0) return 'converted';
    return 'checked';
  }
  function graph(id) {
    const A = ancestry(id, 60);
    const nodes = A.nodes.filter(function (n) { return rec(n); });
    if (nodes.length < 2) return null;
    // Layers: the longest path down to the receipt's run (sources on top).
    const depth = {}; depth[id] = 0;
    for (let it = 0; it < nodes.length; it++) {
      let changed = false;
      A.edges.forEach(function (e) { if (depth[e.to] !== undefined && depth[e.from] === undefined || (depth[e.to] !== undefined && depth[e.from] < depth[e.to] + 1)) { depth[e.from] = depth[e.to] + 1; changed = true; } });
      if (!changed) break;
    }
    const maxD = Math.max.apply(null, nodes.map(function (n) { return depth[n] || 0; }));
    const rows = [];
    for (let d = maxD; d >= 0; d--) rows.push(nodes.filter(function (n) { return (depth[n] || 0) === d; }).sort());
    const W = Math.max(380, Math.min(520, drawer.clientWidth - 48)), RH = 70, NH = 40;
    const widest = Math.max.apply(null, rows.map(function (r) { return r.length; }));
    const NW = Math.max(80, Math.min(140, (W - 12) / widest - 10));
    const Wt = Math.max(W, widest * (NW + 10) + 12 + 120);
    const pos = {};
    rows.forEach(function (row, ri) {
      const gap = Wt / row.length;
      row.forEach(function (n, k) { pos[n] = [gap * (k + 0.5), 12 + ri * RH]; });
    });
    const Ht = 12 + rows.length * RH - (RH - NH) + 8;
    const g = svg('svg', { width: Wt, height: Ht, viewBox: '0 0 ' + Wt + ' ' + Ht, role: 'img', 'aria-label': 'the runs that fed ' + id });
    const pairs = {};
    let skip = 0;
    A.edges.forEach(function (e) { if (pos[e.from] && pos[e.to]) (pairs[e.from + '>' + e.to] = pairs[e.from + '>' + e.to] || []).push(e); });
    Object.keys(pairs).forEach(function (k) {
      const es = pairs[k], a = pos[es[0].from], b = pos[es[0].to];
      const x1 = a[0], y1 = a[1] + NH, x2 = b[0], y2 = b[1];
      const my = (y1 + y2) / 2;
      const cls = edgeClass(es);
      const span = Math.round((b[1] - a[1]) / RH);
      let d, lx, ly;
      if (span > 1) {
        // A hop over a layer goes round the nodes in between, on the side with more room.
        const side = x1 > Wt / 2 ? -1 : 1;
        const off = side * (NW / 2 + 18 + 10 * (skip++ % 3));
        const sx = a[0] + off, ex = b[0] + off;
        d = 'M' + (x1 + side * NW / 2) + ' ' + (a[1] + NH / 2) + ' C' + sx + ' ' + (a[1] + NH / 2) + ' ' + sx + ' ' + (a[1] + NH) + ' ' + sx + ' ' + (a[1] + NH + 10) +
          ' L' + ex + ' ' + (b[1] - 10) + ' C' + ex + ' ' + b[1] + ' ' + ex + ' ' + (b[1] + NH / 2) + ' ' + (x2 + side * (NW / 2 + 1)) + ' ' + (b[1] + NH / 2);
        lx = sx + (side > 0 ? 4 : -4); ly = my + 3;
      } else {
        d = 'M' + x1 + ' ' + y1 + ' C' + x1 + ' ' + my + ' ' + x2 + ' ' + my + ' ' + x2 + ' ' + (y2 - 1);
        lx = (x1 + x2) / 2 + 5; ly = my + 3;
      }
      add(g, svg('path', { class: 'edge ' + cls, d: d, 'marker-end': 'url(#arr)' }));
      const conv = es.filter(function (e) { return e.unit && e.unit.status === 'converted'; });
      const label = conv.length ? '×' + fmtNum(conv[0].unit.factor, 4) + (es.length > 1 ? ' (' + es.length + ')' : '') : es.length > 1 ? String(es.length) : '';
      if (label) add(g, svg('text', { class: 'elabel', x: lx, y: ly, 'text-anchor': span > 1 && x1 > Wt / 2 ? 'end' : 'start' }, label));
    });
    add(g, svg('defs', {}, svg('marker', { id: 'arr', viewBox: '0 0 8 8', refX: 7, refY: 4, markerWidth: 7, markerHeight: 7, orient: 'auto-start-reverse' }, svg('path', { d: 'M0 0 L8 4 L0 8 z', fill: 'currentColor', class: 'arrowhead' }))));
    nodes.forEach(function (n) {
      const r = rec(n), p = pos[n];
      const name = r.kind === 'sweep' ? 'sweep · ' + r.of : r.kind === 'import' ? 'import' : r.kind === 'replay' ? 'replay · ' + r.instrument : (r.instrument || r.kind);
      const gN = svg('g', { class: 'node' + (n === id ? ' me' : ''), transform: 'translate(' + (p[0] - NW / 2) + ',' + p[1] + ')' },
        svg('rect', { width: NW, height: NH, rx: 9 }),
        svg('text', { x: NW / 2, y: 17, 'text-anchor': 'middle' }, name.length > 17 ? name.slice(0, 16) + '…' : name),
        svg('text', { class: 'id', x: NW / 2, y: 32, 'text-anchor': 'middle' }, n),
        svg('title', {}, (r.title || '') + ' · ' + n));
      gN.addEventListener('click', function () { if (n !== id) openReceipt(n); });
      add(g, gN);
    });
    const leg = el('div', { class: 'glegend' },
      el('span', null, el('i', { style: 'border-color: var(--ok)' }), 'unit checked'),
      el('span', null, el('i', { style: 'border-color: var(--accent)' }), 'converted'),
      el('span', null, el('i', { style: 'border-color: var(--faint); border-top-style: dashed' }), 'not checkable'),
      el('span', null, el('i', { style: 'border-color: var(--muted); border-top-style: dotted' }), 'a file'),
      el('span', null, el('i', { style: 'border-color: var(--violet)' }), 'sweep / base / replay'));
    return el('div', null, el('div', { class: 'graph' }, g), leg, A.cut ? el('div', { class: 'tech' }, 'More than 60 runs upstream: the first 60 are drawn.') : null);
  }
  function hops(id) {
    const A = ancestry(id, 60);
    const pairs = [], idx = {};
    A.edges.forEach(function (e) { const k = e.from + '>' + e.to; if (idx[k] === undefined) { idx[k] = pairs.length; pairs.push([]); } pairs[idx[k]].push(e); });
    if (!pairs.length) return el('p', { class: 'plain' }, 'Nothing fed it: every input was given directly (see "Inputs" below).');
    return el('div', { class: 'hops' }, pairs.map(function (es) {
      const e0 = es[0], f = rec(e0.from), t = rec(e0.to);
      return el('div', { class: 'hop' },
        el('div', { class: 'hh' }, chip(e0.from, f ? ' ' + (instOf(f) || f.kind) : ''), el('span', { class: 'arrow' }, '→'), chip(e0.to, t ? ' ' + (instOf(t) || t.kind) : '')),
        el('ul', null, es.map(function (e) {
          if (e.kind === 'trial') {
            const ps = Object.keys(e.parameters || {}).map(function (k) { return k + ' = ' + fmtNum(e.parameters[k], 6); });
            return el('li', null, el('span', { class: 'pill info' }, 'calibration trial'), el('span', null, 'run for trial ' + (e.trial || '?') + ' (' + (e.role || '') + ') of the calibration, one of its ' + (e.of || '?') + ' runs' + (ps.length ? ', at ' + ps.join(', ') : '') + ((e.comparisons || []).length ? '; compared as ' + e.comparisons.join(', ') : '') + '; every other input is the calibration\'s base and the comparison\'s own'));
          }
          if (e.kind === 'member') {
            const vs = Object.keys(e.varied || {}).map(function (k) { return k + ' = ' + (typeof e.varied[k] === 'number' ? fmtNum(e.varied[k], 6) : JSON.stringify(e.varied[k])); });
            return el('li', null, el('span', { class: 'pill info' }, 'sweep member'), el('span', null, 'member ' + (e.n || '?') + ' of ' + (e.of || '?') + ' of the sweep' + (vs.length ? ', which set ' + vs.join(', ') : '') + '; every other input is the sweep\'s base'));
          }
          if (e.kind === 'base') return el('li', null, el('span', { class: 'pill info' }, 'base inputs'), el('span', { class: 'why' }, e.detail || ''));
          if (e.kind === 'replay') return el('li', null, el('span', { class: 'pill info' }, 'replay'), el('span', null, 'the same inputs and input files, run again'));
          if (e.kind === 'file' && e.legacy) return el('li', null, el('span', { class: 'pill dim' }, 'file'), el('span', { class: 'why' }, e.detail));
          const ut = unitText(e.unit);
          return el('li', null, el('code', null, e.input + ' ← ' + e.ref), el('span', { class: 'pill ' + (e.kind === 'file' ? 'dim' : ut.cls) }, e.kind === 'file' ? 'file' : ut.label),
            ut.why ? el('span', { class: 'why' }, ut.why) : null);
        })));
    }));
  }
  function trustBlock(r) {
    const t = trustOf(r);
    if (!t) return el('p', { class: 'plain' }, r.kind === 'import' ? 'An import is files brought in from disk: there is no instrument to trust, only the files, by their hashes.' : 'No instrument record.');
    const w = trustWords(t);
    const out = [el('p', { class: 'plain' }, el('b', null, instOf(r)), ' ' + (t.version ? t.version + ' ' : '') + '· ', w.plain)];
    if (t.summary) out.push(el('details', { class: 'fold' }, el('summary', null, 'What ' + instOf(r) + ' does'), el('p', { class: 'tech' }, t.summary)));
    if (t.graded) {
      out.push(el('div', { class: 'cases' }, (t.cases || []).map(function (c) {
        const nm = String(c.name);
        const head = nm.split(/: |\(tolerance| \(/)[0];
        if (!c.found) return el('div', { class: 'case' }, el('span', { class: 'pill dim' }, 'not found'), ' ', head);
        const worst = typeof c.worst_of_tolerance === 'number' ? 'error ' + fmtNum(100 * c.worst_of_tolerance, 2) + ' % of its tolerance' : 'pass/fail check';
        const det = el('details', { class: 'case' }, el('summary', null, el('span', { class: 'pill ' + (c.pass ? 'ok' : 'bad') }, c.pass ? 'pass' : 'fail'), el('span', { class: 'nm' }, head), el('span', { class: 'tech' }, worst)));
        det.addEventListener('toggle', function () {
          if (!det.open || det._b) return; det._b = 1;
          add(det, el('div', { class: 'tech', style: 'margin-top:6px' }, nm), el('div', { class: 'tscroll chk' }, el('table', { class: 't' },
            el('thead', null, el('tr', null, el('th', null, 'reading'), el('th', null, 'got'), el('th', null, 'expected'), el('th', null, 'tolerance'), el('th', null, ''))),
            el('tbody', null, (c.checks || []).map(function (k) {
              // A refusal case (expect_refusal): the instrument must refuse, giving this reason.
              if (k.expect_refusal !== undefined) return el('tr', null, el('td', null, '(refusal)'), el('td', null, (k.got || {}).status === 'failed' ? 'refused: ' + String((k.got || {}).error || '') : String((k.got || {}).status || '')), el('td', null, 'refuses, with “' + k.expect_refusal + '”'), el('td', null, ''), el('td', null, k.pass ? 'pass' : 'fail'));
              const e = k.expect || {};
              const exp = e.equals !== undefined ? '= ' + JSON.stringify(e.equals) : e.value !== undefined ? fmtNum(e.value, 10) : [e.min !== undefined ? '≥ ' + fmtNum(e.min, 6) : '', e.max !== undefined ? '≤ ' + fmtNum(e.max, 6) : ''].join(' ');
              const tol = e.value !== undefined ? (e.rel_tol !== undefined ? 'rel ' + fmtNum(e.rel_tol, 3) : '') + (e.abs_tol !== undefined ? ' abs ' + fmtNum(e.abs_tol, 3) : '') : '';
              return el('tr', null, el('td', null, k.value), el('td', null, typeof k.got === 'number' ? fmtNum(k.got, 10) : JSON.stringify(k.got)), el('td', null, exp), el('td', null, tol), el('td', null, k.pass ? 'pass' : 'fail'));
            })))), el('div', { class: 'tech' }, 'Graded again here from the journalled selftest run ', chip(c.run), ', exactly as the kernel grades it.'));
        });
        return det;
      })));
      out.push(el('p', { class: 'tech' }, 'An instrument is admitted for the exact hash of its files: change one byte and it is refused until it passes again. ' + (t.admitted_now ? 'This version is the one admitted now.' : 'This version is no longer the admitted one.') + ' ' + t.selftest_runs + ' selftest runs in the journal for this hash.'));
    }
    return out;
  }
  function inputsBlock(r) {
    const refs = r.refs || [];
    const out = [];
    if (refs.length) {
      out.push(el('div', { class: 'tscroll' }, el('table', { class: 't' }, el('thead', null, el('tr', null, el('th', null, 'input'), el('th', null, 'as written'), el('th', null, 'value used'))),
        el('tbody', null, refs.map(function (f) {
          const v = at(r.inputs, f.input);
          return el('tr', null, el('td', null, f.input), el('td', null, el('span', { class: 'mono' }, f.ref)), el('td', null, typeof v === 'number' ? fmtNum(v, 10) : typeof v === 'string' ? v : JSON.stringify(v).slice(0, 80)));
        })))));
    } else if (r.refs === undefined && r.kind !== 'sweep' && r.kind !== 'import') {
      out.push(el('p', { class: 'tech' }, 'This record predates the kernel keeping the references a run was written with: any reading it took from another run is in its inputs as a plain number.'));
    } else {
      out.push(el('p', { class: 'tech' }, 'Every input was given directly; none came from another run.'));
    }
    out.push(inputsFold(r));
    return out;
  }
  function hashRow(label, h) {
    if (!h) return null;
    const code = el('code', { title: h }, short(h) + '…');
    const b = el('button', { class: 'btn', onclick: function () {
      let ok = false;
      try { navigator.clipboard.writeText(h).then(function () { b.textContent = 'Copied'; }, function () { code.textContent = h; }); ok = true; } catch (e) { /* sandboxed */ }
      if (!ok) code.textContent = h;
    } }, 'Copy');
    return el('div', { class: 'hash' }, el('span', { class: 'muted' }, label), code, b);
  }
  function ancestorsStale(id) {
    const A = ancestry(id, 400);
    const bad = A.nodes.filter(function (n) { const r = RUNS[n]; return n !== id && r && r.stale && r.stale.state === 'stale'; });
    return bad;
  }
  function openReceipt(id, path, src) {
    const r = rec(id);
    if (!r) return;
    if (picked) picked.classList.remove('picked');
    picked = src && src.classList ? src : null;
    if (picked) picked.classList.add('picked');
    S.stack.push([id, path]);
    dBack.disabled = S.stack.length < 2;
    dBody.innerHTML = '';
    dBody.scrollTop = 0;
    const h = baseHash(); h.run = id; if (path) h.key = path; writeHash(h);
    if (r.stub && r.calibration) {
      const cp = r.calibration_plan || {};
      dWhat.textContent = 'A calibration trial';
      add(dBody, el('div', { class: 'rc' }, el('p', { class: 'plain' }, id + ': a run of ' + (r.instrument || '') + ' made by calibration ', chip(r.calibration), ' for trial ' + (cp.trial || '?') + ' (' + (cp.role || '') + '), ' + r.status + ', ' + date(r.time, true) + '.'),
        el('p', { class: 'plain' }, 'Parameters: ' + Object.keys(cp.parameters || {}).map(function (k) { return k + ' = ' + fmtNum(cp.parameters[k], 6); }).join(', ') + ((cp.comparisons || []).length ? '; compared as ' + cp.comparisons.join(', ') : '') + '.'),
        el('p', { class: 'tech' }, 'The page carries in full only the trials its Calibration section cites (the base, best and validation runs); this one is named so it can be found: invntr show ' + id + ' prints its record, and it is in the calibration\'s trials.csv.')));
      drawer.classList.add('on'); scrim.classList.add('on');
      return;
    }
    if (r.stub) {
      dWhat.textContent = 'A later run';
      add(dBody, el('div', { class: 'rc' }, el('p', { class: 'plain' }, id + ': ' + r.title + ' (' + (r.instrument || r.kind) + ', ' + r.status + ', ' + date(r.time, true) + ').'),
        el('p', { class: 'tech' }, 'It took something from a run on this page but is not part of the study, so the page names it without its record. invntr show ' + id + ' prints it.')));
      drawer.classList.add('on'); scrim.classList.add('on');
      return;
    }
    dWhat.textContent = path ? 'Receipt for a number' : 'Receipt for a run';
    // The number.
    if (path) {
      const v = at(r.values, path);
      const ent = (r.readings || []).find(function (x) { return x[0] === path; });
      const ut = ent ? UT[ent[1]] || [] : [];
      const label = src && src.closest ? labelFor(src) : '';
      const stated = ut[0] ? null : statedUnit(r.values || {}, path);
      const kernelUnit = ut[0] && ut[0] !== '1' ? ut[0] : null;
      // A key figure shows its own scaled text and unit; anything else is built here from the
      // journalled value and the unit known for it.
      const srcUnitEl = src && src.parentElement ? src.parentElement.querySelector(':scope > .u') : null;
      let shown, unitShown;
      if (src && srcUnitEl) { shown = src.textContent; unitShown = srcUnitEl.textContent; }
      else {
        const unit = kernelUnit || (stated && stated[0]) || (src && src.dataset && src.dataset.unit) || '';
        const e = eng(v, unit);
        if (e) { shown = e[0]; unitShown = e[1]; }
        else { shown = typeof v === 'number' ? fmtNum(v, 6) : v === undefined ? '-' : String(v); unitShown = unit && unit !== '1' ? unit : ''; }
      }
      add(dBody, el('div', { class: 'rc-num' },
        label ? el('div', { class: 'l' }, label) : null,
        el('div', { class: 'x' }, shown, unitShown ? el('span', { class: 'u' }, unitShown) : null),
        el('div', { class: 'raw' }, 'Reading ', el('code', null, path), ' of run ', chip(id), ' as journalled: ', el('code', null, typeof v === 'number' ? String(v) : JSON.stringify(v)),
          ut[0] ? el('span', null, '. The kernel reads its unit as ', el('b', null, ut[0]), ' (' + ut[1] + ')' + (ut[2] ? '; ' + ut[2] : '') + '.')
            : el('span', null, '. The kernel has no unit for it (' + (ut[1] || 'not declared') + ')' + (stated ? '; the run states it beside the number as ' : '.'), stated ? el('b', null, stated[0]) : null, stated ? ' (' + stated[1] + ').' : null))));
    }
    // The run.
    const member = r.sweep ? (r.upstream || []).find(function (e) { return e.kind === 'member'; }) : null;
    const ctrial = r.calibration ? (r.upstream || []).find(function (e) { return e.kind === 'trial'; }) : null;
    add(dBody, el('div', { class: 'rc' }, el('h4', null, 'Made by'),
      el('p', { class: 'plain' }, el('b', null, r.title || ''), r.subtitle ? ' — ' + r.subtitle : ''),
      el('div', { class: 'kv' },
        el('div', null, 'run'), el('div', null, chip(id), member ? el('span', null, ' member ' + (member.n || '?') + ' of ' + (member.of || '?') + ' of sweep ', chip(r.sweep)) : null,
          ctrial ? el('span', null, ' trial ' + (ctrial.trial || '?') + ' (' + (ctrial.role || '') + ') of calibration ', chip(r.calibration)) : null, r.in_study ? '' : el('span', { class: 'muted' }, ' (not in this study)')),
        el('div', null, 'instrument'), el('div', null, (instOf(r) || r.kind) + ' ' + (r.kind === 'sweep' ? r.swept_version || '' : r.kind === 'calibration' ? (r.calibrated_version || '') + ' (fitted by invntr calibrate ' + (r.version || '') + ')' : r.version || '')),
        el('div', null, 'made'), el('div', null, date(r.time, true)),
        el('div', null, 'took'), el('div', null, dur(r.duration_s) || '-'),
        el('div', null, 'status'), el('div', null, r.status + (r.kind !== 'run' ? ' (' + r.kind + ')' : '')))));
    if (r.scene) {
      const sc = (D.scenes || {})[r.scene];
      add(dBody, el('div', { class: 'rc' }, sc && sc.embedded
        ? el('button', { class: 'btn', onclick: function () { closeReceipt(); showScene(id); hero.scrollIntoView({ behavior: 'smooth' }); } }, 'View this run in 3D')
        : el('button', { class: 'btn', disabled: true, title: 'left out of this page to keep it under its size budget' }, '3D left out (' + bytes(sc ? sc.bytes : 0) + ')')));
    }
    // Where it came from.
    add(dBody, el('div', { class: 'rc' }, el('h4', null, 'Where it came from'), graph(id), hops(id)));
    // Trust.
    if (r.kind !== 'import') add(dBody, el('div', { class: 'rc' }, el('h4', null, 'Why the instrument is trusted'), trustBlock(r)));
    // How it ran, replay, stale.
    const sb = sandboxWords(r), rw = replayWords(r), st = staleWords(r);
    const extra = [];
    if (r.kind !== 'sweep' && r.kind !== 'import' && r.kind !== 'calibration') {
      extra.push(el('div', { class: 'kv', style: 'margin-bottom:6px' }, el('div', null, el('span', { class: 'pill ' + sb.cls }, sb.short)), el('div', null, sb.plain)));
      extra.push(el('div', { class: 'kv', style: 'margin-bottom:6px' }, el('div', null, el('span', { class: 'pill ' + rw.cls }, rw.short)), el('div', null, rw.plain)));
    }
    if (st) {
      extra.push(el('div', { class: 'kv' }, el('div', null, el('span', { class: 'pill ' + st.cls }, st.short)), el('div', null, st.plain)));
      const bad = ancestorsStale(id);
      if (bad.length && st.short === 'current') extra.push(el('p', { class: 'tech' }, 'Following every link on this page (sweep membership and base runs too, which the kernel\'s stale check does not follow), these runs upstream are stale: ', bad.map(function (b) { return chip(b); }), '.'));
    }
    add(dBody, el('div', { class: 'rc' }, el('h4', null, 'How it ran'), extra));
    // What it fed.
    const down = r.downstream || [];
    const members = down.filter(function (d) { return d.kind === 'member' || d.kind === 'trial'; });
    const users = down.filter(function (d) { return d.kind !== 'member' && d.kind !== 'trial'; });
    add(dBody, el('div', { class: 'rc' }, el('h4', null, 'What it fed'),
      users.length ? el('div', { class: 'fed' }, users.map(function (d) { const x = rec(d.run); return chip(d.run, x ? ' ' + (instOf(x) || x.kind || '') : ''); })) : el('p', { class: 'tech' }, 'Nothing later took a reading or a file from it.'),
      members.length ? el('p', { class: 'tech' }, plural(members.length, r.kind === 'calibration' ? 'trial run' : 'sweep member') + ' ran from it.') : null));
    // Inputs and hashes.
    add(dBody, el('div', { class: 'rc' }, el('h4', null, 'Inputs'), inputsBlock(r)));
    add(dBody, el('div', { class: 'rc' }, el('h4', null, 'Fingerprints'),
      hashRow('outputs', r.output_hash), hashRow('instrument', r.instrument_hash || r.swept_instrument_hash),
      el('p', { class: 'tech' }, 'The output hash covers every reading and every output file; a replay that matches it reproduced the run exactly. invntr show ' + id + ' prints the whole record.')));
    drawer.classList.add('on'); scrim.classList.add('on');
  }
  function labelFor(src) {
    const key = src.closest('.key');
    if (key) return key.querySelector('.l').textContent;
    const td = src.closest('td');
    if (td) {
      const tr = td.parentElement, table = td.closest('table');
      const i = Array.prototype.indexOf.call(tr.children, td);
      const th = table.querySelectorAll('thead th')[i];
      const tt = td.closest('div') && td.closest('div').parentElement ? td.closest('.tscroll').previousElementSibling : null;
      return (tt && tt.classList.contains('ttitle') ? tt.textContent + ': ' : '') + tr.children[0].textContent + ' · ' + (th ? th.textContent : '');
    }
    const rd = src.closest('.readings div');
    if (rd) return rd.querySelector('.p').textContent;
    return '';
  }

  // ---------------------------------------------------------------------------------------------
  // Deep links

  if (H.focus === 'calibration' && calSec) {
    // The Calibration section alone (a link to share, a picture to take).
    Array.prototype.forEach.call(app.children, function (x) { if (x !== top && x !== calSec) x.classList.add('hide'); });
    calSec.style.paddingTop = '8px';
  } else if (H.focus === 'attack' && attackSec) {
    // The Attack Report alone (a link to share, a picture to take).
    Array.prototype.forEach.call(app.children, function (x) { if (x !== top && x !== attackSec) x.classList.add('hide'); });
    attackSec.style.paddingTop = '8px';
  } else if (H.focus && document.getElementById('card-' + H.focus)) {
    // One card alone (a link to share, a picture to take): its folds open.
    const c = document.getElementById('card-' + H.focus);
    Array.prototype.forEach.call(app.children, function (x) { if (x !== top && x !== runsSec) x.classList.add('hide'); });
    Array.prototype.forEach.call(runsSec.children, function (x) { if (x !== cards) x.classList.add('hide'); });
    cardEls.forEach(function (x) { if (x !== c) x.classList.add('hide'); });
    runsSec.style.paddingTop = '16px';
    c.querySelectorAll('details.fold').forEach(function (d) { if (H.open !== '0') { d.open = true; d.dispatchEvent(new Event('toggle')); } });
  }
  if (H.sweep || H.card) {
    const c = document.getElementById('card-' + (H.sweep || H.card));
    if (c) {
      c.classList.add('target');
      c.querySelectorAll('details.fold').forEach(function (d) { if (H.open === '1') d.open = true; });
      setTimeout(function () { c.scrollIntoView({ block: 'start' }); window.scrollBy(0, -100); }, 30);
    }
  }
  if (H.scene && RUNS[H.scene]) showScene(H.scene);
  if (H.run) {
    // Opened from a link: no slide-in.
    drawer.style.transition = 'none';
    setTimeout(function () { drawer.style.transition = ''; }, 400);
    const src = H.key ? Array.prototype.find.call(document.querySelectorAll('.num'), function (n) { return n.dataset.run === H.run && n.dataset.path === H.key; }) : null;
    openReceipt(H.run, H.key || null, src || null);
  }
  window.benchPage = { data: D, openReceipt: openReceipt, viewer: function () { return viewer; } };
})();
