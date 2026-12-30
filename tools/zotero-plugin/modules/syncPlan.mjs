// Cuts a sync delta into `POST /api/v1/library/sync` batches the server takes, and sends them.
// A batch holds at most 100 papers, 500 annotations and 100 + 500 deleted keys
// (`crates/model/src/library_sync/types.rs:12-21`) and 4 MiB of JSON
// (`crates/server/src/api/library_sync.rs:36`); one annotation may carry 40,000 characters of
// text and comment, so the count alone does not keep a batch under the size.
export const MAX_ITEMS_PER_BATCH = 100;
export const MAX_ANNOTATIONS_PER_BATCH = 500;
export const MAX_DELETED_ITEMS_PER_BATCH = 100;
export const MAX_DELETED_ANNOTATIONS_PER_BATCH = 500;
// Leaves room under the 4 MiB limit for the envelope and the deleted keys riding along.
export const MAX_BATCH_BYTES = 3.5 * 1024 * 1024;

// The UTF-8 size of a string as the server will read it.
export function utf8Length(text) {
  let n = 0;
  for (let i = 0; i < text.length; i += 1) {
    const c = text.charCodeAt(i);
    if (c < 0x80) n += 1;
    else if (c < 0x800) n += 2;
    else if (c >= 0xd800 && c <= 0xdbff && (text.charCodeAt(i + 1) & 0xfc00) === 0xdc00) {
      n += 4;
      i += 1;
    } else n += 3;
  }
  return n;
}

const emptyStep = () => ({ items: [], annotations: [], deletedItemKeys: [], deletedAnnotationKeys: [] });
const chunk = (list, size) => Array.from({ length: Math.ceil(list.length / size) }, (_, i) => list.slice(i * size, (i + 1) * size));

// Papers first, then annotations, so no annotation arrives before its paper: the server checks
// the parent inside the batch's transaction. A record bigger than a whole batch is left out,
// and so are the annotations of a paper left out.
function packUpserts(items, annotations, skip) {
  const steps = [];
  const leftOut = new Set();
  let step = emptyStep();
  let bytes = 0;
  const flush = () => {
    if (step.items.length || step.annotations.length) steps.push(step);
    step = emptyStep();
    bytes = 0;
  };
  for (const [field, list, max] of [["items", items, MAX_ITEMS_PER_BATCH], ["annotations", annotations, MAX_ANNOTATIONS_PER_BATCH]]) {
    for (const rec of list) {
      if (field === "annotations" && leftOut.has(rec.itemKey)) continue;
      const size = utf8Length(JSON.stringify(rec)) + 1;
      if (size > MAX_BATCH_BYTES) {
        skip(field, rec, `is too large for one sync request (${size} bytes)`);
        if (field === "items") leftOut.add(rec.itemKey);
        continue;
      }
      if (step[field].length >= max || bytes + size > MAX_BATCH_BYTES) flush();
      step[field].push(rec);
      bytes += size;
    }
  }
  flush();
  return steps;
}

// Deletions go first, or with the first batch when they fit in one: a paper's deletion takes
// its annotations on the server, and an annotation moved to another paper is sent after it.
// With nothing to send but a newer Zotero version (a changed note or attachment), one empty
// batch still moves the server cursor.
export function planFromDelta(delta, { cursor, finalCursor, skip }) {
  const byVersion = (keyOf) => (a, b) => (a.itemVersion - b.itemVersion) || keyOf(a).localeCompare(keyOf(b));
  const plan = packUpserts(
    [...delta.items].sort(byVersion((r) => r.itemKey)),
    [...delta.annotations].sort(byVersion((r) => r.annotationKey)),
    skip,
  );
  const delItems = chunk([...new Set(delta.deletedItems)].sort(), MAX_DELETED_ITEMS_PER_BATCH);
  const delAnns = chunk([...new Set(delta.deletedAnnotations)].sort(), MAX_DELETED_ANNOTATIONS_PER_BATCH);
  const delCount = Math.max(delItems.length, delAnns.length);
  const dels = Array.from({ length: delCount }, (_, i) => ({ ...emptyStep(), deletedItemKeys: delItems[i] ?? [], deletedAnnotationKeys: delAnns[i] ?? [] }));
  if (delCount === 1 && plan.length) Object.assign(plan[0], { deletedItemKeys: dels[0].deletedItemKeys, deletedAnnotationKeys: dels[0].deletedAnnotationKeys });
  else plan.unshift(...dels);
  if (!plan.length && finalCursor > cursor) plan.push(emptyStep());
  return plan;
}

