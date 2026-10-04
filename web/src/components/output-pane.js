/** OutputPane — the region that shows a candidate's JSON.
 *
 * It carries `aria-live="polite"` in the markup (not here) because the
 * region must exist in the accessibility tree before its content changes,
 * or the announcement never fires. Polite rather than assertive: a lookup
 * the reader just asked for is not worth interrupting them over.
 *
 * The old version set `display:none` until first use and toggled it inline.
 * `hidden` is used instead, so the pane is removed from the layout and
 * from the tab order without a style attribute to keep in sync.
 */

import { html, render } from "../lib/dom.js";

const TITLE = { loading: "Loading", error: "Could not load", result: "Result" };

/** @param {"loading"|"error"|"result"} kind */
export function outputPane(kind, payload) {
  const body = typeof payload === "string" ? payload : JSON.stringify(payload, null, 2);
  return html`
    <div class="output-pane__header">
      <h3 class="output-pane__title output-pane__title--${kind}">${TITLE[kind]}</h3>
    </div>
    <pre class="output-pane__body${kind === "error" ? " output-pane__body--error" : ""}" data-kind="${kind}" tabindex="0">${body}</pre>
  `;
}

/**
 * These four take the pane element itself, not a container to search inside.
 *
 * The earlier version took a `root` and did `root.querySelector("#output")`,
 * which is fine right up until a caller passes the pane — at which point it
 * looks for an id inside itself, finds nothing, and returns early. Every
 * call was therefore a silent no-op and the pane never appeared, behind a
 * `if (!pane) return;` guard that made the failure invisible. Taking the
 * element removes the lookup that could go wrong, and a missing pane is now
 * a TypeError at the call site instead of a shrug.
 */

/** The pane starts hidden and is reset on load. */
export function clearOutput(pane) {
  pane.hidden = true;
  pane.replaceChildren();
}

export function showLoading(pane) {
  pane.hidden = false;
  render(pane, outputPane("loading", "Fetching…"));
}

export function showResult(pane, data) {
  pane.hidden = false;
  render(pane, outputPane("result", data));
}

export function showError(pane, message) {
  pane.hidden = false;
  render(pane, outputPane("error", message));
}
