/** CandidateTable — the claims table, with its three states.
 *
 * Pass and fail counts are coloured, but colour is never the only cue: each
 * cell carries a screen-reader-only word as well, so a reader who cannot
 * distinguish #3fb950 from #f85149 is not left guessing which column is
 * which. That is 1.4.1, and it is why the counts read as "12 pass" rather
 * than a bare coloured number.
 */

import { html, num, pct, render } from "../lib/dom.js";

/** Placeholder rows while the fetch is in flight. */
export function tableSkeletons(rows = 3) {
  return Array.from({ length: rows }, () => tableSkeletonRow()).join("");
}

function tableSkeletonRow() {
  return html`
    <tr aria-hidden="true">
      <td><div class="skeleton-bar w-60"></div></td>
      <td class="numeric"><div class="skeleton-bar w-40"></div></td>
      <td class="numeric"><div class="skeleton-bar w-40"></div></td>
      <td class="numeric"><div class="skeleton-bar w-40"></div></td>
      <td class="numeric"><div class="skeleton-bar w-40"></div></td>
    </tr>
  `;
}

function row(candidate) {
  const id = candidate?.id ?? "—";
  const claims = candidate?.claims_count ?? 0;
  return html`
    <tr>
      <td class="candidate-id">${id}</td>
      <td class="numeric">${num(claims)}<span class="visually-hidden"> claims</span></td>
      <td class="numeric pass-count">
        ${num(candidate?.pass_count)}<span class="visually-hidden"> passed</span>
      </td>
      <td class="numeric fail-count">
        ${num(candidate?.fail_count)}<span class="visually-hidden"> failed</span>
      </td>
      <td class="numeric">${pct(candidate?.pass_rate)}</td>
    </tr>
  `;
}

/** No candidates on file. Distinct from a failed load, which says so. */
export function tableEmpty() {
  return html`
    <div class="state">
      <span class="state-title">No candidates yet</span>
      <p>
        Add a claim and verify it with the CLI, and it will appear here with
        its pass and fail counts.
      </p>
      <div class="state-actions">
        <code>hirebridge submit</code>
      </div>
    </div>
  `;
}

/** The load failed. Says so, and offers a retry. */
export function tableError(message) {
  return html`
    <div class="state state-error" role="group" aria-label="Candidates failed to load">
      <span class="state-title">Could not load candidates</span>
      <p>${message}</p>
      <div class="state-actions">
        <button type="button" data-action="retry-candidates">Try again</button>
      </div>
    </div>
  `;
}

/** @param {Array} candidates /api/candidates payload */
export function renderTable(container, candidates) {
  if (!Array.isArray(candidates) || candidates.length === 0) {
    render(container, tableEmpty());
    return;
  }
  render(container, candidates.map(row).join(""));
}

/** Exported for the retry button in tableError to find. */
export const RETRY_SELECTOR = '[data-action="retry-candidates"]';
