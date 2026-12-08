import { createApiClient } from "./api.mjs";
import {
  PREF_LOCAL_WATERMARKS,
  getSavedServerUrl,
  loadStoredToken,
} from "./credentials.mjs";
import { formatMessageSync } from "./l10n.mjs";

export const MAX_ITEMS_PER_BATCH = 100;
export const MAX_ANNOTATIONS_PER_BATCH = 500;
export const MAX_DELETED_ITEMS_PER_BATCH = 100;
export const MAX_DELETED_ANNOTATIONS_PER_BATCH = 500;

const MAX_TITLE_CHARS = 2000;
const MAX_VENUE_CHARS = 1000;
const MAX_KEY_FIELD_CHARS = 256;
const MAX_AUTHORS = 500;
const MAX_COLLECTIONS = 100;
const MAX_COLLECTION_NAME_CHARS = 256;
const MAX_TAGS = 200;
const MAX_TAG_CHARS = 128;
const MAX_ANN_TEXT_CHARS = 20_000;
const MAX_ANN_LABEL_CHARS = 64;
const MAX_PAGE_INDEX = 100_000;
const MAX_RECTS = 512;
const MAX_PATHS = 256;
const MAX_PATH_POINTS = 2048;

const KEY_RE = /^[A-Z0-9]{8}$/;
const HEX_RE = /^#[0-9a-fA-F]{6}$/;
const ANN_TYPES = new Set(["highlight", "note", "image", "ink", "underline"]);
const VALID_ROTATIONS = new Set([0, 90, 180, 270]);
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

export function effectiveItemVersion(item) {
  const raw = Number(item?.version ?? 0);
  return Number.isSafeInteger(raw) && raw > 0 ? raw : 0;
}

function stripNul(raw) {
  const text = String(raw ?? "");
  if (!text.includes("\0")) return text;
  let out = "";
  for (let i = 0; i < text.length; i += 1) {
    if (text.charCodeAt(i) !== 0) out += text[i];
  }
  return out;
}

function clampCodePoints(text, maxChars) {
  if (text.length <= maxChars) return text;
  return [...text].slice(0, maxChars).join("");
}

function cleanText(raw, maxChars, trim = true) {
  const stripped = stripNul(raw);
  const normalized = trim ? stripped.trim() : stripped;
  if (!normalized) return undefined;
  return clampCodePoints(normalized, maxChars);
}

function cleanLabel(raw, maxChars) {
  const text = String(raw ?? "");
  let out = "";
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (code >= 0x20 && !(code >= 0x7f && code <= 0x9f)) out += text[i];
  }
  const trimmed = out.trim();
  if (!trimmed) return null;
  return clampCodePoints(trimmed, maxChars);
}

function extractYear(raw) {
  const s = String(raw ?? "");
  for (let i = 0; i + 4 <= s.length; i += 1) {
    const sub = s.slice(i, i + 4);
    if (/^\d{4}$/.test(sub)) return Number(sub);
  }
  return undefined;
}

function extractCitekey(item) {
  const direct = cleanText(item.getField?.("citationKey"), MAX_KEY_FIELD_CHARS);
  if (direct) return direct;
  for (const line of stripNul(item.getField?.("extra")).split(/\r?\n/)) {
    const idx = line.indexOf(":");
    if (idx > 0 && line.slice(0, idx).trim().toLowerCase() === "citation key") {
      const v = cleanText(line.slice(idx + 1), MAX_KEY_FIELD_CHARS);
      if (v) return v;
    }
  }
  return undefined;
}

function parsePosition(raw) {
  const p = typeof raw === "string" ? JSON.parse(raw) : raw;
  const pageIndex = Number(p?.pageIndex);
  if (!p || typeof p !== "object" || !Number.isInteger(pageIndex) || pageIndex < 0 || pageIndex > MAX_PAGE_INDEX) {
    throw new Error(`Annotation position requires an integer pageIndex in 0..=${MAX_PAGE_INDEX}`);
  }
  const rects = Array.isArray(p.rects)
    ? p.rects
      .filter((r) => Array.isArray(r) && r.length === 4 && r.every((n) => Number.isFinite(Number(n))))
      .slice(0, MAX_RECTS)
      .map((r) => r.map(Number))
    : [];
  const out = { pageIndex, rects };
  if (Array.isArray(p.paths)) {
    out.paths = p.paths
      .slice(0, MAX_PATHS)
      .map((st) => (Array.isArray(st)
        ? st
          .filter((pt) => Array.isArray(pt) && pt.length === 2 && pt.every((n) => Number.isFinite(Number(n))))
          .slice(0, MAX_PATH_POINTS)
          .map((pt) => pt.map(Number))
        : []));
  }
  if (p.rotation !== undefined && p.rotation !== null) {
    const rot = Number(p.rotation);
    if (VALID_ROTATIONS.has(rot)) out.rotation = rot;
  }
  return out;
}

