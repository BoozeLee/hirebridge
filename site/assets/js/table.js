{
  const esc = s => String(s).replace(/[&<>"']/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'}[c]));
  const dataEl = document.getElementById('deal');
  const row = document.getElementById('seats-row');
  const status = document.getElementById('status');
  const showBtn = document.getElementById('show');
  const tamperBtn = document.getElementById('tamper');
  const resetBtn = document.getElementById('reset');
  const calm = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  const wait = ms => new Promise(r => setTimeout(r, calm ? 0 : ms));

  let hands = [];
  try { hands = JSON.parse(dataEl ? dataEl.textContent : '[]'); } catch (e) { hands = []; }

  const quips = {
    start: 'Cards are face down. Nobody has proven anything yet, which is also how most interviews start.',
    shown: 'Two proofs ran green, one folded. Candidate B claimed a fine-tune and brought an empty repo: the oldest bluff at the table.',
    tampered: 'The tamper suite broke files on purpose. A’s proof noticed. C’s didn’t: it passes, but it only reads one file. That’s a weak hand, not a lie, and now you know which question to ask.'
  };

  function deal() {
    row.innerHTML = hands.map((h, i) => `
      <div class="seat">
        <span class="who">${esc(h.seat)}</span>
        <div class="flip" id="card-${i}">
          <div class="inner">
            <div class="face back" aria-hidden="true"><b>?</b></div>
            <div class="face front">
              <span class="claim">${esc(h.claim)}</span>
              <code>${esc(h.cmd)}</code>
              <span class="out" id="out-${i}"></span>
              <span class="verdict" id="v-${i}"></span>
            </div>
          </div>
        </div>
      </div>`).join('');
    status.textContent = quips.start;
    showBtn.disabled = false;
    tamperBtn.disabled = true;
  }

  async function showdown() {
    showBtn.disabled = true;
    for (let i = 0; i < hands.length; i++) {
      const h = hands[i];
      document.getElementById('out-' + i).textContent = h.out;
      const v = document.getElementById('v-' + i);
      v.className = 'verdict ' + (h.result === 'pass' ? 'pass' : 'fail');
      v.textContent = h.result === 'pass' ? '✓ Pass' : '✗ Fail';
      document.getElementById('card-' + i).classList.add('up');
      await wait(450);
    }
    status.textContent = quips.shown;
    tamperBtn.disabled = false;
  }

  async function tamper() {
    tamperBtn.disabled = true;
    for (let i = 0; i < hands.length; i++) {
      const h = hands[i];
      if (h.tamper === 'none') continue;
      document.getElementById('out-' + i).textContent = h.tamper_out;
      const v = document.getElementById('v-' + i);
      v.className = 'verdict ' + h.tamper;
      v.textContent = h.tamper === 'caught' ? '✓ Tamper caught' : '! Tamper missed';
      await wait(350);
    }
    status.textContent = quips.tampered;
  }

  if (row && hands.length) {
    deal();
    showBtn.addEventListener('click', showdown);
    tamperBtn.addEventListener('click', tamper);
    resetBtn.addEventListener('click', deal);
  }

  const copy = document.getElementById('copy');
  const msg = document.getElementById('msg');
  if (copy) {
    copy.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(document.getElementById('addr').textContent.trim());
        msg.textContent = 'Copied. The dealer awaits.';
      } catch (e) {
        msg.textContent = 'Copy is blocked here; select the address instead.';
      }
    });
  }
}
