// Behavioural gate for the dashboard. Distinct from an axe scan on purpose.
//
// An accessibility scan only proves the markup is well-formed. It happily
// passes a page whose data never arrives: the rewrite that motivated this
// file had four `if (!pane) return;` guards in a row, each turning a broken
// lookup into silence, and axe reported zero violations on every one of
// them. The pane simply never appeared and the page looked perfect.
//
// So this asserts that each state actually renders, and that the disabled
// GitHub control says why. Run against a live server:
//
//   node scripts/dashboard-gate.mjs <baseUrl>

import { chromium } from "playwright";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const BASE = process.argv[2] || "http://127.0.0.1:18473";
const require = createRequire(import.meta.url);
const AXE_PATH = require.resolve("axe-core/axe.min.js");
const AXE = readFileSync(AXE_PATH, "utf8");

let failures = 0;
const check = (ok, label, detail = "") => {
  if (!ok) failures++;
  console.log(`${ok ? "PASS" : "FAIL"}  ${label}${detail ? ` — ${detail}` : ""}`);
};

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM_PATH || "/usr/bin/chromium",
  args: ["--no-sandbox", "--disable-dev-shm-usage"],
});

const newPage = async (viewport = { width: 1024, height: 820 }) => {
  const ctx = await browser.newContext({ viewport });
  return { ctx, page: await ctx.newPage() };
};

/** Run axe over the current DOM, returning violation ids. */
const axeViolations = async (page) => {
  await page.addScriptTag({ content: AXE });
  return page.evaluate(async () => {
    const r = await window.axe.run(document, {
      runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"] },
    });
    return r.violations.map((v) => `${v.id}(${v.impact})`);
  });
};

/* 1. Populated: real numbers in the stats, real rows in the table. */
{
  const { ctx, page } = await newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto(`${BASE}/`, { waitUntil: "networkidle" });
  await page.waitForTimeout(600);

  const stats = await page.$$eval(".stat-card .value", (n) => n.map((e) => e.textContent));
  check(stats.length === 3, "three stat cards render", `got ${stats.length}`);
  check(
    stats.every((s) => s && s !== "—"),
    "no stat falls back to the em dash",
    stats.join(" | "),
  );

  const rows = await page.$$eval("#candidate-table tr", (n) => n.length);
  check(rows > 0, "candidate table has rows", `${rows} row(s)`);

  const scope = await page.$$eval("thead th", (n) => n.every((e) => e.scope === "col"));
  check(scope, "every table header declares scope=col");

  const noInline = await page.$$eval("[style]", (n) => n.length);
  check(noInline === 0, "no inline style attributes escape the token layer", `${noInline} found`);

  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth > window.innerWidth + 1,
  );
  check(!overflow, "page does not scroll horizontally at 1024px");

  const v = await axeViolations(page);
  check(v.length === 0, "axe: 0 violations (populated)", v.join(", "));
  check(errors.length === 0, "no uncaught page errors", errors.join("; "));
  await ctx.close();
}

/* 2. The output pane. This is the check that catches a silent no-op: the
 *    API answers 200, so a broken pane and a working one look identical
 *    from the network side, and only the DOM differs. */
{
  const { ctx, page } = await newPage();
  await page.goto(`${BASE}/`, { waitUntil: "networkidle" });
  await page.waitForTimeout(400);

  check(
    await page.evaluate(() => document.querySelector("#output")?.hidden === true),
    "output pane starts hidden",
  );

  const id = await page.$eval("#candidate-table tr .candidate-id", (e) => e.textContent.trim());
  await page.fill("#candidate-input", id);
  await page.click('[data-action="load"]');
  await page.waitForTimeout(900);

  const state = await page.evaluate(() => {
    const pane = document.querySelector("#output");
    return {
      hidden: pane?.hidden,
      kind: pane?.querySelector("[data-kind]")?.dataset.kind,
      length: pane?.textContent.trim().length ?? 0,
    };
  });
  check(state.hidden === false, "output pane is revealed after a lookup");
  check(state.kind === "result", "output pane reports the result state", String(state.kind));
  check(state.length > 0, "output pane has content", `${state.length} chars`);

  /* An empty field must say so rather than returning quietly. */
  await page.fill("#candidate-input", "   ");
  await page.click('[data-action="load"]');
  await page.waitForTimeout(300);
  const emptyKind = await page.evaluate(
    () => document.querySelector("#output [data-kind]")?.dataset.kind,
  );
  check(emptyKind === "error", "an empty candidate id reports an error", String(emptyKind));

  const v = await axeViolations(page);
  check(v.length === 0, "axe: 0 violations (output shown)", v.join(", "));
  await ctx.close();
}