async function resolveAttachmentKey(env, item) {
  const best = item.getBestAttachment ? await item.getBestAttachment() : null;
  if (best && !best.deleted && KEY_RE.test(best.key)) return best.key;
  for (const id of item.getAttachments ? item.getAttachments() : []) {
    const att = env.Zotero.Items.get(id);
    if (att && !att.deleted && KEY_RE.test(att.key)) return att.key;
  }
  return undefined;
}

export async function serializeRegularItem(env, item) {
  if (!KEY_RE.test(item?.key)) return null;
  const f = (n, maxChars) => cleanText(item.getField?.(n), maxChars);
  const authors = (item.getCreators?.() ?? []).map((c) => {
    if (c.fieldMode === 1 && c.lastName) {
      const literal = cleanText(c.lastName, MAX_VENUE_CHARS);
      return literal ? { literal } : {};
    }
    const e = {};
    const family = cleanText(c.lastName, MAX_VENUE_CHARS);
    const given = cleanText(c.firstName, MAX_VENUE_CHARS);
    if (family) e.family = family;
    if (given) e.given = given;
    return e;
  }).filter((e) => e.family || e.given || e.literal).slice(0, MAX_AUTHORS);
  const collections = [];
  const seenCols = new Set();
  for (const id of item.getCollections?.() ?? []) {
    if (collections.length >= MAX_COLLECTIONS) break;
    const c = env.Zotero.Collections.get(id);
    if (!c || !KEY_RE.test(c.key) || seenCols.has(c.key)) continue;
    const name = cleanLabel(c.name, MAX_COLLECTION_NAME_CHARS);
    if (name) {
      seenCols.add(c.key);
      collections.push({ key: c.key, name });
    }
  }
  const tags = [];
  const seenTags = new Set();
  for (const t of item.getTags?.() ?? []) {
    if (tags.length >= MAX_TAGS) break;
    const cleaned = cleanLabel(t?.tag, MAX_TAG_CHARS);
    if (cleaned && !seenTags.has(cleaned)) {
      seenTags.add(cleaned);
      tags.push(cleaned);
    }
  }
  const rec = { itemKey: item.key, itemVersion: effectiveItemVersion(item), collections, tags };
  const attKey = await resolveAttachmentKey(env, item);
  const title = f("title", MAX_TITLE_CHARS);
  const doi = f("DOI", MAX_KEY_FIELD_CHARS);
  const venue = f("publicationTitle", MAX_VENUE_CHARS)
    ?? f("proceedingsTitle", MAX_VENUE_CHARS)
    ?? f("bookTitle", MAX_VENUE_CHARS)
    ?? f("publisher", MAX_VENUE_CHARS);
  const year = extractYear(item.getField?.("date"));
  const citekey = extractCitekey(item);
  if (attKey) rec.attachmentKey = attKey;
  if (title) rec.title = title;
  if (authors.length) rec.authors = authors;
  if (year !== undefined) rec.year = year;
  if (doi) rec.doi = doi;
  if (venue) rec.venue = venue;
  if (citekey) rec.citekey = citekey;
  return rec;
}

export function serializeAnnotationItem(env, ann) {
  if (!KEY_RE.test(ann?.key)) return null;
  const att = ann.parentID ? env.Zotero.Items.get(ann.parentID) : null;
  const parent = att?.parentID ? env.Zotero.Items.get(att.parentID) : null;
  if (!att || att.deleted || !parent || parent.deleted || !parent.isRegularItem?.()) return null;
  const annType = String(ann.annotationType ?? "").trim().toLowerCase();
  if (!KEY_RE.test(parent.key) || !ANN_TYPES.has(annType)) return null;
  let position;
  try {
    position = parsePosition(ann.annotationPosition);
  } catch (err) {
    env.Zotero.logError(err);
    return null;
  }
  const rec = {
    annotationKey: ann.key,
    itemKey: parent.key,
    annotationType: annType,
    position,
    itemVersion: effectiveItemVersion(ann),
  };
  if (KEY_RE.test(att.key)) rec.attachmentKey = att.key;
  const text = cleanText(ann.annotationText, MAX_ANN_TEXT_CHARS, false);
  const comment = cleanText(ann.annotationComment, MAX_ANN_TEXT_CHARS, false);
  const pageLabel = cleanText(ann.annotationPageLabel, MAX_ANN_LABEL_CHARS);
  const sortIndex = cleanText(ann.annotationSortIndex, MAX_ANN_LABEL_CHARS);
  if (text) rec.text = text;
  if (comment) rec.comment = comment;
  if (ann.annotationColor && HEX_RE.test(ann.annotationColor)) rec.color = String(ann.annotationColor).toLowerCase();
  if (pageLabel) rec.pageLabel = pageLabel;
  if (sortIndex) rec.sortIndex = sortIndex;
  return rec;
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
