import assert from "node:assert/strict";
import { beforeEach, describe, it } from "node:test";

import * as credentialsMod from "../modules/credentials.mjs";
import * as syncMod from "../modules/sync.mjs";
import { sendSyncPlan } from "../modules/syncPlan.mjs";
import { SERVER, annotationItem, attachmentItem, createUpstreamEnv, recordingServer, regularItem } from "./upstream-fakes.mjs";

// `POST /api/v1/library/sync` accepts at most 4 MiB (`crates/server/src/api/library_sync.rs:36`).
const SERVER_LIMIT = 4 * 1024 * 1024;
const utf8 = (text) => new TextEncoder().encode(text).length;

// One paper with `count` highlights whose quote and comment are long Korean text: 3 bytes a
// character in UTF-8, so a count-only batch of 500 is far over the limit.
async function longHighlights(count, { limitBytes = SERVER_LIMIT, slowBytes = Infinity, extra = [], unsettled } = {}) {
  const items = [regularItem({ id: 1, key: "PARENT01", version: 9 }), attachmentItem({ id: 2, key: "ATTACH01", parentID: 1 })];
  for (let i = 0; i < count; i += 1) {
    items.push(annotationItem({
      id: 100 + i, key: `ANN${String(i).padStart(5, "0")}`, parentID: 2,
      text: "가".repeat(1700), comment: "나".repeat(1700),
    }));
  }
  const server = recordingServer({ limitBytes, slowBytes, unsettled });
  const z = createUpstreamEnv({ items: [...items, ...extra], fetchImpl: server.fetch });
  await credentialsMod.saveConnection(z.env, { serverUrl: SERVER, token: "fvoci_dav_size" });
  return { z, server };
}

const sentAnnotations = (server) => server.batches.flatMap((b) => b.annotations.map((a) => a.annotationKey));