/* 3. The GitHub control must not imply a capability the API refuses. */
{
  const { ctx, page } = await newPage();
  await page.goto(`${BASE}/`, { waitUntil: "networkidle" });
  await page.waitForTimeout(400);

  const sync = await page.evaluate(() => {
    const b = document.querySelector('[data-action="sync"]');
    return {
      exists: !!b,
      disabled: b?.disabled,
      reason: b?.getAttribute("data-reason"),
      described: !!document.querySelector(`#${b?.getAttribute("aria-describedby")}`),
    };
  });
  check(sync.exists, "the GitHub control is present, not hidden");
  check(sync.disabled === true, "it is disabled, because the endpoint answers 501");
  check(sync.reason === "not-implemented", "it carries a machine-readable reason");
  check(sync.described, "it is wired to a visible explanation");

  const status = await page.evaluate(() => {
    const r = fetch("/api/github/sync?candidate=x", { method: "POST" });
    return r.then((res) => res.status);
  });
  check(status === 501, "the endpoint really does refuse", `got ${status}`);
  await ctx.close();
}

/* 4. Empty and error states are distinguishable, and the error is retryable. */
{
  const { ctx, page } = await newPage();
  await page.route("**/api/candidates", (r) => r.fulfill({ json: [] }));
  await page.goto(`${BASE}/`, { waitUntil: "networkidle" });
  await page.waitForTimeout(500);
  const emptyText = await page.$eval("#candidate-table", (e) => e.textContent);
  check(/no candidates yet/i.test(emptyText), "empty state names itself");
  const v = await axeViolations(page);
  check(v.length === 0, "axe: 0 violations (empty)", v.join(", "));
  await ctx.close();
}
{
  const { ctx, page } = await newPage();
  await page.route("**/api/candidates", (r) =>
    r.fulfill({ status: 500, json: { detail: "database is locked" } }),
  );
  await page.goto(`${BASE}/`, { waitUntil: "networkidle" });
  await page.waitForTimeout(500);
  const errText = await page.$eval("#candidate-table", (e) => e.textContent);
  check(/could not load/i.test(errText), "error state says it failed to load");
  check(
    (await page.$$('[data-action="retry-candidates"]')).length === 1,
    "error state offers a retry",
  );
  const v = await axeViolations(page);
  check(v.length === 0, "axe: 0 violations (error)", v.join(", "));
  await ctx.close();
}

/* 5. Every breakpoint the plan names, and the scroll region stays reachable. */
for (const width of [320, 768, 1024, 1440]) {
  const { ctx, page } = await newPage({ width, height: 900 });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto(`${BASE}/`, { waitUntil: "networkidle" });
  await page.waitForTimeout(500);
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth > window.innerWidth + 1,
  );
  check(!overflow, `no horizontal page scroll at ${width}px`);
  const reachable = await page.evaluate(() => {
    const r = document.querySelector(".table-scroll");
    if (!r) return { focusable: false, named: false };
    const labelledBy = r.getAttribute("aria-labelledby");
    return {
      focusable: r.tabIndex === 0,
      named: !!(
        r.getAttribute("aria-label") ||
        (labelledBy && document.getElementById(labelledBy))
      ),
    };
  });
  check(reachable.focusable, `scrollable table region is focusable at ${width}px`);
  check(reachable.named, `scrollable table region has an accessible name at ${width}px`);
  const v = await axeViolations(page);
  check(v.length === 0, `axe: 0 violations at ${width}px`, v.join(", "));
  check(errors.length === 0, `no uncaught page errors at ${width}px`, errors.join("; "));
  await ctx.close();
}

await browser.close();

console.log(`\n${failures === 0 ? "all checks passed" : `${failures} check(s) failed`}`);
process.exit(failures === 0 ? 0 : 1);
