/** DOM helpers.
 *
 * The dashboard builds its markup with strings, which means the old
 * `innerHTML = \`- [${c.id}](...)\`` was a real injection point: a candidate
 * id containing `<` or a quote could break the row, and one containing a
 * tag could inject a node. `html` below is the only sanctioned way to
 * interpolate a value into a template, and it escapes. Interpolating raw
 * values by hand is the thing to look for in review.
 */

const ESCAPES = {
  "&": "&amp;",
  "<": "&lt;",
  ">": "&gt;",
  '"': "&quot;",
  "'": "&#39;",
};

/** Escape a value for interpolation into HTML text or a quoted attribute. */
export function esc(value) {
  if (value === null || value === undefined) return "";
  return String(value).replace(/[&<>"']/g, (c) => ESCAPES[c]);
}

/**
 * Tagged template that escapes every interpolated value.
 *
 *   html`<td>${row.id}</td>`            // escaped
 *   rawHtml(`<b>${trusted}</b>`)        // opt out, only for markup we wrote
 *
 * Arrays are joined, so `${rows.map(renderRow)}` works. Values that are
 * already `RawHtml` pass through untouched.
 */
class RawHtml {
  constructor(value) {
    this.value = String(value);
  }
  toString() {
    return this.value;
  }
}

/** Mark a string as already-safe markup. Only ever wrap markup this
 * codebase produced — never a value that came off the network. */
export function rawHtml(value) {
  return new RawHtml(value);
}

function interpolate(value) {
  if (value instanceof RawHtml) return value.value;
  if (Array.isArray(value)) return value.map(interpolate).join("");
  return esc(value);
}

export function html(strings, ...values) {
  let out = strings[0];
  for (let i = 0; i < values.length; i++) {
    out += interpolate(values[i]) + strings[i + 1];
  }
  // RawHtml, not a bare string: a component's template is composed from other
  // components' templates, and returning a plain string meant the outer
  // template escaped the inner one's markup into visible text. Returning
  // RawHtml makes nesting safe and costs nothing at the sink, where String()
  // unwraps it for innerHTML.
  return new RawHtml(out);
}

/** Replace a container's children with a markup string. */
export function render(container, markup) {
  container.innerHTML = String(markup);
}

/** Read a JSON API response, tolerating a non-JSON error body. */
export async function readJson(res) {
  const text = await res.text();
  if (!text) return null;
  try {
    return JSON.parse(text);
  } catch {
    return { raw: text };
  }
}

/** Format a number for display, falling back to an em dash for null. */
export function num(value) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—";
  return Number(value).toLocaleString();
}

/** Format a percentage to one decimal, or an em dash when it is undefined. */
export function pct(value) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—";
  return `${Number(value).toFixed(1)}%`;
}
