/** StatCard — one number with a label, in the row above the table.
 *
 * A stat is a `<div>`, not a `<button>`: nothing here is clickable, and
 * marking it up as an interactive control would put a phantom tab stop in
 * the tab order for no reason.
 */

import { html, num, pct, render } from "../lib/dom.js";

/**
 * @param {{value: string, label: string, sub?: string, tone?: string}} stat
 */
function card(stat) {
  return html`
    <div class="card stat-card${stat.tone ? ` ${stat.tone}` : ""}">
      <div class="value">${stat.value}</div>
      <div class="label">${stat.label}</div>
      ${stat.sub ? html`<div class="sub">${stat.sub}</div>` : ""}
    </div>
  `;
}

/** Cards to show while /api/stats is in flight. */
export function statSkeletons(count = 3) {
  return Array.from({ length: count }, () => '<div class="skeleton-card"></div>').join(
    "",
  );
}

/** Cards for the empty case: no candidates have been added yet. */
export function statEmpty() {
  return html`
    <div class="card stat-card">
      <div class="value">0</div>
      <div class="label">No candidates yet</div>
      <div class="sub">Totals appear once a claim is added.</div>
    </div>
  `;
}

/**
 * Render the aggregate stats row.
 * @param {object} stats /api/stats payload
 */
export function renderStats(container, stats) {
  if (!stats || !stats.total_candidates) {
    render(container, statEmpty());
    return;
  }
  render(
    container,
    [
      card({
        value: num(stats.total_candidates),
        label: "Candidates",
        sub: `${pct(stats.avg_claims_per_candidate)} claims each`,
      }),
      card({
        value: num(stats.total_claims),
        label: "Claims verified",
        sub: `${num(stats.total_passes)} pass · ${num(stats.total_fails)} fail`,
      }),
      card({
        value: pct(stats.overall_pass_rate),
        label: "Overall pass rate",
        sub: "across every claim on file",
      }),
    ].join(""),
  );
}
