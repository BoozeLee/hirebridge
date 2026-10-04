/** ActionPanel — look up a candidate, and the actions that can follow.
 *
 * The GitHub sync button is rendered but disabled, with the reason on
 * screen. `POST /api/github/sync` answers 501 `not_implemented` — it makes
 * no GitHub call and reads no history (see the comment on that route in
 * src/serve.rs). The old dashboard shipped it as a live button whose only
 * possible result was a refusal, so a reader clicked it, saw JSON, and had
 * no way to tell that nothing had been synced. Showing it disabled with its
 * reason attached is the same fix applied one layer up: the control does
 * not claim a capability the product does not have.
 */

import { html, render } from "../lib/dom.js";

/** @param {string} message */
function unavailableNote(message) {
  return html`
    <div class="unavailable-note" role="note">
      <span class="glyph" aria-hidden="true">⚠</span>
      <div>
        <p>${message}</p>
        <p>
          Verify a claim with <code>hirebridge verify &lt;claim-id&gt;</code> instead.
        </p>
      </div>
    </div>
  `;
}

export function actionPanel({ syncMessage = "" } = {}) {
  return html`
    <div class="action-panel">
      <div class="field">
        <label for="candidate-input">Candidate ID</label>
        <input
          id="candidate-input"
          name="candidate"
          type="text"
          autocomplete="off"
          spellcheck="false"
          placeholder="e.g. kilisan"
          aria-describedby="candidate-hint"
        />
        <span class="field-hint" id="candidate-hint">
          The candidate's id, exactly as it appears in the table above.
        </span>
      </div>

      <div class="action-buttons">
        <button type="button" class="primary" data-action="load">
          Load candidate
        </button>
        <button
          type="button"
          data-action="sync"
          data-reason="not-implemented"
          disabled
          aria-describedby="sync-reason"
        >
          Sync GitHub
        </button>
      </div>

      <div id="sync-reason">
        ${unavailableNote(
          syncMessage ||
            "GitHub sync is not implemented. The endpoint answers 501 and makes no GitHub call.",
        )}
      </div>
    </div>
  `;
}

export function renderActionPanel(container, options) {
  render(container, actionPanel(options));
}

/** Disable the submit affordances while a lookup is in flight. */
export function setBusy(root, busy) {
  const load = root.querySelector('[data-action="load"]');
  if (load) {
    load.disabled = busy;
    load.setAttribute("aria-busy", String(busy));
  }
}
