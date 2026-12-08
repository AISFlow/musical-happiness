import { createApiClient } from "./api.mjs";
import { getSavedServerUrl, loadStoredToken } from "./credentials.mjs";

export const MAX_ITEMS_PER_BATCH = 100;
export const MAX_ANNOTATIONS_PER_BATCH = 500;
const KEY_RE = /^[A-Z0-9]{8}$/;
const HEX_RE = /^#[0-9a-fA-F]{6}$/;
const ANN_TYPES = new Set(["highlight", "note", "image", "ink", "underline"]);
let lastShownError = null;

export function resetErrorNoticeState() { lastShownError = null; }

export function reportSyncErrorOnce(env, error, title = "fvoci Sync Error") {
  env.Zotero.logError(error);
  const msg = error instanceof Error ? error.message : String(error);
  if (lastShownError === msg) return false;
  lastShownError = msg;
  env.Services.prompt?.alert?.(env.Zotero.getMainWindows?.()[0] ?? null, title, msg);
  return true;
}

export function resolveLibraryId(env, libraryID) {
  const lib = env.Zotero.Libraries.get(libraryID);
  if (lib?.libraryType === "group" && Number.isInteger(lib.groupID) && lib.groupID > 0) return `groups/${lib.groupID}`;
  const uid = Number(env.Zotero.Users?.getCurrentUserID?.() ?? 0);
  return `users/${Number.isInteger(uid) && uid > 0 ? uid : 1}`;
}

export function effectiveItemVersion(item) {
  const raw = Number(item.version ?? 0);
  if (Number.isInteger(raw) && raw > 0) return raw;
  const mod = Date.parse(String(item.dateModified ?? ""));
  return Number.isFinite(mod) && mod > 0 ? Math.max(1, Math.floor(mod / 1000)) : 1;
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
  const direct = String(item.getField?.("citationKey") ?? "").trim();
  if (direct) return direct;
  for (const line of String(item.getField?.("extra") ?? "").split(/\r?\n/)) {
    const idx = line.indexOf(":");
    if (idx > 0 && line.slice(0, idx).trim().toLowerCase() === "citation key") {
      const v = line.slice(idx + 1).trim();
      if (v) return v;
    }
  }
  return undefined;
}

function parsePosition(raw) {
  const p = typeof raw === "string" ? JSON.parse(raw) : raw;
  if (!p || typeof p !== "object" || !Number.isInteger(Number(p.pageIndex)) || Number(p.pageIndex) < 0) {
    throw new Error("Annotation position requires a non-negative integer pageIndex");
  }
  const rects = Array.isArray(p.rects)
    ? p.rects.filter((r) => Array.isArray(r) && r.length === 4 && r.every((n) => Number.isFinite(Number(n)))).map((r) => r.map(Number))
    : [];
  const out = { pageIndex: Number(p.pageIndex), rects };
  if (Array.isArray(p.paths)) {
    out.paths = p.paths.map((st) => Array.isArray(st) ? st.filter((pt) => Array.isArray(pt) && pt.length === 2 && pt.every((n) => Number.isFinite(Number(n)))).map((pt) => pt.map(Number)) : []);
  }
  if (p.rotation !== undefined && p.rotation !== null) out.rotation = Number(p.rotation);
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
  if (!KEY_RE.test(item.key)) return null;
  const f = (n) => String(item.getField?.(n) ?? "").trim() || undefined;
  const authors = (item.getCreators?.() ?? []).map((c) => {
    if (c.fieldMode === 1 && c.lastName) return { literal: String(c.lastName).trim() };
    const e = {};
    if (c.lastName) e.family = String(c.lastName).trim();
    if (c.firstName) e.given = String(c.firstName).trim();
    return e;
  }).filter((e) => e.family || e.given || e.literal);
  const collections = (item.getCollections?.() ?? []).map((id) => env.Zotero.Collections.get(id))
    .filter((c) => c && KEY_RE.test(c.key) && String(c.name ?? "").trim())
    .map((c) => ({ key: c.key, name: String(c.name).trim() }));
  const tags = (item.getTags?.() ?? []).map((t) => String(t?.tag ?? "").trim()).filter(Boolean);
  const rec = { itemKey: item.key, itemVersion: effectiveItemVersion(item), collections, tags };
  const attKey = await resolveAttachmentKey(env, item);
  const venue = f("publicationTitle") ?? f("proceedingsTitle") ?? f("bookTitle") ?? f("publisher");
  const year = extractYear(f("date"));
  const citekey = extractCitekey(item);
  if (attKey) rec.attachmentKey = attKey;
  if (f("title")) rec.title = f("title");
  if (authors.length) rec.authors = authors;
  if (year !== undefined) rec.year = year;
  if (f("DOI")) rec.doi = f("DOI");
  if (venue) rec.venue = venue;
  if (citekey) rec.citekey = citekey;
  return rec;
}

