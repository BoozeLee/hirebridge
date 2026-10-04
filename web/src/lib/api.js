/** API client.
 *
 * Every call goes through `request`, which turns a non-2xx or a network
 * failure into a thrown `ApiError` carrying the status. The old dashboard
 * did `await res.json()` with no check, so a 500 left the table permanently
 * empty and the output pane stuck on the word "Loading..." with no way to
 * tell a real empty result from a broken one. Callers must now choose what
 * to render for each of the three outcomes, which is the point.
 */

import { readJson } from "./dom.js";

export class ApiError extends Error {
  constructor(message, { status = 0, body = null, cause = null } = {}) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.body = body;
    this.cause = cause;
  }

  /** True when the server answered but declined to do the thing. */
  get isRefusal() {
    return this.status === 501;
  }

  /** True when we never got a usable answer at all. */
  get isNetwork() {
    return this.status === 0;
  }
}

async function request(path, options = {}) {
  let res;
  try {
    res = await fetch(path, {
      headers: { Accept: "application/json" },
      ...options,
    });
  } catch (cause) {
    throw new ApiError("Could not reach the HireBridge server.", {
      status: 0,
      cause,
    });
  }

  const body = await readJson(res);

  if (!res.ok) {
    const detail =
      (body && (body.detail || body.error)) ||
      `The server returned ${res.status} ${res.statusText}.`;
    throw new ApiError(detail, { status: res.status, body });
  }

  return body;
}

export const api = {
  stats: () => request("/api/stats"),
  candidates: () => request("/api/candidates"),
  candidate: (id) => request(`/api/candidate/${encodeURIComponent(id)}`),
  githubSync: (id) =>
    request(`/api/github/sync?candidate=${encodeURIComponent(id)}`, {
      method: "POST",
    }),
};
