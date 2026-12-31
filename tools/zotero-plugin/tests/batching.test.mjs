import assert from "node:assert/strict";
import { beforeEach, describe, it } from "node:test";

import { LONGEST_WAIT_MS, createApiClient } from "../modules/api.mjs";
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

  it("moves the cursor with the batch before, where a refused paper empties the last one", async () => {
    const sent = [];
    const client = {
      syncBatch: async (payload) => {
        if (payload.items.some((item) => item.itemKey === "BAD")) throw Object.assign(new Error("bad"), { status: 400, pointers: ["/items~11~1title"] });
        sent.push([payload.items.length, payload.annotations.length, payload.cursorVersion]);
        return {};
      },
    };
    const step = (items, annotations) => ({ items, annotations, deletedItemKeys: [], deletedAnnotationKeys: [] });
    const plan = [step([{ itemKey: "GOOD" }, { itemKey: "BAD" }], []), step([], [{ annotationKey: "A1", itemKey: "BAD" }])];
    await sendSyncPlan(client, { libraryId: "users/42", plan, cursor: 0, finalCursor: 9, onSent: () => {}, skip: () => {} });
    assert.deepEqual(sent, [[1, 0, 9]], "one batch, which is the last");
  });

  it("tells the papers whose key was not settled in a batch that got through, though a later batch fails", async () => {
    const unsettled = (body) => body.items.map((item) => ({ libraryId: "users/42", itemKey: item.itemKey, wanted: "kim2026deep" }));
    const { z, server } = await longHighlights(3, { slowBytes: 1024, unsettled });
    await assert.rejects(syncMod.syncLibrary(z.env), (err) => err?.status === 408);
    assert.deepEqual(server.batches.map((b) => b.items.map((i) => i.itemKey)), [["PARENT01"]], "the paper alone got through");
    const told = z.alerts.filter((a) => a.title === "FVOCI Citation Keys");
    assert.equal(told.length, 1, `the paper with no key is told: ${JSON.stringify(z.alerts)}`);
    assert.match(told[0].msg, /no key/);
  });
});

describe("a batch the server refuses a record of", () => {
  beforeEach(() => syncMod.resetErrorNoticeState());

  // As the server refuses (`check_bounds`): the whole batch, naming every field it cannot take,
  // the path to each written as one escaped name.
  const refusing = (server, bad) => async (url, init) => {
    const sent = url.endsWith("/api/v1/library/sync") ? JSON.parse(init.body) : { items: [], annotations: [] };
    const errors = ["items", "annotations"].flatMap((field) =>
      sent[field].flatMap((rec, i) => (bad.has(rec.annotationKey ?? rec.itemKey) ? [{ pointer: `/${field}~1${i}~1title` }, { pointer: `/${field}/${i}/tags` }] : [])));
    if (!errors.length) return server.fetch(url, init);
    return new Response(JSON.stringify({ detail: "too long", errors }), { status: 400 });
  };

  it("is sent again without it and without the annotations of a paper left out, and says which", async () => {
    const papers = Array.from({ length: 150 }, (_, i) => regularItem({ id: 1000 + i, key: `PAPER${String(i).padStart(3, "0")}`, version: 3, title: `Paper ${i}` }));
    const { z, server } = await longHighlights(4, { extra: [
      ...papers,
      attachmentItem({ id: 3, key: "ATTACH02", parentID: 1007 }),
      annotationItem({ id: 90, key: "ANNOFBAD", parentID: 3 }),
    ] });
    const bad = new Set(["PAPER007", "PAPER120", "ANN00002"]);
    z.env.fetch = refusing(server, bad);
    const res = await syncMod.syncLibrary(z.env);
    assert.equal(res.upsertedItems, 149, "every other paper got through");
    assert.deepEqual(sentAnnotations(server).sort(), ["ANN00000", "ANN00001", "ANN00003"]);
    assert.equal(server.batches.at(-1).cursorVersion, 9, "the last batch moves the cursor");
    assert.equal(z.errors.filter((e) => /was refused at \/(items|annotations)\/\d+\/title \(too long\)/.test(e.message)).length, 3, "each is logged once");
    assert.deepEqual(z.alerts.map((a) => a.title), ["FVOCI Sync: Left Out"]);
    assert.match(z.alerts[0].msg, /\nPaper 7\nPaper 120\nPaper \(annotations: 1\)$/);

    // Not recorded as sent, so they go again, and nothing else does.
    bad.clear();
    server.batches.length = 0;
    await syncMod.syncLibrary(z.env);
    assert.deepEqual(server.batches.flatMap((b) => b.items.map((i) => i.itemKey)).sort(), ["PAPER007", "PAPER120", "PARENT01"]);
    assert.deepEqual(sentAnnotations(server).sort(), ["ANN00002", "ANNOFBAD"]);
    assert.equal(z.alerts.length, 1, "nothing left out is nothing said");
  });

  it("moves the cursor though it takes none, and the notice names a dozen papers to fit a screen", async () => {
    const papers = Array.from({ length: 30 }, (_, i) => regularItem({ id: 1000 + i, key: `PAPER${String(i).padStart(3, "0")}` }));
    // The paper of the annotations goes, and with it every batch that held nothing else.
    const { z, server } = await longHighlights(1500, { extra: papers });
    z.env.fetch = refusing(server, new Set([...papers.map((p) => p.key), "PARENT01"]));
    await syncMod.syncLibrary(z.env);
    assert.deepEqual(server.batches.map((b) => [b.items.length, b.cursorVersion]), [[0, 9]]);
    assert.equal(z.alerts[0].msg.split("\n").length, 1 + 12 + 1);
    assert.match(z.alerts[0].msg, /and 19 more$/);
  });

  it("fails the sync where the refusal names no record", async () => {
    const { z, server } = await longHighlights(1);
    z.env.fetch = async (url, init) =>
      init?.method === "POST"
        ? new Response(JSON.stringify({ detail: "no such library", errors: [{ pointer: "/libraryId" }] }), { status: 400 })
        : server.fetch(url, init);
    await assert.rejects(syncMod.syncLibrary(z.env), /no such library/);
    assert.deepEqual(z.alerts.map((a) => a.title), ["FVOCI Sync Error"]);
  });
});