export function serializeAnnotationItem(env, ann) {
  if (!KEY_RE.test(ann.key)) return null;
  const att = ann.parentID ? env.Zotero.Items.get(ann.parentID) : null;
  const parent = att?.parentID ? env.Zotero.Items.get(att.parentID) : null;
  const annType = String(ann.annotationType ?? "").trim().toLowerCase();
  if (!parent || !KEY_RE.test(parent.key) || !ANN_TYPES.has(annType)) return null;
  const rec = {
    annotationKey: ann.key, itemKey: parent.key, annotationType: annType,
    position: parsePosition(ann.annotationPosition), itemVersion: effectiveItemVersion(ann),
  };
  if (att && KEY_RE.test(att.key)) rec.attachmentKey = att.key;
  if (ann.annotationText) rec.text = String(ann.annotationText);
  if (ann.annotationComment) rec.comment = String(ann.annotationComment);
  if (ann.annotationColor && HEX_RE.test(ann.annotationColor)) rec.color = String(ann.annotationColor).toLowerCase();
  if (ann.annotationPageLabel) rec.pageLabel = String(ann.annotationPageLabel);
  if (ann.annotationSortIndex) rec.sortIndex = String(ann.annotationSortIndex);
  return rec;
}

const chunk = (list, size) => Array.from({ length: Math.ceil(list.length / size) }, (_, i) => list.slice(i * size, (i + 1) * size));

export async function syncLibrary(env, { libraryID, apiClient } = {}) {
  try {
    const libID = libraryID ?? env.Zotero.Libraries.userLibraryID;
    const libraryId = resolveLibraryId(env, libID);
    const client = apiClient ?? await buildClientFromStored(env);
    let cursor = Number((await client.getCursor(libraryId)).cursorVersion ?? 0);
    const changedItems = [];
    const changedAnns = [];
    const seen = new Set();
    for (const item of await env.Zotero.Items.getAll(libID)) {
      if (item.deleted || (cursor > 0 && effectiveItemVersion(item) <= cursor)) continue;
      if (item.isRegularItem?.()) {
        const s = await serializeRegularItem(env, item);
        if (s) { changedItems.push(s); seen.add(s.itemKey); }
      } else if (item.isAnnotation?.()) {
        const s = serializeAnnotationItem(env, item);
        if (s) changedAnns.push(s);
      }
    }
    for (const ann of changedAnns) {
      if (!seen.has(ann.itemKey)) {
        const parent = env.Zotero.Items.getByLibraryAndKey?.(libID, ann.itemKey);
        const s = parent && !parent.deleted && parent.isRegularItem?.() ? await serializeRegularItem(env, parent) : null;
        if (s) { changedItems.push(s); seen.add(s.itemKey); }
      }
    }
    const itemBatches = chunk(changedItems, MAX_ITEMS_PER_BATCH);
    const annBatches = chunk(changedAnns, MAX_ANNOTATIONS_PER_BATCH);
    const plan = itemBatches.map((items, i) => ({ items, annotations: i === itemBatches.length - 1 ? (annBatches[0] ?? []) : [] }));
    for (const annotations of (itemBatches.length ? annBatches.slice(1) : annBatches)) plan.push({ items: [], annotations });
    let upsertedItems = 0;
    let upsertedAnnotations = 0;
    for (const { items, annotations } of plan) {
      const batchMax = Math.max(cursor, ...items.map((x) => x.itemVersion), ...annotations.map((x) => x.itemVersion));
      const res = await client.syncBatch({ libraryId, cursorVersion: batchMax, items, annotations });
      upsertedItems += Number(res.upsertedItems ?? items.length);
      upsertedAnnotations += Number(res.upsertedAnnotations ?? annotations.length);
      cursor = Number(res.cursorVersion ?? batchMax);
    }
    resetErrorNoticeState();
    return { libraryId, cursorVersion: cursor, upsertedItems, upsertedAnnotations };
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
  return createApiClient({ serverUrl, token, fetchImpl: env.fetch });
}