// A proxy in front of the server may take less than 4 MiB: a batch it refuses with 413 is
// halved, deletions staying in the first half, until one record alone is refused; that record
// is left out (with its annotations, for a paper) and the rest goes on.
function splitRefused(step, queue, skip) {
  const records = [...step.items.map((r) => ["items", r]), ...step.annotations.map((r) => ["annotations", r])];
  const deletes = step.deletedItemKeys.length + step.deletedAnnotationKeys.length > 0;
  if (records.length > 1 || (records.length === 1 && deletes)) {
    const half = records.length === 1 ? 0 : Math.ceil(records.length / 2);
    const first = { ...emptyStep(), deletedItemKeys: step.deletedItemKeys, deletedAnnotationKeys: step.deletedAnnotationKeys };
    const second = emptyStep();
    records.forEach(([field, rec], i) => (i < half ? first : second)[field].push(rec));
    return [first, second];
  }
  if (!records.length) return null;
  const [field, rec] = records[0];
  skip(field, rec, "is too large for one sync request");
  if (field === "items") leaveOutAnnotations(queue, new Set([rec.itemKey]));
  return [];
}

// The annotations of a paper left out go with it: the server takes none without its paper. A
// step that held nothing else goes too.
function leaveOutAnnotations(steps, papers) {
  for (const step of steps) step.annotations = step.annotations.filter((a) => !papers.has(a.itemKey));
  steps.splice(0, steps.length, ...steps.filter((step) => recordCount(step) + deletionCount(step)));
}

// A batch is applied whole or not at all, and a 400 names each record it was refused for:
// those are left out and the rest is sent again. One that names no record is about the request
// itself: null, and it fails the sync. The server writes the whole path as one name of a JSON
// pointer, its slashes escaped (`/items~13~1title`; `refuse` in `crates/model/src/refusal.rs`),
// and `/items/3/title` is read as well.
function withoutRefused(step, err, queue, skip) {
  const refused = new Set();
  for (const pointer of err.pointers ?? []) {
    const place = pointer.replaceAll("~1", "/");
    const [, field, at] = /^\/(items|annotations)\/(\d+)(?:\/|$)/.exec(place) ?? [];
    const rec = field && step[field][Number(at)];
    if (!rec || refused.has(rec)) continue;
    refused.add(rec);
    skip(field, rec, `was refused at ${place} (${err.message.slice(0, 200)})`);
  }
  if (!refused.size) return null;
  const papers = new Set(step.items.filter((rec) => refused.has(rec)).map((rec) => rec.itemKey));
  const rest = [{ ...step, items: step.items.filter((r) => !refused.has(r)), annotations: step.annotations.filter((r) => !refused.has(r)) }];
  leaveOutAnnotations(rest, papers);
  leaveOutAnnotations(queue, papers);
  return rest;
}

const recordCount = (step) => step.items.length + step.annotations.length;

// The first `most` records of `step`, with its deletions, and the rest: papers stay before
// their annotations, which follow them in a step.
function cutStep(step, most) {
  const first = { ...emptyStep(), deletedItemKeys: step.deletedItemKeys, deletedAnnotationKeys: step.deletedAnnotationKeys };
  const rest = emptyStep();
  const items = step.items.length;
  first.items = step.items.slice(0, most);
  rest.items = step.items.slice(most);
  first.annotations = step.annotations.slice(0, Math.max(0, most - items));
  rest.annotations = step.annotations.slice(Math.max(0, most - items));
  return [first, rest];
}