describe("a preview of a sync", () => {
  it("says what would go and what is too large, and sends and records nothing", async () => {
    const paths = Array.from({ length: 256 }, () => Array.from({ length: 4096 }, (_, i) => 1000.123456 + i));
    const ink = annotationItem({ id: 9000, key: "HUGEINK1", parentID: 2, type: "ink", position: { pageIndex: 0, width: 2, paths } });
    const { z, server } = await longHighlights(3, { extra: [ink] });
    const files = JSON.stringify([...z.files]);
    const res = await syncMod.previewSync(z.env);
    assert.deepEqual([res.items, res.annotations, res.leftOut.length], [1, 3, 1]);
    assert.match(z.alerts[0].msg, /^To send: 1 items, 3 annotations\n.*0 items, 0 annotations\n\nToo large.*\nPaper \(annotations: 1\)$/);
    assert.ok(server.requests.every((r) => r.method === "GET"));
    assert.equal(JSON.stringify([...z.files]), files);

    z.erase("HUGEINK1");
    await syncMod.syncLibrary(z.env);
    await syncMod.previewSync(z.env);
    assert.equal(z.alerts.at(-1).msg, "FVOCI already has everything in this library.");
  });

  it("does not say that the server has everything where all that is left is too large", async () => {
    const name = "\u{20000}".repeat(1000);
    const creators = Array.from({ length: 500 }, () => ({ firstName: name, lastName: name, fieldMode: 0 }));
    const huge = { ...regularItem({ id: 5, key: "HUGEPAPR", version: 9, title: "T".repeat(2000) }), getCreators: () => creators };
    const { z } = await longHighlights(1, { extra: [huge] });
    await syncMod.syncLibrary(z.env);
    const { items, leftOut } = await syncMod.previewSync(z.env);
    assert.deepEqual([items, leftOut.length], [0, 1]);
    // As much of a title as leaves room for the button that closes it.
    assert.equal(z.alerts.at(-1).msg, `Too large to send, so left out:\n${"T".repeat(120)}…`);
  });

  it("answers each time it is asked for, also that it failed as the sync before it", async () => {
    const { z } = await longHighlights(1);
    z.env.fetch = async () => { throw new Error("connection refused"); };
    await assert.rejects(syncMod.syncLibrary(z.env));
    for (let time = 0; time < 2; time += 1) await assert.rejects(syncMod.previewSync(z.env));
    assert.deepEqual(z.alerts.map((a) => a.title), ["FVOCI Sync Error", "FVOCI Sync Preview", "FVOCI Sync Preview"]);
  });
});