describe("sync batches stay under the request body limit", () => {
  beforeEach(() => syncMod.resetErrorNoticeState());

  it("long annotations are cut into batches by UTF-8 size as well as by count", async () => {
    const { z, server } = await longHighlights(500);
    await syncMod.syncLibrary(z.env);
    assert.equal(server.rejected, 0, "no batch was refused as too large");
    assert.ok(server.batches.length > 1);
    assert.ok(server.requests.filter((r) => r.method === "POST").every((r) => utf8(r.body) <= SERVER_LIMIT));
    assert.equal(new Set(sentAnnotations(server)).size, 500);
    assert.equal(server.batches[0].items[0].itemKey, "PARENT01", "the paper goes no later than its annotations");
  });

  it("a 413 from a proxy with a lower limit splits the batch until it fits", async () => {
    const { z, server } = await longHighlights(120, { limitBytes: 512 * 1024 });
    const res = await syncMod.syncLibrary(z.env);
    assert.ok(server.rejected > 0, "the proxy refused the first, larger batches");
    assert.equal(new Set(sentAnnotations(server)).size, 120);
    assert.equal(res.upsertedAnnotations, 120);
    assert.deepEqual(server.batches.map((b) => b.cursorVersion), [...server.batches.slice(1).map(() => undefined), 9],
      "only the last accepted batch moves the cursor");
  });

  it("one annotation larger than any request is left out and logged, and the rest still syncs", async () => {
    const paths = Array.from({ length: 256 }, () => Array.from({ length: 4096 }, (_, i) => 1000.123456 + i));
    const ink = annotationItem({ id: 9000, key: "HUGEINK1", parentID: 2, type: "ink", position: { pageIndex: 0, width: 2, paths } });
    const { z, server } = await longHighlights(3, { extra: [ink] });
    await syncMod.syncLibrary(z.env);
    assert.deepEqual(sentAnnotations(server).sort(), ["ANN00000", "ANN00001", "ANN00002"]);
    assert.ok(z.errors.some((e) => String(e?.message ?? e).includes("HUGEINK1")), "the skipped annotation is logged");
    assert.equal(server.rejected, 0);
  });

  it("a 408 for pace halves the next batch, down to one record, and lets it grow back after a success", async () => {
    // A link that brings about 400 KB before the server stops waiting: a batch of the paper
    // and 120 highlights (about 1.2 MB) is too slow whole.
    const slowBytes = 400 * 1024;
    const { z, server } = await longHighlights(120, { slowBytes });
    const res = await syncMod.syncLibrary(z.env);
    assert.equal(res.upsertedItems, 1);
    assert.equal(res.upsertedAnnotations, 120, "the slow link gets every highlight through");
    assert.equal(new Set(sentAnnotations(server)).size, 120);
    assert.ok(server.requests.filter((r) => r.method === "POST" && utf8(r.body) <= slowBytes).length >= 4);
    const { attempts } = server;
    assert.ok(attempts.some((a) => !a.taken), "the whole batch was too slow");
    attempts.forEach((attempt, i) => {
      const next = attempts[i + 1];
      if (!next) return;
      if (!attempt.taken) assert.ok(next.records <= Math.ceil(attempt.records / 2), `after a 408 the next is half: ${JSON.stringify(attempts)}`);
    });
    const grew = attempts.some((a, i) => a.taken && attempts.slice(i + 1).some((b) => b.records > a.records));
    assert.ok(grew, `after a success a batch is larger again: ${JSON.stringify(attempts)}`);
    assert.deepEqual(server.batches.map((b) => b.cursorVersion), [...server.batches.slice(1).map(() => undefined), 9],
      "only the last accepted batch moves the cursor");
    assert.equal(server.batches[0].items[0].itemKey, "PARENT01", "the paper goes no later than its highlights");
  });

  it("a record too slow alone fails the sync, leaves nothing out, and goes again on the next sync", async () => {
    const { z, server } = await longHighlights(3, { slowBytes: 1024 });
    await assert.rejects(syncMod.syncLibrary(z.env), (err) => err?.status === 408);
    assert.deepEqual(sentAnnotations(server), [], "no highlight got through, the small paper alone did");
    assert.ok(!z.errors.some((e) => String(e?.message ?? e).includes("too large")), "nothing is left out as too large");
    assert.equal(server.attempts.at(-1).records, 1, "it gave up at one record");
    server.slowBytes = Infinity;
    await syncMod.syncLibrary(z.env);
    assert.deepEqual(sentAnnotations(server).sort(), ["ANN00000", "ANN00001", "ANN00002"], "a faster link takes them next time");
  });

  it("a 408 on a record with deletions sends the deletions on their own first, in halves down to what gets through", async () => {
    // A link that brings 4 KB before the server stops waiting: the highlight (3 KB) and the
    // 500 deleted keys (5.5 KB) get through apart, the keys in two halves.
    const sent = [];
    const client = {
      syncBatch: async (payload) => {
        if (utf8(JSON.stringify(payload)) > 4 * 1024) throw Object.assign(new Error("too slow"), { status: 408 });
        sent.push(payload);
        return {};
      },
    };
    const gone = Array.from({ length: 500 }, (_, i) => `GONE${String(i).padStart(4, "0")}`);
    const plan = [{ items: [], annotations: [{ annotationKey: "ANN00001", itemKey: "PARENT01", text: "가".repeat(1000) }], deletedItemKeys: [], deletedAnnotationKeys: gone }];
    await sendSyncPlan(client, { libraryId: "users/42", plan, cursor: 0, finalCursor: 9, onSent: () => {}, skip: () => {} });
    assert.deepEqual(sent.flatMap((p) => p.deletedAnnotationKeys ?? []), gone, "every deletion got through, in order");
    assert.deepEqual(sent.map((p) => p.annotations.length), [0, 0, 1], "the deletions went ahead of the highlight, in halves");
    assert.equal(sent.at(-1).cursorVersion, 9, "the last batch moves the cursor");
  });

  it("tells the papers whose key was not settled in a batch that got through, though a later batch fails", async () => {
    const unsettled = (body) => body.items.map((item) => ({ libraryId: "users/42", itemKey: item.itemKey, wanted: "kim2026deep" }));
    const { z, server } = await longHighlights(3, { slowBytes: 1024, unsettled });
    await assert.rejects(syncMod.syncLibrary(z.env), (err) => err?.status === 408);
    assert.deepEqual(server.batches.map((b) => b.items.map((i) => i.itemKey)), [["PARENT01"]], "the paper alone got through");
    const told = z.alerts.filter((a) => a.title === "fvoci Citation Keys");
    assert.equal(told.length, 1, `the paper with no key is told: ${JSON.stringify(z.alerts)}`);
    assert.match(told[0].msg, /no key/);
  });
});
