// What this Zotero profile has sent to the fvoci server, per library, and the delta to send next.
//
// Zotero erases annotations deleted in the reader (`reader.js:358`) and items removed by Empty
// Trash or its automatic empty (`items.js:1152-1232`): they leave no trashed row to find. The
// delete log is no help either, since Zotero's own sync clears it once zotero.org has the
// deletion (`syncEngine.js:1127,1584`). So the record keeps every key this profile sent, and a
// recorded key Zotero no longer has is a deletion. A key never sent from here is never deleted:
// another computer may have sent it before this one has pulled it from zotero.org.
//
// The server deletes a paper's annotations with it, so a paper that comes back from the trash
// is no longer recorded, and it and all its annotations are sent again.
//
// The record is a JSON file in the profile directory, as Zotero keeps its own reader state
// (`reader.js:43`): a pref above 1 MiB is refused (`Preferences.cpp@esr140:2601`).
import { KEY_RE, annotationParents, effectiveItemVersion, serializeAnnotationItem, serializeRegularItem } from "./serialize.mjs";

export const SYNC_RECORD_FILE = "fvoci-sync-state.json";
const RECORD_VERSION = 1;

export const syncRecordPath = (env) => `${env.Zotero.Profile.dir}${env.Zotero.isWin ? "\\" : "/"}${SYNC_RECORD_FILE}`;

// An entry is [state, stamp] for a paper and [state, stamp, paperKey] for an annotation; the
// state is "i" when the server has it and "d" when its trashing was sent.
function cleanEntries(raw, withParent) {
  const out = {};
  if (!raw || typeof raw !== "object") return out;
  for (const [key, e] of Object.entries(raw)) {
    if (!KEY_RE.test(key) || !Array.isArray(e) || !["i", "d"].includes(e[0]) || typeof e[1] !== "string") continue;
    if (withParent && typeof e[2] !== "string") continue;
    out[key] = withParent ? [e[0], e[1], e[2]] : [e[0], e[1]];
  }
  return out;
}

// A record for another server is dropped. A new Connect (`epoch`) may be another account
// behind the same server, and a server cursor below the one recorded means the server lost
// rows: either way every recorded stamp is cleared, so everything is sent once more, and the
// deletions still owed go out with it.
export async function loadSyncRecord(env, { serverUrl, libraryId, epoch, cursor }) {
  let doc;
  try {
    doc = JSON.parse(await env.Zotero.File.getContentsAsync(syncRecordPath(env)));
  } catch {
    doc = null;
  }
  if (!doc || typeof doc !== "object" || doc.v !== RECORD_VERSION || doc.serverUrl !== serverUrl
    || !doc.libraries || typeof doc.libraries !== "object") {
    doc = { v: RECORD_VERSION, serverUrl, libraries: {} };
  }
  const raw = doc.libraries[libraryId] ?? {};
  const lib = { epoch, cursor, items: cleanEntries(raw.items, false), anns: cleanEntries(raw.anns, true) };
  if (raw.epoch !== epoch || (Number.isSafeInteger(raw.cursor) && raw.cursor > cursor)) {
    for (const e of [...Object.values(lib.items), ...Object.values(lib.anns)]) e[1] = "";
  }
  doc.libraries[libraryId] = lib;
  return { doc, lib };
}

export async function saveSyncRecord(env, doc) {
  await env.Zotero.File.putContentsAsync(syncRecordPath(env), JSON.stringify(doc));
}

export async function dropSyncRecord(env) {
  await env.Zotero.File.removeIfExists(syncRecordPath(env));
}

const stampOf = (it) => `${effectiveItemVersion(it)}|${String(it.dateModified ?? "").trim()}`;

const sameEntry = (prev, next) => Boolean(prev) && prev.length === next.length && prev.every((v, i) => v === next[i]);

async function visitItem(env, item, lib, delta) {
  delta.seen.items.add(item.key);
  const entry = [item.deleted ? "d" : "i", stampOf(item)];
  if (sameEntry(lib.items[item.key], entry)) return;
  if (item.deleted) {
    delta.deletedItems.push(item.key);
  } else {
    const rec = await serializeRegularItem(env, item);
    if (!rec) return;
    delta.items.push(rec);
  }
  delta.next.items.set(item.key, entry);
}

