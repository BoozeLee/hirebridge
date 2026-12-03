// Shared helpers for the Showdown pages: share-link codec, safe rendering,
// the proof-card component and the coverage check. No server, no tracking:
// a card or a role lives entirely inside its own link.
window.SD = (() => {
  const AREAS = JSON.parse(document.getElementById('areas')?.textContent || '[]');
  const AREA = Object.fromEntries(AREAS.map(a => [a.id, a]));
  // Site root, taken from the stylesheet's address so links work on any host or path.
  const ROOT = (() => {
    const l = document.querySelector('link[href$="assets/css/site.css"]');
    return l ? l.href.replace(/assets\/css\/site\.css$/, '') : location.origin + '/';
  })();

  const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'}[c]));

  // Only http(s) links ever reach an href, whatever a shared link contains.
  function safeUrl(u) {
    u = String(u || '').trim();
    if (!u) return '';
    if (!/^[a-z]+:\/\//i.test(u)) u = 'https://' + u;
    try {
      const url = new URL(u);
      return (url.protocol === 'https:' || url.protocol === 'http:') && url.hostname.includes('.') ? url.href : '';
    } catch (e) { return ''; }
  }
  const prettyUrl = u => u.replace(/^https?:\/\/(www\.)?/, '').replace(/\/$/, '');

  // ---- share-link codec: JSON -> deflate -> base64url ("1" prefix), or plain ("0")
  const b64 = bytes => {
    let s = '';
    for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
    return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  };
  const unb64 = str => {
    const s = atob(str.replace(/-/g, '+').replace(/_/g, '/'));
    return Uint8Array.from(s, c => c.charCodeAt(0));
  };
  async function encode(obj) {
    const raw = new TextEncoder().encode(JSON.stringify(obj));
    if ('CompressionStream' in window) {
      const out = await new Response(new Blob([raw]).stream().pipeThrough(new CompressionStream('deflate-raw'))).arrayBuffer();
      return '1' + b64(new Uint8Array(out));
    }
    return '0' + b64(raw);
  }
  async function decode(str) {
    const kind = str[0], bytes = unb64(str.slice(1));
    let text;
    if (kind === '1') {
      const out = await new Response(new Blob([bytes]).stream().pipeThrough(new DecompressionStream('deflate-raw'))).arrayBuffer();
      text = new TextDecoder().decode(out);
    } else if (kind === '0') {
      text = new TextDecoder().decode(bytes);
    } else throw new Error('unknown link format');
    const obj = JSON.parse(text);
    if (!obj || typeof obj !== 'object') throw new Error('empty');
    return obj;
  }
  function hashParam(key) {
    const m = location.hash.match(new RegExp('[#&]' + key + '=([A-Za-z0-9_-]+)'));
    return m ? m[1] : null;
  }
  // Accepts a full link or just the code, returns {kind, code}.
  function parseLink(text) {
    const m = String(text || '').match(/[#&]([cr])=([A-Za-z0-9_-]+)/);
    return m ? {kind: m[1], code: m[2]} : null;
  }
  const pageUrl = path => {
    let p = path.replace(/^\//, '');
    if (document.documentElement.dataset.index === '1' && (p === '' || p.endsWith('/'))) p += 'index.html';
    return ROOT + p;
  };

  // ---- small UI helpers
  async function copy(text, btn) {
    const old = btn ? btn.textContent : '';
    try {
      await navigator.clipboard.writeText(text);
      if (btn) btn.textContent = 'Copied';
    } catch (e) {
      if (btn) btn.textContent = 'Copy blocked: select the text';
    }
    if (btn) setTimeout(() => { btn.textContent = old; }, 1800);
  }
  const store = {
    get(k) { try { return JSON.parse(localStorage.getItem(k) || 'null'); } catch (e) { return null; } },
    set(k, v) { try { localStorage.setItem(k, JSON.stringify(v)); } catch (e) {} },
    del(k) { try { localStorage.removeItem(k); } catch (e) {} }
  };

  // ---- evidence ladder
  const LADDER = [
    {n: 1, name: 'Said', live: true, tip: 'A claim in plain words.'},
    {n: 2, name: 'Linked', live: true, tip: 'Points to real work anyone can open.'},
    {n: 3, name: 'Re-runnable', live: true, tip: 'Comes with a command anyone can re-run with Showdown.'},
    {n: 4, name: 'Verified', live: false, tip: 'Re-run by Showdown’s hosted runner, with a date.'},
    {n: 5, name: 'Walked through', live: false, tip: 'Explained live in a 15-minute call.'},
    {n: 6, name: 'Vouched for', live: false, tip: 'Confirmed by someone who worked with them.'}
  ];
  const isRepo = u => /github\.com\/[^/]+\/[^/]+|gitlab\.com\/[^/]+\/[^/]+|huggingface\.co\/spaces\//i.test(u);
  function level(claim) {
    const u = safeUrl(claim.u);
    if (u && claim.p && isRepo(u)) return 3;
    if (u) return 2;
    return claim.t ? 1 : 0;
  }
  function pips(n) {
    return `<span class="pips" aria-label="Evidence level ${n} of 6: ${esc(LADDER[n - 1]?.name || '')}">` +
      LADDER.map(r => `<i class="${r.n <= n ? 'on' : ''}${r.live ? '' : ' soon'}"></i>`).join('') +
      `<b>${esc(LADDER[n - 1]?.name || '')}</b></span>`;
  }
  function rerunCmd(claim) {
    const q = s => String(s).replace(/\\/g, '\\\\').replace(/"/g, '\\"');
    return `showdown claim "${q(claim.t)}" \\\n  --repo ${safeUrl(claim.u)} \\\n  --verify "${q(claim.p)}"`;
  }

  // ---- the proof card
  const OPEN = {job: 'A job', freelance: 'Freelance work', collab: 'Collaboration', cofounder: 'Co-founding'};
  const LINKS = {gh: 'GitHub', hf: 'Hugging Face', li: 'LinkedIn', web: 'Website'};
  function cardHTML(card, opts = {}) {
    const claims = (card.c || []).filter(c => c && c.t);
    const open = (card.o || []).filter(o => OPEN[o]);
    const links = Object.entries(card.k || {}).map(([k, v]) => [LINKS[k], safeUrl(v)]).filter(([n, u]) => n && u);
    return `<article class="pcard">
      <header class="pcard-head">
        <span class="pcard-suit" aria-hidden="true">✓</span>
        <div>
          <h2 class="pcard-name">${esc(card.n || 'Your name')}</h2>
          <p class="pcard-line">${esc(card.h || 'What you do, in one line')}${card.l ? ` · ${esc(card.l)}` : ''}</p>
        </div>
      </header>
      ${open.length ? `<p class="pcard-open">Open to: ${open.map(o => `<span>${esc(OPEN[o])}</span>`).join('')}</p>` : ''}
      <ol class="pcard-claims">
        ${claims.length ? claims.map((c, i) => {
          const lv = level(c), u = safeUrl(c.u), area = AREA[c.a];
          return `<li>
            ${area ? `<span class="area">${esc(area.name)}</span>` : ''}
            <p class="claim">${esc(c.t)}</p>
            <div class="claim-foot">${pips(lv)}${u ? (opts.sample ? `<span class="fake-link">See the work: ${esc(prettyUrl(u))}</span>` : `<a href="${esc(u)}" rel="noopener nofollow" target="_blank">See the work: ${esc(prettyUrl(u))}</a>`) : ''}</div>
            ${lv === 3 ? `<details class="rerun"><summary>Re-run this claim yourself</summary><pre><code>${esc(rerunCmd(c))}</code></pre><button type="button" class="mini" data-copy="${i}">Copy command</button></details>` : ''}
          </li>`;
        }).join('') : `<li class="empty">Your claims appear here. One real project is enough to start.</li>`}
      </ol>
      <footer class="pcard-foot">
        ${links.length ? `<span class="links">${links.map(([n, u]) => `<a href="${esc(u)}" rel="noopener nofollow" target="_blank">${esc(n)}</a>`).join('')}</span>` : ''}
        ${opts.sample ? '<span class="tiny">Sample card</span>' : '<span class="tiny">Showdown proof card · lives in its link, no account</span>'}
      </footer>
    </article>`;
  }
  function bindCard(root, card) {
    const claims = (card.c || []).filter(c => c && c.t);
    root.querySelectorAll('[data-copy]').forEach(b => b.addEventListener('click', () => copy(rerunCmd(claims[+b.dataset.copy]), b)));
  }
  function cardText(card, link) {
    const claims = (card.c || []).filter(c => c && c.t);
    const lines = [`${card.n || ''}${card.h ? ' · ' + card.h : ''}${card.l ? ' · ' + card.l : ''}`, ''];
    claims.forEach(c => {
      const u = safeUrl(c.u);
      lines.push(`• ${c.t}${u ? ' (' + u + ')' : ''} [${LADDER[level(c) - 1].name}]`);
    });
    if (link) lines.push('', 'Proof card: ' + link);
    return lines.join('\n');
  }

  // ---- roles: job post -> areas -> requirements
  function detectAreas(text) {
    const t = ' ' + String(text || '').toLowerCase() + ' ';
    const hits = AREAS.map(a => ({id: a.id, n: a.kw.reduce((s, k) => {
      const re = new RegExp('(^|[^a-z0-9])' + k.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + '([^a-z0-9]|$)', 'g');
      return s + (t.match(re) || []).length;
    }, 0)})).filter(h => h.n > 0).sort((x, y) => y.n - x.n);
    return hits.map(h => h.id);
  }
  function requirements(role) {
    const areas = (role.a || []).map(id => AREA[id]).filter(Boolean).slice(0, 3);
    // First requirement of each chosen area, then their second ones, three in total.
    return [0, 1].flatMap(i => areas.map(a => ({...a.reqs[i], area: a}))).slice(0, 3);
  }

  // ---- coverage: which requirements a card already proves (counts only, no scores)
  function coverage(role, card) {
    const claims = (card.c || []).filter(c => c && c.t);
    return requirements(role).map(r => {
      const mine = claims.filter(c => c.a === r.area.id).sort((a, b) => level(b) - level(a));
      return {req: r, best: mine[0] || null, lv: mine[0] ? level(mine[0]) : 0};
    });
  }
  function coverageHTML(role, card, forCandidate) {
    const rows = coverage(role, card);
    const strong = rows.filter(r => r.lv >= 2).length;
    return `<p class="cov-sum"><b>${strong} of ${rows.length}</b> requirements have linked evidence on ${esc(card.n || 'this card')}. A person decides what that means; Showdown doesn't score anyone.</p>
      <ul class="cov">${rows.map(r => `<li class="${r.lv >= 2 ? 'ok' : r.lv === 1 ? 'half' : 'gap'}">
        <p class="need">${esc(r.req.need)}</p>
        ${r.best ? `<p class="have">${pips(r.lv)} ${esc(r.best.t)}</p>` : `<p class="have none">Nothing on the card for ${esc(r.req.area.name)} yet.</p>`}
        ${r.lv < 2 ? `<div class="next"><p><b>${forCandidate ? 'Your next proof' : 'Proof to ask for'}:</b> ${esc(r.req.show)}.</p>
          ${forCandidate && r.req.area.learn ? `<p class="learn">Learn it free: ${r.req.area.learn.map(l => `<a href="${esc(safeUrl(l.url))}" target="_blank" rel="noopener">${esc(l.name)}</a>`).join(' · ')}</p>` : ''}</div>` : ''}
      </li>`).join('')}</ul>`;
  }

  return {AREAS, AREA, LADDER, esc, safeUrl, prettyUrl, encode, decode, hashParam, parseLink, pageUrl, copy, store, level, pips, cardHTML, bindCard, cardText, detectAreas, requirements, coverageHTML, OPEN, LINKS};
})();
