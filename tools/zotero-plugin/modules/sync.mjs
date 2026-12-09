import { createApiClient } from "./api.mjs";
import { getSavedServerUrl, getSyncEpoch, loadStoredToken } from "./credentials.mjs";
import { formatMessageSync } from "./l10n.mjs";
import { effectiveItemVersion, serializeAnnotationItem, serializeRegularItem } from "./serialize.mjs";
import { collectSyncDelta, loadSyncRecord, recordSentBatch, saveSyncRecord } from "./syncRecord.mjs";

export { effectiveItemVersion, serializeAnnotationItem, serializeRegularItem };

export const MAX_ITEMS_PER_BATCH = 100;
export const MAX_ANNOTATIONS_PER_BATCH = 500;
export const MAX_DELETED_ITEMS_PER_BATCH = 100;
export const MAX_DELETED_ANNOTATIONS_PER_BATCH = 500;

let lastShownError = null;

export function resetErrorNoticeState() { lastShownError = null; }

export function reportSyncErrorOnce(env, error, title) {
  env.Zotero.logError(error);
  const msg = error instanceof Error ? error.message : String(error);
  if (lastShownError === msg) return false;
  lastShownError = msg;
  const heading = title || formatMessageSync(env, "fvoci-error-sync-title");
  env.Services.prompt?.alert?.(env.Zotero.getMainWindows?.()[0] ?? null, heading, msg);
  return true;
}

export function resolveLibraryId(env, libraryID) {
  const lib = env.Zotero.Libraries.get(libraryID);
  if (lib?.libraryType === "group" && Number.isInteger(lib.groupID) && lib.groupID > 0) return `groups/${lib.groupID}`;
  const uid = Number(env.Zotero.Users?.getCurrentUserID?.() ?? 0);
  return `users/${Number.isInteger(uid) && uid > 0 ? uid : 1}`;
}

const chunk = (list, size) => Array.from({ length: Math.ceil(list.length / size) }, (_, i) => list.slice(i * size, (i + 1) * size));

function buildSyncPlan({ changedItems, changedAnns, deletedItemKeys, deletedAnnotationKeys }) {
  const itemBatches = chunk(changedItems, MAX_ITEMS_PER_BATCH);
  const annBatches = chunk(changedAnns, MAX_ANNOTATIONS_PER_BATCH);
  const delItemBatches = chunk(deletedItemKeys, MAX_DELETED_ITEMS_PER_BATCH);
  const delAnnBatches = chunk(deletedAnnotationKeys, MAX_DELETED_ANNOTATIONS_PER_BATCH);

  const itemAnnPlan = itemBatches.map((items, i) => ({
    items,
    annotations: i === itemBatches.length - 1 ? (annBatches[0] ?? []) : [],
    deletedItemKeys: [],
    deletedAnnotationKeys: [],
  }));
  for (const annotations of (itemBatches.length ? annBatches.slice(1) : annBatches)) {
    itemAnnPlan.push({ items: [], annotations, deletedItemKeys: [], deletedAnnotationKeys: [] });
  }

  const delBatchCount = Math.max(delItemBatches.length, delAnnBatches.length);
  if (delBatchCount === 0) return itemAnnPlan;
  if (delBatchCount === 1 && itemAnnPlan.length > 0) {
    itemAnnPlan[0].deletedItemKeys = delItemBatches[0] ?? [];
    itemAnnPlan[0].deletedAnnotationKeys = delAnnBatches[0] ?? [];
    return itemAnnPlan;
  }
  const delPlan = Array.from({ length: delBatchCount }, (_, i) => ({
    items: [],
    annotations: [],
    deletedItemKeys: delItemBatches[i] ?? [],
    deletedAnnotationKeys: delAnnBatches[i] ?? [],
  }));
  return [...delPlan, ...itemAnnPlan];
}

export function createClient(env, { serverUrl, token }) {
  return createApiClient({ serverUrl, token, fetchImpl: env.fetch });
}

// With nothing to send but a newer Zotero version (a changed note or attachment), one empty
// batch still moves the server cursor.
function planFromDelta(delta, { cursor, finalCursor }) {
  const byVersion = (keyOf) => (a, b) => (a.itemVersion - b.itemVersion) || keyOf(a).localeCompare(keyOf(b));
  const plan = buildSyncPlan({
    changedItems: [...delta.items].sort(byVersion((r) => r.itemKey)),
    changedAnns: [...delta.annotations].sort(byVersion((r) => r.annotationKey)),
    deletedItemKeys: [...new Set(delta.deletedItems)].sort(),
    deletedAnnotationKeys: [...new Set(delta.deletedAnnotations)].sort(),
  });
  if (!plan.length && finalCursor > cursor) plan.push({ items: [], annotations: [], deletedItemKeys: [], deletedAnnotationKeys: [] });
  return plan;
}

// Sends the plan in order; only the last batch carries `cursorVersion`, so a failed batch
// leaves the server cursor where it was. Each applied batch is recorded, so the next sync
// sends again only what did not get through.
async function sendSyncPlan(client, { libraryId, plan, cursor, finalCursor, onSent }) {
  const totals = { cursorVersion: cursor, upsertedItems: 0, upsertedAnnotations: 0, deletedItems: 0, deletedAnnotations: 0 };
  for (let i = 0; i < plan.length; i += 1) {
    const step = plan[i];
    const payload = { libraryId, items: step.items, annotations: step.annotations };
    if (step.deletedItemKeys.length) payload.deletedItemKeys = step.deletedItemKeys;
    if (step.deletedAnnotationKeys.length) payload.deletedAnnotationKeys = step.deletedAnnotationKeys;
    if (i === plan.length - 1 && finalCursor > cursor) payload.cursorVersion = finalCursor;
    const res = await client.syncBatch(payload);
    onSent(step);
    totals.upsertedItems += Number(res.upsertedItems ?? step.items.length);
    totals.upsertedAnnotations += Number(res.upsertedAnnotations ?? step.annotations.length);
    totals.deletedItems += Number(res.deletedItems ?? step.deletedItemKeys.length);
    totals.deletedAnnotations += Number(res.deletedAnnotations ?? step.deletedAnnotationKeys.length);
    if (res.cursorVersion !== undefined && res.cursorVersion !== null) {
      totals.cursorVersion = Number(res.cursorVersion);
    }
  }
  return totals;
}

async function runSync(env, { libraryID, apiClient } = {}) {
  try {
    const libID = libraryID ?? env.Zotero.Libraries.userLibraryID;
    const libraryId = resolveLibraryId(env, libID);
    const client = apiClient ?? await buildClientFromStored(env);
    const cursor = Number((await client.getCursor(libraryId)).cursorVersion ?? 0);
    const serverUrl = getSavedServerUrl(env);
    const { doc, lib } = await loadSyncRecord(env, { serverUrl, libraryId, epoch: getSyncEpoch(env) });
    const delta = await collectSyncDelta(env, libID, lib);
    const finalCursor = delta.maxCloudVersion > cursor ? delta.maxCloudVersion : 0;
    const plan = planFromDelta(delta, { cursor, finalCursor });
    let totals;
    try {
      totals = await sendSyncPlan(client, { libraryId, plan, cursor, finalCursor, onSent: (step) => recordSentBatch(lib, delta, step) });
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
