{
  const {cardHTML, bindCard, LADDER, esc, copy} = window.SD;

  // A made-up builder, so the first screen shows the product, not a promise.
  const sample = {
    n: 'Lena Maes',
    h: 'Self-taught AI engineer, ex-accountant',
    l: 'Ghent · remote',
    o: ['job', 'collab'],
    c: [
      {a: 'llm', t: 'I built a retrieval app over 4,000 pages of tax rulings that answers 41 of my 50 test questions correctly.', u: 'https://github.com/example/tax-rag', p: 'pytest tests/test_answers.py'},
      {a: 'evals', t: 'I wrote a 50-question eval set and cut wrong answers in half by changing how documents are split.', u: 'https://example.com/eval-report'},
      {a: 'product', t: 'I interviewed 12 accountants about what they would trust an assistant to do.'}
    ]
  };
  const sampleEl = document.getElementById('sample-card');
  if (sampleEl) {
    sampleEl.innerHTML = cardHTML(sample, {sample: true});
    bindCard(sampleEl, sample);
  }

  const ladder = document.getElementById('ladder-list');
  if (ladder) {
    ladder.innerHTML = LADDER.slice().reverse().map(r => `
      <li class="${r.live ? 'live' : 'soon'}">
        <span class="rung">${r.n}</span>
        <div><b>${esc(r.name)}</b><p>${esc(r.tip)}</p></div>
        <span class="tag ${r.live ? 'live' : 'next'}">${r.live ? 'Works today' : 'Coming next'}</span>
      </li>`).join('');
  }

  const btn = document.getElementById('copy-addr');
  if (btn) btn.addEventListener('click', () => copy(document.getElementById('addr').textContent.trim(), btn));
}
