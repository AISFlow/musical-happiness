export const MAX_RETRIES = 3;
export const BASE_BACKOFF_MS = 300;
// The server counts requests by the minute, so it asks for a minute's wait at most.
export const LONGEST_WAIT_MS = 60_000;
export const PEER_ROUTES = Object.freeze({
  visibility: (wsId) => `/api/v1/w/${encodeURIComponent(wsId)}/library/visibility`,
  cardCitation: (wsId, cardId) =>
    `/api/v1/w/${encodeURIComponent(wsId)}/cards/${encodeURIComponent(cardId)}/citations`,
});

export class FvociApiError extends Error {
  constructor(message, { status = 0, reason = null, retryable = false, pointers = [], mayBeDone = false } = {}) {
    super(message);
    this.name = "FvociApiError";
    this.status = status;
    this.reason = reason;
    this.retryable = retryable;
    // Which parts of the request the server refused, as JSON pointers (`/items/3/title`).
    this.pointers = pointers;
    // The server may have done it all the same, and asked again would do it twice.
    this.mayBeDone = mayBeDone;
  }
}

// What the server may answer otherwise in a moment. One that does not know the method or the
// HTTP version (501, 505) never will.
const isRetryable = (s) => s === 429 || (s >= 500 && s !== 501 && s !== 505);
// Refused before anything was done of it. A 503 says so only with the server's own reason: a
// proxy answers with a bare one where it lost a server that may have done it.
const isUntouched = (status, reason) => status === 429 || (status === 503 && reason === "database_busy");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const HTTP_DATES = [
  /^\w{3}, (?<day>\d\d) (?<month>\w{3}) (?<year>\d{4}) (?<time>\d\d:\d\d:\d\d) GMT$/,
  /^\w{6,9}, (?<day>\d\d)-(?<month>\w{3})-(?<year>\d\d) (?<time>\d\d:\d\d:\d\d) GMT$/,
  /^\w{3} (?<month>\w{3}) (?<day>[ \d]\d) (?<time>\d\d:\d\d:\d\d) (?<year>\d{4})$/,
];

// A date of HTTP in any of its three forms (RFC 9110, 5.6.7), all of them in UTC; NaN for others.
function httpDate(text) {
  const { day, month, year, time } = HTTP_DATES.map((form) => form.exec(text)?.groups).find(Boolean) ?? {};
  if (!MONTHS.includes(month)) return NaN;
  const at = (y) => Date.UTC(y, MONTHS.indexOf(month), Number(day), ...time.split(":").map(Number));
  if (year.length === 4) return at(Number(year));
  // Two digits are of this century, but of the one before where that is over 50 years ahead.
  const now = new Date();
  const near = now.getUTCFullYear() - (now.getUTCFullYear() % 100) + Number(year);
  return at(near) > new Date(now).setUTCFullYear(now.getUTCFullYear() + 50) ? at(near - 100) : at(near);
}

// `Retry-After` in seconds or as a date (RFC 9110, 10.2.3); null where it says neither.
function retryAfterMs(hdr) {
  const text = hdr?.trim();
  if (!text) return null;
  if (/^\d+$/.test(text)) return Number(text) * 1000;
  const at = httpDate(text);
  return Number.isNaN(at) ? null : Math.max(0, at - Date.now());
}

// What a refusal says of itself. One that broke off in its body says its status alone: that
// stands, and what the server did is told by it as by a bare answer of a proxy.
async function readError(resp) {
  const text = await resp.text().catch(() => "");
  if (!text) return { detail: `HTTP ${resp.status}` };
  try {
    const p = JSON.parse(text);
    if (p && typeof p === "object") {
      return {
        detail: typeof p.detail === "string" && p.detail ? p.detail : `HTTP ${resp.status}`,
        reason: typeof p.reason === "string" ? p.reason : null,
        pointers: Array.isArray(p.errors) ? p.errors.map((e) => e?.pointer).filter((at) => typeof at === "string") : [],
      };
    }
  } catch {
    return { detail: text.slice(0, 200) };
  }
  return { detail: `HTTP ${resp.status}` };
}

