import { createApiClient } from "./api.mjs";
import {
  PREF_LOCAL_WATERMARKS,
  getSavedServerUrl,
  loadStoredToken,
} from "./credentials.mjs";
import { formatMessageSync } from "./l10n.mjs";
import { KEY_RE, effectiveItemVersion, serializeAnnotationItem, serializeRegularItem } from "./serialize.mjs";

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

function readLocalWatermarks(env) {
  try {
    const raw = JSON.parse(String(env.Zotero.Prefs.get(PREF_LOCAL_WATERMARKS, true) ?? "{}"));
    return raw && typeof raw === "object" && !Array.isArray(raw) ? { ...raw } : {};
  } catch {
    return {};
  }
}

function writeLocalWatermarks(env, map) {
  env.Zotero.Prefs.set(PREF_LOCAL_WATERMARKS, JSON.stringify(map), true);
}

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

// A trashed record is a deletion to sync; anything else is an item or an annotation.
function deltaKind(item) {
  if (item.deleted) {
    if (item.isRegularItem?.()) return "del-item";
    return item.isAnnotation?.() ? "del-ann" : null;
  }
  if (item.isRegularItem?.()) return "item";
  return item.isAnnotation?.() ? "ann" : null;
}

// A local-only (version 0) record has no Zotero version to compare with the cursor, so its
// `dateModified` stamp from the last sync says whether it changed since.
function unchangedLocally(marks, wmKey, stamp) {
  if (!stamp) return false;
  marks.next[wmKey] = stamp;
  return marks.prev[wmKey] === stamp;
}

// An annotation needs its parent item on the server, so an unchanged parent goes along.
async function addMissingParents(env, libID, delta) {
  const seen = new Set(delta.items.map((s) => s.itemKey));
  for (const ann of delta.annotations) {
    if (seen.has(ann.itemKey)) continue;
    const parent = env.Zotero.Items.getByLibraryAndKey?.(libID, ann.itemKey);
    const s = parent && !parent.deleted && parent.isRegularItem?.() ? await serializeRegularItem(env, parent) : null;
    if (s) {
      delta.items.push(s);
      seen.add(s.itemKey);
    }
  }
}

async function collectSyncDelta(env, { libID, libraryId, cursor, marks }) {
  const delta = { items: [], annotations: [], deletedItems: new Set(), deletedAnnotations: new Set(), maxCloudVersion: cursor };
  // includeDeleted: without it Zotero leaves trashed items out and no deletion is ever seen.
  for (const item of await env.Zotero.Items.getAll(libID, false, true)) {
    const ver = effectiveItemVersion(item);
    if (ver > delta.maxCloudVersion) delta.maxCloudVersion = ver;
    const kind = deltaKind(item);
    if (!kind || (ver > 0 && cursor > 0 && ver <= cursor)) continue;
    if (item.deleted && !KEY_RE.test(item.key)) continue;
    const stamp = String(item.dateModified ?? "").trim();
    if (ver === 0 && KEY_RE.test(item.key) && unchangedLocally(marks, `${libraryId}:${kind}:${item.key}`, stamp)) continue;
    if (kind === "del-item") delta.deletedItems.add(item.key);
    else if (kind === "del-ann") delta.deletedAnnotations.add(item.key);
    else if (kind === "item") {
      const s = await serializeRegularItem(env, item);
      if (s) delta.items.push(s);
    } else {
      const s = serializeAnnotationItem(env, item);
      if (s) delta.annotations.push(s);
    }
  }
  await addMissingParents(env, libID, delta);
  return delta;
}

function planFromDelta(delta) {
  const byVersion = (keyOf) => (a, b) => (a.itemVersion - b.itemVersion) || keyOf(a).localeCompare(keyOf(b));
  return buildSyncPlan({
    changedItems: [...delta.items].sort(byVersion((r) => r.itemKey)),
    changedAnns: [...delta.annotations].sort(byVersion((r) => r.annotationKey)),
    deletedItemKeys: [...delta.deletedItems].sort(),
    deletedAnnotationKeys: [...delta.deletedAnnotations].sort(),
  });
}

// Sends the plan in order; only the last batch carries `cursorVersion`, so a failed batch
// leaves the server cursor where it was and the next sync resends everything after it.
async function sendSyncPlan(client, { libraryId, plan, cursor, finalCursor }) {
  const totals = { cursorVersion: cursor, upsertedItems: 0, upsertedAnnotations: 0, deletedItems: 0, deletedAnnotations: 0 };
  for (let i = 0; i < plan.length; i += 1) {
    const step = plan[i];
    const payload = { libraryId, items: step.items, annotations: step.annotations };
    if (step.deletedItemKeys.length) payload.deletedItemKeys = step.deletedItemKeys;
    if (step.deletedAnnotationKeys.length) payload.deletedAnnotationKeys = step.deletedAnnotationKeys;
    if (i === plan.length - 1 && finalCursor > cursor) payload.cursorVersion = finalCursor;
    const res = await client.syncBatch(payload);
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

export async function syncLibrary(env, { libraryID, apiClient } = {}) {
  try {
    const libID = libraryID ?? env.Zotero.Libraries.userLibraryID;
    const libraryId = resolveLibraryId(env, libID);
    const client = apiClient ?? await buildClientFromStored(env);
    const cursor = Number((await client.getCursor(libraryId)).cursorVersion ?? 0);
    const marks = { prev: readLocalWatermarks(env), next: {} };
    for (const [k, v] of Object.entries(marks.prev)) {
      if (!k.startsWith(`${libraryId}:`)) marks.next[k] = v;
    }
    const delta = await collectSyncDelta(env, { libID, libraryId, cursor, marks });
    const finalCursor = delta.maxCloudVersion > cursor ? delta.maxCloudVersion : 0;
    const totals = await sendSyncPlan(client, { libraryId, plan: planFromDelta(delta), cursor, finalCursor });
    writeLocalWatermarks(env, marks.next);
    resetErrorNoticeState();
    return { libraryId, ...totals };
  } catch (error) {
    reportSyncErrorOnce(env, error);
    throw error;
  }
}

export async function buildClientFromStored(env) {
  const serverUrl = getSavedServerUrl(env);
  if (!serverUrl) throw new Error("fvoci server URL is not configured in Zotero Settings");
  const token = await loadStoredToken(env, serverUrl);
  if (!token) throw new Error("fvoci device token is missing from Zotero Login Manager");
  return createClient(env, { serverUrl, token });
}
