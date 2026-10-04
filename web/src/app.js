/** Dashboard wiring.
 *
 * The rule this file follows: a fetch has three outcomes, and each renders
 * something the reader can tell apart — content, an empty state, or an
 * error with a retry. The old dashboard had none of that: it assigned
 * `innerHTML` from a fetch that could fail, so a dead server and a database
 * with no candidates looked identical, and a failed lookup left the word
 * "Loading..." on screen forever.
 *
 * The live region is `#output` in index.html. It is polite, so results are
 * announced without cutting off whatever the reader is doing.
 */

import { api, ApiError } from "./lib/api.js";
import { html, render } from "./lib/dom.js";
import { renderActionPanel, setBusy } from "./components/action-panel.js";
import {
  RETRY_SELECTOR,
  renderTable,
  tableError,
  tableSkeletons,
} from "./components/candidate-table.js";
import { renderStats, statSkeletons } from "./components/stat-card.js";
import {
  clearOutput,
  showError,
  showLoading,
  showResult,
} from "./components/output-pane.js";

const $ = (sel) => document.querySelector(sel);

/** One place that turns an ApiError into something worth reading. */
function describe(error) {
  if (error instanceof ApiError) {
    if (error.isNetwork) {
      return "The HireBridge server did not respond. Check that it is running, then try again.";
    }
    return error.message;
  }
  return "Something went wrong loading this view.";
}

/* ---- Stats ------------------------------------------------------------ */

async function loadStats() {
  const host = $("#stats");
  render(host, statSkeletons(3));
  try {
    renderStats(host, await api.stats());
  } catch (error) {
    render(
      host,
      html`
        <div class="state state-error" role="group" aria-label="Statistics failed to load">
          <span class="state-title">Could not load statistics</span>
          <p>${describe(error)}</p>
        </div>
      `,
    );
  }
}

/* ---- Candidates ------------------------------------------------------- */

async function loadCandidates() {
  const host = $("#candidate-table");
  render(host, tableSkeletons(3));
  try {
    renderTable(host, await api.candidates());
  } catch (error) {
    render(host, tableError(describe(error)));
  }
}

/* ---- Candidate lookup ------------------------------------------------- */

async function loadCandidate() {
  const input = $("#candidate-input");
  const id = input.value.trim();
  if (!id) {
    // Say why nothing happened instead of returning silently, which is what
    // the old `if (!id) return;` did.
    showError($("#output"), "Enter a candidate id first.");
    input.focus();
    return;
  }

  setBusy($("#action-panel-root"), true);
  showLoading($("#output"));
  try {
    showResult($("#output"), await api.candidate(id));
  } catch (error) {
    showError($("#output"), describe(error));
  } finally {
    setBusy($("#action-panel-root"), false);
  }
}

/* ---- Boot ------------------------------------------------------------- */

function wire() {
  renderActionPanel($("#action-panel-root"));

  $("#action-panel-root").addEventListener("click", (event) => {
    const target = event.target.closest("button");
    if (!target) return;
    if (target.dataset.action === "load") {
      event.preventDefault();
      loadCandidate();
    }
  });

  // Enter in the field submits, which is what a single-field form implies.
  $("#candidate-input").addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      loadCandidate();
    }
  });

  document.addEventListener("click", (event) => {
    if (event.target.closest(RETRY_SELECTOR)) {
      event.preventDefault();
      loadCandidates();
    }
  });

  clearOutput($("#output"));
}

function start() {
  wire();
  loadStats();
  loadCandidates();
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", start);
} else {
  start();
}
