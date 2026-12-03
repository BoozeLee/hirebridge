{
  const SD = window.SD;
  const {AREAS, AREA, esc, safeUrl, store, encode, decode, hashParam, parseLink, pageUrl, copy, detectAreas, requirements, coverageHTML} = SD;
  const $ = id => document.getElementById(id);
  const KEY = 'sd-role-draft';
  const LEVEL = {j: 'Junior', m: 'Mid-level', s: 'Senior'};
  const ANCHORS = ['Can’t explain it', 'Explains what it does', 'Explains why, and the trade-offs', 'Changes it live and it still works'];

  const today = () => {
    const d = new Date(Date.now() + 10 * 864e5);
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
  };
  const niceDate = s => {
    const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(s || '');
    if (!m) return '';
    return new Date(+m[1], +m[2] - 1, +m[3]).toLocaleDateString('en-GB', {day: 'numeric', month: 'long', year: 'numeric'});
  };
  function contactHTML(c) {
    c = String(c || '').trim();
    if (!c) return '';
    if (/^[^\s@<>"]+@[^\s@<>"]+\.[a-z]{2,}$/i.test(c)) return `<a href="mailto:${esc(c)}">${esc(c)}</a>`;
    const u = safeUrl(c);
    return u ? `<a href="${esc(u)}" target="_blank" rel="noopener nofollow">${esc(SD.prettyUrl(u))}</a>` : esc(c);
  }

  // The brief that both hirers and candidates see.
  function briefHTML(role, forTeam) {
    const reqs = requirements(role);
    if (!reqs.length) return `<p class="empty">Pick at least one area to see the proof this role should ask for.</p>`;
    const main = reqs[0].area;
    const asks = [...new Set((role.a || []).map(id => AREA[id]).filter(Boolean).flatMap(a => a.ask))].slice(0, 3);
    return `
      <h2 class="panel-title">The proof this role asks for</h2>
      <ol class="reqs">${reqs.map(r => `<li><span class="area">${esc(r.area.name)}</span><b>${esc(r.need)}</b><p>Show: ${esc(r.show)}.</p></li>`).join('')}</ol>
      <h3 class="sub">Two-hour work sample${forTeam ? ', paid' : ''}</h3>
      <div class="chal"><b>${esc(main.chal.title)}</b><p>${esc(main.chal.brief)}</p><p class="small-print">Hand in: ${esc(main.chal.deliverable)}. Two hours at most${forTeam ? '. Pay for it: bespoke work samples should be paid, and candidates can reuse it elsewhere' : ''}.</p></div>
      <h3 class="sub">15-minute walkthrough</h3>
      <p class="hint">${forTeam ? 'Ask each question, then score 1 to 4 on the same scale for everyone.' : 'The team will ask about your proof. These are the questions.'}</p>
      <ol class="asks">${asks.map(q => `<li>${esc(q)}</li>`).join('')}</ol>
      ${forTeam ? `<div class="anchors">${ANCHORS.map((a, i) => `<span><b>${i + 1}</b> ${esc(a)}</span>`).join('')}</div>` : ''}
      ${role.b ? `<p class="promise">✓ ${forTeam ? 'Your promise' : 'This team promises'}: every candidate hears back by <b>${esc(niceDate(role.b))}</b>.</p>` : ''}
    `;
  }

  // ---------- builder
  let role = store.get(KEY) || {t: '', o: '', post: '', s: 'm', b: today(), m: '', a: [], manual: false};
  function chips() {
    $('r-areas').innerHTML = AREAS.map(a => `<button type="button" class="chip-btn" data-a="${esc(a.id)}" aria-pressed="${role.a.includes(a.id)}">${esc(a.name)}</button>`).join('');
  }
  function update() {
    if (!role.manual) role.a = detectAreas(role.post + ' ' + role.t).slice(0, 3);
    $('r-areas').querySelectorAll('[data-a]').forEach(b => b.setAttribute('aria-pressed', role.a.includes(b.dataset.a)));
    $('r-out').innerHTML = briefHTML(role, true);
    store.set(KEY, role);
    $('share').hidden = true;
  }
  function initBuilder() {
    $('r-title').value = role.t; $('r-org').value = role.o; $('r-post').value = role.post;
    $('r-level').value = role.s; $('r-by').value = role.b || today(); $('r-contact').value = role.m;
    chips();
    update();
    const map = {'r-title': 't', 'r-org': 'o', 'r-post': 'post', 'r-level': 's', 'r-by': 'b', 'r-contact': 'm'};
    $('role-form').addEventListener('input', e => {
      const k = map[e.target.id];
      if (k) { role[k] = e.target.value; update(); }
    });
    $('r-areas').addEventListener('click', e => {
      const b = e.target.closest('[data-a]');
      if (!b) return;
      role.manual = true;
      const id = b.dataset.a;
      if (role.a.includes(id)) role.a = role.a.filter(x => x !== id);
      else if (role.a.length < 3) role.a = [...role.a, id];
      else { role.a = [...role.a.slice(1), id]; }
      update();
    });
    $('make-link').addEventListener('click', makeLink);
  }
  async function makeLink() {
    const err = $('make-err');
    if (!role.t.trim()) { err.textContent = 'Give the role a name first.'; return; }
    if (!role.a.length) { err.textContent = 'Pick at least one area the role is about.'; return; }
    err.textContent = '';
    const r = {t: role.t.trim(), a: role.a, s: role.s};
    if (role.o.trim()) r.o = role.o.trim();
    if (role.b) r.b = role.b;
    if (role.m.trim()) r.m = role.m.trim();
    try {
      const url = pageUrl('/hire/') + '#r=' + await encode(r);
      $('share-url').value = url;
      $('open-link').href = url;
      $('share').hidden = false;
      $('copy-link').onclick = () => copy(url, $('copy-link'));
      $('copy-text').onclick = () => copy(roleText(r, url), $('copy-text'));
      $('share-url').focus();
      $('share-url').select();
    } catch (e) {
      err.textContent = 'Could not make the link in this browser. Try a recent Chrome, Firefox or Safari.';
    }
  }
  function roleText(r, url) {
    const reqs = requirements(r);
    return [`${r.t}${r.o ? ' at ' + r.o : ''} (${LEVEL[r.s] || ''})`, '', 'Show us proof of:',
      ...reqs.map(x => `• ${x.need}: ${x.show}`),
      '', r.b ? `We answer everyone by ${niceDate(r.b)}.` : '', `Check your proof card against this role: ${url}`].filter((l, i, a) => l !== '' || a[i - 1] !== '').join('\n');
  }

  // ---------- viewer
  let viewAs = 'cand';
  async function showViewer(code) {
    let r;
    try { r = await decode(code); } catch (e) {
      $('builder').hidden = true; $('viewer').hidden = true; $('broken').hidden = false;
      return;
    }
    r.a = (r.a || []).filter(id => AREA[id]);
    $('builder').hidden = true; $('broken').hidden = true; $('viewer').hidden = false;
    $('v-title').textContent = r.t || 'Role';
    document.title = (r.t || 'Role') + ' · Showdown';
    const bits = [r.o, LEVEL[r.s]].filter(Boolean).map(esc);
    const contact = contactHTML(r.m);
    $('v-sub').innerHTML = bits.join(' · ') + (contact ? `${bits.length ? ' · ' : ''}Send your proof card to ${contact}` : '');

    const render = () => {
      const team = viewAs === 'team';
      $('v-brief').innerHTML = briefHTML(r, team);
      $('v-check-title').textContent = team ? 'Check a candidate’s card' : 'Check my card against this role';
      $('v-check-hint').textContent = team
        ? 'Paste a candidate’s proof card link to see which requirements it already proves. You decide what that means.'
        : 'Paste your proof card link. You’ll see what you already prove and what to build next. Nothing is sent anywhere.';
      $('no-card').hidden = team;
      $('v-cov').innerHTML = '';
    };
    document.querySelectorAll('[data-as]').forEach(b => {
      b.onclick = () => {
        viewAs = b.dataset.as;
        document.querySelectorAll('[data-as]').forEach(x => { x.classList.toggle('on', x === b); x.setAttribute('aria-pressed', x === b); });
        render();
      };
    });
    render();
    $('check-card').onclick = async () => {
      const p = parseLink($('card-link').value);
      $('card-err').textContent = '';
      if (!p || p.kind !== 'c') { $('card-err').textContent = 'That doesn’t look like a proof card link. It should contain "#c=".'; return; }
      try {
        const c = await decode(p.code);
        $('v-cov').innerHTML = coverageHTML(r, c, viewAs === 'cand');
      } catch (e) { $('card-err').textContent = 'That card link is incomplete. Ask for the full link.'; }
    };
  }

  function route() {
    const code = hashParam('r');
    if (code) showViewer(code);
    else { $('viewer').hidden = true; $('broken').hidden = true; $('builder').hidden = false; }
  }
  initBuilder();
  route();
  window.addEventListener('hashchange', route);
}
