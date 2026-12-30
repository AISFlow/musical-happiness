import { FvociApiError, createApiClient } from "./api.mjs";
import { getSavedServerUrl, getSyncEpoch, loadStoredToken } from "./credentials.mjs";
import { formatMessageSync } from "./l10n.mjs";
import { clampCodePoints, effectiveItemVersion, serializeAnnotationItem, serializeRegularItem } from "./serialize.mjs";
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
  if (error.mayBeDone) return "fvoci-error-may-be-done";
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

function showProblem(env, heading, error) {
  env.Services.prompt?.alert?.(env.Zotero.getMainWindows?.()[0] ?? null, heading, problemText(env, error));
}

export function reportSyncErrorOnce(env, error, title) {
  env.Zotero.logError(error);
  const heading = title || formatMessageSync(env, "fvoci-error-sync-title");
  const key = failureKey(heading, error);
  if (lastShownError === key) return false;
  lastShownError = key;
  showProblem(env, heading, error);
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

// What a sync leaves out, for its reader and for Zotero's error log: a record too large for any
// request, or one the server refused. It is not recorded as sent, so the next sync tries it again.
function leavingOut(env) {
  const left = [];
  const skip = (field, rec, why) => {
    const what = field === "items" ? `item ${rec.itemKey}` : `annotation ${rec.annotationKey}`;
    env.Zotero.logError(new Error(`fvoci: ${what} ${why} and was not sent`));
    left.push({ field, itemKey: rec.itemKey });
  };
  return { left, skip };
}

// The most papers one notice names: an alert taller than the screen has no button to close it.
const MOST_NAMED = 12;
// How much of a title it shows: one may be 2,000 characters long.
const TITLE_SHOWN = 120;

const titlesOf = (delta) => {
  const titles = new Map(delta.items.map((rec) => [rec.itemKey, rec.title]));
  return (itemKey) => {
    const title = titles.get(itemKey) || itemKey;
    const shown = clampCodePoints(title, TITLE_SHOWN);
    return shown === title ? title : `${shown}…`;
  };
};

function tell(env, headingId, intro, lines) {
  const named = lines.length > MOST_NAMED
    ? [...lines.slice(0, MOST_NAMED), formatMessageSync(env, "fvoci-notice-more", { count: lines.length - MOST_NAMED })]
    : lines;
  const heading = formatMessageSync(env, headingId);
  env.Services.prompt?.alert?.(env.Zotero.getMainWindows?.()[0] ?? null, heading, [...intro, ...named].join("\n"));
}

// The papers the server could give no citation key of their own (`unsettled`), each by its
// title: every key like the one each asked for is taken in the reader's fvoci library, so
// it keeps the key it had there, or has none.
function tellUnsettled(env, delta, unsettled) {
  const titleOf = titlesOf(delta);
  tell(env, "fvoci-keys-unsettled-title", [formatMessageSync(env, "fvoci-keys-unsettled-intro")], unsettled.map((item) => {
    const title = titleOf(item.itemKey);
    return item.kept
      ? formatMessageSync(env, "fvoci-keys-unsettled-kept", { title, key: item.kept })
      : formatMessageSync(env, "fvoci-keys-unsettled-none", { title });
  }));
}

// What was left out, by paper: a paper itself, or how many of its annotations.
function leftOutLines(env, delta, left) {
  const titleOf = titlesOf(delta);
  const papers = new Set(left.filter((one) => one.field === "items").map((one) => one.itemKey));
  const counts = new Map();
  for (const { field, itemKey } of left) {
    if (field === "annotations") counts.set(itemKey, (counts.get(itemKey) ?? 0) + 1);
  }
  return [
    ...[...papers].map(titleOf),
    ...[...counts].map(([itemKey, count]) => formatMessageSync(env, "fvoci-left-out-annotations", { title: titleOf(itemKey), count })),
  ];
}

// What Zotero has that the server has not, and the batches that would take it there.
async function readyToSync(env, { libraryID, apiClient } = {}) {
  const libID = libraryID ?? env.Zotero.Libraries.userLibraryID;
  const libraryId = resolveLibraryId(env, libID);
  const client = apiClient ?? await buildClientFromStored(env);
  const cursor = Number((await client.getCursor(libraryId)).cursorVersion ?? 0);
  const serverUrl = getSavedServerUrl(env);
  const { doc, lib } = await loadSyncRecord(env, { serverUrl, libraryId, epoch: getSyncEpoch(env), cursor });
  const delta = await collectSyncDelta(env, libID, lib);
  const finalCursor = delta.maxCloudVersion > cursor ? delta.maxCloudVersion : 0;
  const { left, skip } = leavingOut(env);
  const plan = planFromDelta(delta, { cursor, finalCursor, skip });
  return { client, libraryId, cursor, finalCursor, doc, lib, delta, plan, left, skip };
}

const sumOf = (plan, field) => plan.reduce((sum, step) => sum + step[field].length, 0);

// Says what a sync would send and leave out, and sends and records nothing. What the server
// would refuse is known only once it is sent.
export async function previewSync(env, options = {}) {
  try {
    const { libraryId, delta, plan, left } = await readyToSync(env, options);
    const counts = {
      items: sumOf(plan, "items"),
      annotations: sumOf(plan, "annotations"),
      deletedItems: sumOf(plan, "deletedItemKeys"),
      deletedAnnotations: sumOf(plan, "deletedAnnotationKeys"),
    };
    const some = Object.values(counts).some((count) => count > 0);
    const intro = some
      ? [formatMessageSync(env, "fvoci-preview-send", counts), formatMessageSync(env, "fvoci-preview-delete", counts)]
      : left.length ? [] : [formatMessageSync(env, "fvoci-preview-nothing")];
    if (left.length) intro.push(...(some ? [""] : []), formatMessageSync(env, "fvoci-preview-left-out"));
    tell(env, "fvoci-preview-title", intro, leftOutLines(env, delta, left));
    return { libraryId, ...counts, leftOut: left };
  } catch (error) {
    // Asked for by hand, it answers each time, also what a sync has told already.
    env.Zotero.logError(error);
    showProblem(env, formatMessageSync(env, "fvoci-preview-title"), error);
    throw error;
  }
}

async function runSync(env, options = {}) {
  try {
    const { client, libraryId, cursor, finalCursor, doc, lib, delta, plan, left, skip } = await readyToSync(env, options);
    // What each batch that got through said of its keys: told even when a later batch of the
    // sync fails, as the batches recorded sent are not sent again.
    const unsettled = [];
    const onSent = (step, res) => {
      recordSentBatch(lib, delta, step, res);
      if (Array.isArray(res.unsettled)) unsettled.push(...res.unsettled);
    };
    let totals;
    try {
      totals = await sendSyncPlan(client, { libraryId, plan, cursor, finalCursor, onSent, skip });
    } finally {
      // An unsaved record costs only a resend next time, so it never fails the sync.
      await saveSyncRecord(env, doc).catch((err) => env.Zotero.logError(err));
      if (unsettled.length) tellUnsettled(env, delta, unsettled);
      if (left.length) tell(env, "fvoci-left-out-title", [formatMessageSync(env, "fvoci-left-out-intro")], leftOutLines(env, delta, left));
    }
    resetErrorNoticeState();
    return { libraryId, ...totals, leftOut: left };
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
  if (!serverUrl) throw new Error("FVOCI server URL is not configured in Zotero Settings");
  const token = await loadStoredToken(env, serverUrl);
  if (!token) throw new Error("FVOCI device token is missing from Zotero Login Manager");
  return createClient(env, { serverUrl, token });
}