describe("a request that did not go through", () => {
  // Answers in turn with each of `answers`: a status, with `Retry-After` and a reason, or no
  // answer; `cut`, the answer breaks off in its body.
  let error;
  async function asked(answers, call) {
    const waits = [];
    let sent = 0;
    const client = createApiClient({
      serverUrl: SERVER,
      token: "fvoci_dav_retry",
      sleepImpl: async (ms) => waits.push(ms),
      fetchImpl: async () => {
        const [status, after, reason, cut] = answers[sent] ?? [200];
        sent += 1;
        if (!status) throw new Error("connection reset");
        const broken = new ReadableStream({ pull: (body) => body.error(new TypeError("terminated")) });
        const body = cut ? broken : JSON.stringify({ reason });
        return new Response(body, { status, headers: after === undefined ? {} : { "Retry-After": after } });
      },
    });
    error = await call(client).then(() => null, (err) => err);
    return { waits, sent, status: error && error.status };
  }
  const sync = (client) => client.syncBatch({});
  const told = () => syncMod.problemText({}, error);
  const cite = (client) => client.citeOnCard("ws-1", "card-9", {});

  it("is sent again after any fault of the server's, four times at most", async () => {
    assert.deepEqual(await asked([[500], [], [520]], sync), { waits: [300, 600, 1200], sent: 4, status: null });
    assert.deepEqual(await asked(Array.from({ length: 9 }, () => [502]), sync), { waits: [300, 600, 1200], sent: 4, status: 502 });
    assert.deepEqual(await asked([[501]], sync), { waits: [], sent: 1, status: 501 });
  });

  it("waits as long as the server asks, in seconds or until a date, and never less", async () => {
    assert.deepEqual((await asked([[429, "45"]], sync)).waits, [45_000]);
    // A date in each of the three forms of HTTP; what is neither is not a wait.
    const [name, day, month, year, time] = new Date(Date.now() + 20_000).toUTCString().split(/,? /);
    const long = { Mon: "Monday", Tue: "Tuesday", Wed: "Wednesday", Thu: "Thursday", Fri: "Friday", Sat: "Saturday", Sun: "Sunday" }[name];
    for (const [date, least, most] of [
      [`${name}, ${day} ${month} ${year} ${time} GMT`, 15_000, 20_000],
      [`${long}, ${day}-${month}-${year.slice(2)} ${time} GMT`, 15_000, 20_000],
      [`${name} ${month} ${day.replace(/^0/, " ")} ${time} ${year}`, 15_000, 20_000],
      ["Sunday, 06-Nov-94 08:49:37 GMT", 0, 0],
      ["tomorrow", 300, 300],
      ["-5", 300, 300],
    ]) {
      const { waits } = await asked([[503, date]], sync);
      assert.ok(waits[0] >= least && waits[0] <= most, `${date}: ${waits}`);
    }
    const longer = String(LONGEST_WAIT_MS / 1000 + 1);
    assert.deepEqual(await asked([[429, longer]], sync), { waits: [], sent: 1, status: 429 });
  });

  it("cites once: a citation whose answer was lost may be there already", async () => {
    // A bare 503 is a proxy's, which may have lost a server that did it.
    for (const answer of [[], [500], [502], [503, "1"], [504]]) {
      assert.equal((await asked([answer], cite)).sent, 1, String(answer));
      assert.match(told(), /may have gone through/, String(answer));
    }
    assert.equal((await asked([[503, "1", "database_busy"], [429, "1"]], cite)).sent, 3, "refused before anything was done");
    // Where nothing was done of it, and of a batch, which may be sent twice, its reader tries again.
    for (const [answer, call] of [[[429, "1"], cite], [[502], sync]]) {
      await asked(Array.from({ length: 4 }, () => answer), call);
      assert.match(told(), /Try again in a moment/);
    }
  });

  it("goes by the status where the answer broke off in its body", async () => {
    const cut = (status, after) => [status, after, undefined, true];
    // A fault cut short may have gone through as a whole one; a refusal is one all the same.
    assert.deepEqual(await asked([cut(502)], cite), { waits: [], sent: 1, status: 502 });
    assert.match(told(), /may have gone through/);
    assert.deepEqual(await asked([cut(409)], cite), { waits: [], sent: 1, status: 409 });
    assert.equal(error.mayBeDone, false);
    // Refused before anything was done of it, it is sent again, as a batch is after a fault.
    assert.deepEqual(await asked([cut(429, "1")], cite), { waits: [1000], sent: 2, status: null });
    assert.deepEqual(await asked([cut(502)], sync), { waits: [300], sent: 2, status: null });
  });
});