// An annotation under a trashed or missing attachment or paper is not seen, so a recorded one
// is deleted below; an unsupported or unreadable one is seen and left as it is.
function visitAnnotation(env, ann, lib, delta) {
  const parent = annotationParents(env, ann)?.parent;
  if (!parent && !ann.deleted) return;
  delta.seen.anns.add(ann.key);
  const entry = [ann.deleted ? "d" : "i", stampOf(ann), parent?.key ?? ""];
  if (sameEntry(lib.anns[ann.key], entry)) return;
  if (ann.deleted) {
    delta.deletedAnnotations.push(ann.key);
  } else {
    const rec = serializeAnnotationItem(env, ann);
    if (!rec) return;
    delta.annotations.push(rec);
  }
  delta.next.anns.set(ann.key, entry);
}

// A recorded key Zotero no longer has was erased: delete what the server still holds, and
// forget a trashing that was already sent. A paper's deletion takes its annotations along.
function collectErasures(lib, delta) {
  for (const [key, [state]] of Object.entries(lib.items)) {
    if (delta.seen.items.has(key)) continue;
    if (state === "d") delete lib.items[key];
    else delta.deletedItems.push(key);
  }
  const goingPapers = new Set(delta.deletedItems);
  for (const [key, [state, , paperKey]] of Object.entries(lib.anns)) {
    if (delta.seen.anns.has(key)) continue;
    if (state === "d") delete lib.anns[key];
    else if (!goingPapers.has(paperKey)) delta.deletedAnnotations.push(key);
  }
}

// An annotation needs its paper on the server, so an unchanged paper goes along with it.
async function addMissingParents(env, libID, delta) {
  const present = new Set(delta.items.map((s) => s.itemKey));
  for (const ann of delta.annotations) {
    if (present.has(ann.itemKey)) continue;
    const parent = env.Zotero.Items.getByLibraryAndKey(libID, ann.itemKey);
    const rec = parent && !parent.deleted && parent.isRegularItem?.() ? await serializeRegularItem(env, parent) : null;
    if (!rec) continue;
    delta.items.push(rec);
    present.add(rec.itemKey);
    delta.next.items.set(rec.itemKey, ["i", stampOf(parent)]);
  }
}

export async function collectSyncDelta(env, libID, lib) {
  const delta = {
    items: [], annotations: [], deletedItems: [], deletedAnnotations: [], maxCloudVersion: 0,
    seen: { items: new Set(), anns: new Set() },
    next: { items: new Map(), anns: new Map() },
  };
  // includeDeleted: without it Zotero leaves trashed items out and no trashing is ever seen.
  for (const it of await env.Zotero.Items.getAll(libID, false, true)) {
    delta.maxCloudVersion = Math.max(delta.maxCloudVersion, effectiveItemVersion(it));
    if (!KEY_RE.test(it.key)) continue;
    if (it.isRegularItem?.()) await visitItem(env, it, lib, delta);
    else if (it.isAnnotation?.()) visitAnnotation(env, it, lib, delta);
  }
  collectErasures(lib, delta);
  await addMissingParents(env, libID, delta);
  return delta;
}

const setEntry = (map, key, entry) => {
  if (entry) map[key] = entry;
  else delete map[key];
};

// Records one batch the server applied, in the server's order: papers, then annotations, and
// the cursor the server reports after it.
export function recordSentBatch(lib, delta, step, res) {
  const cursor = Number(res?.cursorVersion);
  if (Number.isSafeInteger(cursor) && cursor >= 0) lib.cursor = cursor;
  for (const rec of step.items) setEntry(lib.items, rec.itemKey, delta.next.items.get(rec.itemKey));
  if (step.deletedItemKeys.length) {
    const gone = new Set(step.deletedItemKeys);
    for (const key of gone) setEntry(lib.items, key, delta.next.items.get(key));
    for (const [key, e] of Object.entries(lib.anns)) if (gone.has(e[2])) delete lib.anns[key];
  }
  for (const key of step.deletedAnnotationKeys) setEntry(lib.anns, key, delta.next.anns.get(key));
  for (const rec of step.annotations) setEntry(lib.anns, rec.annotationKey, delta.next.anns.get(rec.annotationKey));
}
