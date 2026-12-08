export const MAX_RETRIES = 3;
export const BASE_BACKOFF_MS = 300;
export const PEER_ROUTES = Object.freeze({
  visibility: (wsId) => `/api/v1/w/${encodeURIComponent(wsId)}/library/visibility`,
  cardCitation: (wsId, cardId) =>
    `/api/v1/w/${encodeURIComponent(wsId)}/cards/${encodeURIComponent(cardId)}/citations`,
});

export class FvociApiError extends Error {
  constructor(message, { status = 0, reason = null, retryable = false } = {}) {
    super(message);
    this.name = "FvociApiError";
    this.status = status;
    this.reason = reason;
    this.retryable = retryable;
  }
}

const isRetryable = (s) => s === 429 || s === 502 || s === 503 || s === 504;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function retryAfterMs(hdr) {
  if (!hdr) return null;
  const secs = Number(hdr.trim());
  return Number.isFinite(secs) && secs >= 0 ? Math.min(secs * 1000, 30_000) : null;
}

async function readError(resp) {
  const text = await resp.text();
  if (!text) return { detail: `HTTP ${resp.status}`, reason: null };
  try {
    const p = JSON.parse(text);
    if (p && typeof p === "object") {
      return {
        detail: typeof p.detail === "string" && p.detail ? p.detail : `HTTP ${resp.status}`,
        reason: typeof p.reason === "string" ? p.reason : null,
      };
    }
  } catch {
    return { detail: text.slice(0, 200), reason: null };
  }
  return { detail: `HTTP ${resp.status}`, reason: null };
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

  async function requestJson(method, path, body) {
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
        if (attempt < MAX_RETRIES) { await sleepImpl(BASE_BACKOFF_MS * (2 ** attempt)); continue; }
        throw new FvociApiError(`Network error calling ${path}: ${err.message}`, { retryable: true });
      }
      if (resp.ok) {
        if (resp.status === 204) return null;
        let data;
        try {
          data = await resp.json();
        } catch (err) {
          throw new FvociApiError(
            `Invalid JSON response from ${path}: ${err instanceof Error ? err.message : String(err)}`,
            { status: resp.status },
          );
        }
        if (data === null || typeof data !== "object") {
          throw new FvociApiError(`Unexpected payload from ${path}`, { status: resp.status });
        }
        return data;
      }
      const retryable = isRetryable(resp.status);
      const { detail, reason } = await readError(resp);
      if (retryable && attempt < MAX_RETRIES) {
        const delay = retryAfterMs(resp.headers?.get?.("retry-after")) ?? (BASE_BACKOFF_MS * (2 ** attempt));
        await sleepImpl(delay);
        continue;
      }
      throw new FvociApiError(detail, { status: resp.status, reason, retryable });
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
    citeOnCard: (wsId, cardId, payload) => requestJson("POST", PEER_ROUTES.cardCitation(wsId, cardId), payload),
  };
}