// Reads `GET /library/sync/workspaces` once into the shape the plugin relies on. A
// `pinnedWorkspaceId` means the token reaches that workspace alone (and its WebDAV root).
function parseWorkspaces(data) {
  const list = Array.isArray(data?.workspaces) ? data.workspaces : [];
  const workspaces = list
    .filter((w) => typeof w?.id === "string" && w.id)
    .map((w) => ({ id: w.id, title: typeof w.title === "string" ? w.title : "" }));
  const pin = data?.pinnedWorkspaceId;
  return { workspaces, pinnedWorkspaceId: typeof pin === "string" && pin ? pin : null };
}

export function createApiClient({ serverUrl, token, fetchImpl = fetch, sleepImpl = sleep }) {
  const base = serverUrl.replace(/\/+$/, "");

  // `once`: done twice it leaves two, so it is sent again only where nothing was done of it:
  // not where the answer was lost, as the server may have done it.
  async function requestJson(method, path, body, { once = false } = {}) {
    const headers = {
      Authorization: `Bearer ${token}`,
      Accept: "application/json",
      "X-Requested-With": "XMLHttpRequest",
    };
    const init = { method, headers };
    if (body !== undefined) {
      headers["Content-Type"] = "application/json";
      init.body = JSON.stringify(body);
    }
    for (let attempt = 0; ; attempt += 1) {
      let resp;
      try {
        resp = await fetchImpl(`${base}${path}`, init);
      } catch (err) {
        if (!once && attempt < MAX_RETRIES) { await sleepImpl(BASE_BACKOFF_MS * (2 ** attempt)); continue; }
        throw new FvociApiError(`Network error calling ${path}: ${err.message}`, { retryable: true, mayBeDone: once });
      }
      if (resp.ok) {
        if (resp.status === 204) return null;
        let data;
        try {
          data = await resp.json();
        } catch (err) {
          throw new FvociApiError(
            `Invalid JSON response from ${path}: ${err instanceof Error ? err.message : String(err)}`,
            { status: resp.status, mayBeDone: once },
          );
        }
        if (data === null || typeof data !== "object") {
          throw new FvociApiError(`Unexpected payload from ${path}`, { status: resp.status, mayBeDone: once });
        }
        return data;
      }
      const retryable = isRetryable(resp.status);
      const { detail, reason, pointers } = await readError(resp);
      const delay = retryAfterMs(resp.headers?.get?.("retry-after")) ?? (BASE_BACKOFF_MS * (2 ** attempt));
      // Asked to wait longer than that, it is given up now rather than sent before its time.
      const again = once ? isUntouched(resp.status, reason) : retryable;
      if (again && attempt < MAX_RETRIES && delay <= LONGEST_WAIT_MS) {
        await sleepImpl(delay);
        continue;
      }
      throw new FvociApiError(detail, { status: resp.status, reason, retryable, pointers, mayBeDone: once && retryable && !again });
    }
  }

  return {
    getCursor: (libraryId) => requestJson("GET", `/api/v1/library/sync/cursor?${new URLSearchParams({ libraryId })}`),
    listWorkspaces: async () => parseWorkspaces(await requestJson("GET", "/api/v1/library/sync/workspaces")),
    syncBatch: (batch) => requestJson("POST", "/api/v1/library/sync", batch),
    searchCards: (wsId, q, limit = 20) =>
      requestJson(
        "GET",
        `/api/v1/w/${encodeURIComponent(wsId)}/library/sync/cards?${new URLSearchParams({ q, limit: String(Math.min(limit, 25)) })}`,
      ),
    setVisibility: (wsId, payload) => requestJson("POST", PEER_ROUTES.visibility(wsId), payload),
    citeOnCard: (wsId, cardId, payload) => requestJson("POST", PEER_ROUTES.cardCitation(wsId, cardId), payload, { once: true }),
  };
}
