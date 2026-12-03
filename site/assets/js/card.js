{
  const SD = window.SD;
  const {AREAS, AREA, esc, store, encode, decode, hashParam, parseLink, pageUrl, copy, cardHTML, bindCard, cardText, coverageHTML} = SD;
  const $ = id => document.getElementById(id);
  const KEY = 'sd-card-draft';
  const MAX_CLAIMS = 6;
  const blank = () => ({a: '', t: '', u: '', p: ''});
  const fresh = () => ({n: '', h: '', l: '', o: [], k: {}, c: [blank()]});

  let card = store.get(KEY) || fresh();
  if (!Array.isArray(card.c) || !card.c.length) card.c = [blank()];

  // ---------- builder
  const fields = {n: 'f-name', h: 'f-head', l: 'f-loc'};
  const linkFields = {gh: 'k-gh', hf: 'k-hf', li: 'k-li', web: 'k-web'};
  const areaOptions = sel => `<option value="">Pick the kind of work</option>` +
    AREAS.map(a => `<option value="${esc(a.id)}"${a.id === sel ? ' selected' : ''}>${esc(a.name)}</option>`).join('');

  function claimRow(c, i) {
    const area = AREA[c.a];
    return `<div class="claim-row" data-i="${i}">
      <div class="claim-top">
        <label class="field grow"><span>Kind of work</span><select data-k="a">${areaOptions(c.a)}</select></label>
        ${card.c.length > 1 ? `<button class="icon-btn" type="button" data-remove="${i}" aria-label="Remove claim ${i + 1}">✕</button>` : ''}
      </div>
      <label class="field"><span>What it proves <button class="mini" type="button" data-template="${i}"${area ? '' : ' disabled'}>Use a template</button></span>
        <textarea data-k="t" maxlength="280" rows="3" placeholder="${esc(area ? area.claim : 'I built … that does … for …')}">${esc(c.t)}</textarea></label>
      <label class="field"><span>Link to the work</span><input data-k="u" inputmode="url" value="${esc(c.u)}" placeholder="github.com/you/project, a demo, a doc"></label>
      <details class="more"${c.p ? ' open' : ''}><summary>Add a re-run command <small>(code only)</small></summary>
        <label class="field"><span>A command that fails if the claim is false</span><input data-k="p" class="mono" value="${esc(c.p)}" placeholder="pytest tests/  or  python eval.py --min-score 0.8"></label>
        <p class="hint">With a GitHub, GitLab or Hugging Face Space link, this makes the claim "Re-runnable": anyone can check it with the open-source Showdown engine.</p>
      </details>
    </div>`;
  }
  function renderClaims() {
    $('claims').innerHTML = card.c.map(claimRow).join('');
    $('add-claim').hidden = card.c.length >= MAX_CLAIMS;
  }
  function fillForm() {
    Object.entries(fields).forEach(([k, id]) => { $(id).value = card[k] || ''; });
    Object.entries(linkFields).forEach(([k, id]) => { $(id).value = (card.k || {})[k] || ''; });
    $('f-open').querySelectorAll('input').forEach(b => { b.checked = (card.o || []).includes(b.value); });
    renderClaims();
  }
  let timer;
  function changed() {
    clearTimeout(timer);
    timer = setTimeout(() => {
      $('preview').innerHTML = cardHTML(card);
      bindCard($('preview'), card);
      store.set(KEY, card);
      $('share').hidden = true;
    }, 120);
  }

  function initBuilder() {
    fillForm();
    changed();
    $('card-form').addEventListener('input', e => {
      const t = e.target;
      const fk = Object.keys(fields).find(k => fields[k] === t.id);
      const lk = Object.keys(linkFields).find(k => linkFields[k] === t.id);
      if (fk) card[fk] = t.value;
      else if (lk) { card.k = card.k || {}; card.k[lk] = t.value; }
      else if (t.closest('#f-open')) card.o = [...$('f-open').querySelectorAll('input:checked')].map(b => b.value);
      else if (t.dataset.k) {
        const i = +t.closest('.claim-row').dataset.i;
        card.c[i][t.dataset.k] = t.value;
        if (t.dataset.k === 'a') {
          const row = t.closest('.claim-row');
          row.querySelector('textarea').placeholder = AREA[t.value] ? AREA[t.value].claim : 'I built … that does … for …';
          row.querySelector('[data-template]').disabled = !AREA[t.value];
        }
      }
      changed();
    });
    $('card-form').addEventListener('click', e => {
      const rm = e.target.closest('[data-remove]');
      const tp = e.target.closest('[data-template]');
      if (rm) { card.c.splice(+rm.dataset.remove, 1); renderClaims(); changed(); }
      if (tp) {
        e.preventDefault();
        const i = +tp.dataset.template, area = AREA[card.c[i].a];
        if (!area) return;
        card.c[i].t = area.claim;
        const ta = tp.closest('.claim-row').querySelector('textarea');
        ta.value = area.claim;
        ta.focus();
        const gap = area.claim.indexOf('___');
        if (gap >= 0) ta.setSelectionRange(gap, gap + 3);
        changed();
      }
    });
    $('add-claim').addEventListener('click', () => {
      if (card.c.length >= MAX_CLAIMS) return;
      card.c.push(blank());
      renderClaims();
      changed();
      $('claims').lastElementChild.querySelector('select').focus();
    });
    $('reset').addEventListener('click', () => {
      if ($('reset').dataset.sure !== '1') {
        $('reset').dataset.sure = '1';
        $('reset').textContent = 'Sure? This clears the form';
        setTimeout(() => { $('reset').dataset.sure = ''; $('reset').textContent = 'Start over'; }, 4000);
        return;
      }
      card = fresh();
      store.del(KEY);
      $('reset').dataset.sure = '';
      $('reset').textContent = 'Start over';
      fillForm();
      changed();
    });
    $('make-link').addEventListener('click', makeLink);
  }

  // Strip empty fields so links stay short.
  function compact(c) {
    const out = {};
    ['n', 'h', 'l'].forEach(k => { if ((c[k] || '').trim()) out[k] = c[k].trim(); });
    if ((c.o || []).length) out.o = c.o;
    const k = Object.fromEntries(Object.entries(c.k || {}).filter(([, v]) => (v || '').trim()).map(([a, v]) => [a, v.trim()]));
    if (Object.keys(k).length) out.k = k;
    out.c = (c.c || []).filter(x => (x.t || '').trim()).map(x => {
      const y = {t: x.t.trim()};
      if (x.a) y.a = x.a;
      if ((x.u || '').trim()) y.u = x.u.trim();
      if ((x.p || '').trim()) y.p = x.p.trim();
      return y;
    });
    return out;
  }

  async function makeLink() {
    const err = $('make-err');
    const c = compact(card);
    const missing = [];
    if (!c.n) missing.push('your name');
    if (!c.c.length) missing.push('at least one claim');
    if (missing.length) { err.textContent = 'Add ' + missing.join(' and ') + ' first.'; return; }
    err.textContent = '';
    try {
      const url = pageUrl('/card/') + '#c=' + await encode(c);
      $('share-url').value = url;
      $('open-link').href = url;
      $('share').hidden = false;
      $('share-note').textContent = url.length > 1800
        ? 'This link is long because the card holds a lot of text. It works, but some sites shorten long links: use "Copy as text" for those.'
        : 'Paste it into applications, DMs and emails. Anyone with the link can see the card; nobody else can.';
      $('copy-link').onclick = () => copy(url, $('copy-link'));
      $('copy-text').onclick = () => copy(cardText(c, url), $('copy-text'));
      $('share-url').focus();
      $('share-url').select();
    } catch (e) {
      err.textContent = 'Could not make the link in this browser. Try a recent Chrome, Firefox or Safari.';
    }
  }

  // ---------- viewer
  async function showViewer(code) {
    let c;
    try { c = await decode(code); } catch (e) {
      $('builder').hidden = true; $('viewer').hidden = true; $('broken').hidden = false;
      return;
    }
    $('builder').hidden = true; $('broken').hidden = true; $('viewer').hidden = false;
    $('view-title').textContent = (c.n ? c.n + '’s' : 'A') + ' proof card';
    document.title = $('view-title').textContent + ' · Showdown';
    $('view-card').innerHTML = cardHTML(c);
    bindCard($('view-card'), c);

    $('check-role').onclick = async () => {
      const p = parseLink($('role-link').value);
      $('role-err').textContent = '';
      if (!p || p.kind !== 'r') { $('role-err').textContent = 'That doesn’t look like a role link. It should contain "#r=".'; return; }
      try {
        const role = await decode(p.code);
        $('view-cov').innerHTML = `<h3 class="cov-title">${esc(role.t || 'Role')}${role.o ? ' · ' + esc(role.o) : ''}</h3>` + coverageHTML(role, c, false);
      } catch (e) { $('role-err').textContent = 'That role link is incomplete. Ask for the full link.'; }
    };
    $('edit-copy').onclick = () => {
      const copyOf = {n: c.n || '', h: c.h || '', l: c.l || '', o: c.o || [], k: c.k || {}, c: (c.c || []).map(x => ({a: x.a || '', t: x.t || '', u: x.u || '', p: x.p || ''}))};
      store.set(KEY, copyOf);
      location.href = pageUrl('/card/');
    };
  }

  function route() {
    const code = hashParam('c');
    if (code) showViewer(code);
    else { $('viewer').hidden = true; $('broken').hidden = true; $('builder').hidden = false; }
  }
  initBuilder();
  route();
  window.addEventListener('hashchange', route);
}
