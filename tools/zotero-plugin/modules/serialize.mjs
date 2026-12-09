// Turns Zotero items and annotations into the `POST /api/v1/library/sync` wire records, within
// the server's bounds (`crates/model/src/library_sync`).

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

export const KEY_RE = /^[A-Z0-9]{8}$/;
const HEX_RE = /^#[0-9a-fA-F]{6}$/;
const ANN_TYPES = new Set(["highlight", "note", "image", "ink", "underline"]);
const VALID_ROTATIONS = new Set([0, 90, 180, 270]);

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

export function clampCodePoints(text, maxChars) {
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

// Zotero stores an ink stroke as one flat `[x1, y1, x2, y2, …]` list (`zotero/reader`
// `src/common/types.ts:77`, drawn two numbers at a time in `src/pdf/lib/render.js:153-157`);
// the wire wants `[x, y]` points, at most 2048 to a path. A longer stroke goes on in the next
// path from its last point, so the line stays joined. The stroke `width` has no wire field.
const coord = (v) => (typeof v === "number" || (typeof v === "string" && v.trim()) ? Number(v) : Number.NaN);

function strokePoints(stroke) {
  const flat = Array.isArray(stroke) ? stroke.flat() : [];
  const points = [];
  for (let i = 0; i + 1 < flat.length; i += 2) {
    const x = coord(flat[i]);
    const y = coord(flat[i + 1]);
    if (Number.isFinite(x) && Number.isFinite(y)) points.push([x, y]);
  }
  return points;
}

function parseInkPaths(strokes) {
  const paths = [];
  for (const stroke of strokes) {
    const points = strokePoints(stroke);
    for (let start = 0; start < points.length && paths.length < MAX_PATHS; start += MAX_PATH_POINTS - 1) {
      paths.push(points.slice(start, start + MAX_PATH_POINTS));
      if (start + MAX_PATH_POINTS >= points.length) break;
    }
    if (paths.length >= MAX_PATHS) break;
  }
  return paths;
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
  if (Array.isArray(p.paths)) out.paths = parseInkPaths(p.paths);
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

// The attachment and paper an annotation hangs from, while both are live; the server keeps an
// annotation only under a synced paper.
export function annotationParents(env, ann) {
  const att = ann?.parentID ? env.Zotero.Items.get(ann.parentID) : null;
  const parent = att?.parentID ? env.Zotero.Items.get(att.parentID) : null;
  if (!att || att.deleted || !parent || parent.deleted || !parent.isRegularItem?.() || !KEY_RE.test(parent.key)) return null;
  return { att, parent };
}

export function serializeAnnotationItem(env, ann) {
  if (!KEY_RE.test(ann?.key)) return null;
  const { att, parent } = annotationParents(env, ann) ?? {};
  if (!parent) return null;
  const annType = String(ann.annotationType ?? "").trim().toLowerCase();
  if (!ANN_TYPES.has(annType)) return null;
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
