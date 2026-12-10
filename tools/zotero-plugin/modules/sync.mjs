import { FvociApiError, createApiClient } from "./api.mjs";
import { getSavedServerUrl, getSyncEpoch, loadStoredToken } from "./credentials.mjs";
import { formatMessageSync } from "./l10n.mjs";
import { effectiveItemVersion, serializeAnnotationItem, serializeRegularItem } from "./serialize.mjs";
import { planFromDelta, sendSyncPlan } from "./syncPlan.mjs";
import { collectSyncDelta, loadSyncRecord, recordSentBatch, saveSyncRecord } from "./syncRecord.mjs";

export { effectiveItemVersion, serializeAnnotationItem, serializeRegularItem };

let lastShownError = null;

export function resetErrorNoticeState() { lastShownError = null; }

// The Fluent id of what a failed request tells its reader, by the server's answer: never
// the server's English `detail`, which the error keeps for Zotero's error log. `null` for
// an error of the plugin's own (a setting to fix), which says itself.
function problemMessageId(error) {
  if (!(error instanceof FvociApiError)) return null;
  if (error.status === 0) return "fvoci-error-network";
  if (error.status === 401) return "fvoci-error-token";
  if (error.status === 403) return "fvoci-error-forbidden";
  if (error.status === 404) return "fvoci-error-gone";
  if (error.status === 429 || error.status >= 500) return "fvoci-error-later";
  return "fvoci-error-failed";
}

// What a failure shows its reader, in the reader's language.
export function problemText(env, error) {
  const id = problemMessageId(error);
  if (id) return formatMessageSync(env, id);
  return error instanceof Error ? error.message : String(error);
}

// Which failure an alert is for: the action (its heading) and what the server answered,
// not the words shown, which many failures share. The same failure again, a sync that
// keeps failing say, alerts once.
function failureKey(heading, error) {
  const answer = error instanceof FvociApiError ? [error.status, error.reason ?? ""] : [];
  return JSON.stringify([heading, ...answer, error instanceof Error ? error.message : String(error)]);
}

export function reportSyncErrorOnce(env, error, title) {
  env.Zotero.logError(error);
  const heading = title || formatMessageSync(env, "fvoci-error-sync-title");
  const key = failureKey(heading, error);
  if (lastShownError === key) return false;
  lastShownError = key;
  env.Services.prompt?.alert?.(env.Zotero.getMainWindows?.()[0] ?? null, heading, problemText(env, error));
  return true;
}

export function resolveLibraryId(env, libraryID) {
  const lib = env.Zotero.Libraries.get(libraryID);
  if (lib?.libraryType === "group" && Number.isInteger(lib.groupID) && lib.groupID > 0) return `groups/${lib.groupID}`;
  const uid = Number(env.Zotero.Users?.getCurrentUserID?.() ?? 0);
  return `users/${Number.isInteger(uid) && uid > 0 ? uid : 1}`;
}

// Retries wait on the plugin scope's timer: the shared module global has none
// (`mozJSModuleLoader.cpp@esr140:141-143`), while Zotero gives the plugin scope `setTimeout`.
export function createClient(env, { serverUrl, token }) {
  const sleepImpl = env.setTimeout ? (ms) => new Promise((resolve) => env.setTimeout(resolve, ms)) : undefined;
  return createApiClient({ serverUrl, token, fetchImpl: env.fetch, sleepImpl });
}

// A record too large for any request is left out of this sync and logged; the next sync
// tries it again.
const logSkipped = (env) => (field, rec, size) => {
  const what = field === "items" ? `item ${rec.itemKey}` : `annotation ${rec.annotationKey}`;
  env.Zotero.logError(new Error(`fvoci: ${what} is too large for one sync request${size ? ` (${size} bytes)` : ""} and was not sent`));
};

async function runSync(env, { libraryID, apiClient } = {}) {
  try {
    const libID = libraryID ?? env.Zotero.Libraries.userLibraryID;
    const libraryId = resolveLibraryId(env, libID);
    const client = apiClient ?? await buildClientFromStored(env);
    const cursor = Number((await client.getCursor(libraryId)).cursorVersion ?? 0);
    const serverUrl = getSavedServerUrl(env);
    const { doc, lib } = await loadSyncRecord(env, { serverUrl, libraryId, epoch: getSyncEpoch(env), cursor });
    const delta = await collectSyncDelta(env, libID, lib);
    const finalCursor = delta.maxCloudVersion > cursor ? delta.maxCloudVersion : 0;
    const skip = logSkipped(env);
    const plan = planFromDelta(delta, { cursor, finalCursor, skip });
    const onSent = (step, res) => recordSentBatch(lib, delta, step, res);
    let totals;
    try {
      totals = await sendSyncPlan(client, { libraryId, plan, cursor, finalCursor, onSent, skip });
    } finally {
      // An unsaved record costs only a resend next time, so it never fails the sync.
      await saveSyncRecord(env, doc).catch((err) => env.Zotero.logError(err));
    }
    resetErrorNoticeState();
    return { libraryId, ...totals };
  } catch (error) {
    reportSyncErrorOnce(env, error);
    throw error;
  }
}

// One sync at a time: the Tools menu and the settings pane share the running one, so two runs
// never send from the same record and then overwrite each other's.
let running = null;

export function syncLibrary(env, options = {}) {
  running ??= runSync(env, options).finally(() => { running = null; });
  return running;
}

export async function buildClientFromStored(env) {
  const serverUrl = getSavedServerUrl(env);
  if (!serverUrl) throw new Error("fvoci server URL is not configured in Zotero Settings");
  const token = await loadStoredToken(env, serverUrl);
  if (!token) throw new Error("fvoci device token is missing from Zotero Login Manager");
  return createClient(env, { serverUrl, token });
}