// A 408 (`request_too_slow`) says the link brought the batch slower than the server waits
// for a body of its size: a batch with deletions sends them on their own first, as a 413
// does; records are cut in half and sent again, down to one paper or annotation, and
// deletions alone in halves, down to one key. One alone too slow fails the sync. Each
// batch that gets through lets the next hold twice as many records again, until no step
// is cut.
const MOST_RECORDS = MAX_ITEMS_PER_BATCH + MAX_ANNOTATIONS_PER_BATCH;

const deletionCount = (step) => step.deletedItemKeys.length + step.deletedAnnotationKeys.length;

// The pieces a batch with deletions that was too slow is sent again in, in order: its
// deletions ahead of its records, or deletions alone in halves; null for one key alone.
function splitSlowDeletions(step) {
  if (recordCount(step)) {
    const deletions = { ...emptyStep(), deletedItemKeys: step.deletedItemKeys, deletedAnnotationKeys: step.deletedAnnotationKeys };
    return [deletions, { ...step, deletedItemKeys: [], deletedAnnotationKeys: [] }];
  }
  const keys = [...step.deletedItemKeys.map((k) => ["deletedItemKeys", k]), ...step.deletedAnnotationKeys.map((k) => ["deletedAnnotationKeys", k])];
  if (keys.length < 2) return null;
  const half = Math.ceil(keys.length / 2);
  const first = emptyStep();
  const second = emptyStep();
  keys.forEach(([field, key], i) => (i < half ? first : second)[field].push(key));
  return [first, second];
}

// Sends the plan in order; only the last batch carries `cursorVersion`, so a failed batch
// leaves the server cursor where it was. Each applied batch is recorded, so the next sync
// sends again only what did not get through.
export async function sendSyncPlan(client, { libraryId, plan, cursor, finalCursor, onSent, skip }) {
  const totals = { cursorVersion: cursor, upsertedItems: 0, upsertedAnnotations: 0, deletedItems: 0, deletedAnnotations: 0, unsettled: [] };
  const queue = [...plan];
  let most = MOST_RECORDS;
  while (queue.length) {
    let step = queue.shift();
    if (recordCount(step) > most) {
      const [first, rest] = cutStep(step, most);
      queue.unshift(rest);
      step = first;
    }
    const payload = { libraryId, items: step.items, annotations: step.annotations };
    if (step.deletedItemKeys.length) payload.deletedItemKeys = step.deletedItemKeys;
    if (step.deletedAnnotationKeys.length) payload.deletedAnnotationKeys = step.deletedAnnotationKeys;
    if (!queue.length && finalCursor > cursor) payload.cursorVersion = finalCursor;
    let res;
    try {
      res = await client.syncBatch(payload);
    } catch (err) {
      if (err?.status === 408 && deletionCount(step)) {
        const pieces = splitSlowDeletions(step);
        if (!pieces) throw err;
        queue.unshift(...pieces);
        continue;
      }
      if (err?.status === 408 && recordCount(step) > 1) {
        most = Math.ceil(recordCount(step) / 2);
        queue.unshift(step);
        continue;
      }
      let pieces = null;
      if (err?.status === 413) pieces = splitRefused(step, queue, skip);
      else if (err?.status === 400) pieces = withoutRefused(step, err, queue, skip);
      if (!pieces) throw err;
      queue.unshift(...pieces);
      if (!queue.length && finalCursor > cursor) queue.push(emptyStep());
      continue;
    }
    most = Math.min(most * 2, MOST_RECORDS);
    onSent(step, res);
    totals.upsertedItems += Number(res.upsertedItems ?? step.items.length);
    totals.upsertedAnnotations += Number(res.upsertedAnnotations ?? step.annotations.length);
    totals.deletedItems += Number(res.deletedItems ?? step.deletedItemKeys.length);
    totals.deletedAnnotations += Number(res.deletedAnnotations ?? step.deletedAnnotationKeys.length);
    if (res.cursorVersion !== undefined && res.cursorVersion !== null) totals.cursorVersion = Number(res.cursorVersion);
    if (Array.isArray(res.unsettled)) totals.unsettled.push(...res.unsettled);
  }
  return totals;
}
