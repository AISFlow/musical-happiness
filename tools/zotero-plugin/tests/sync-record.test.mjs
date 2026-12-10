import assert from "node:assert/strict";
import { beforeEach, describe, it } from "node:test";

import * as credentialsMod from "../modules/credentials.mjs";
import * as syncMod from "../modules/sync.mjs";
import { SERVER, annotationItem, attachmentItem, createUpstreamEnv, recordingServer, regularItem } from "./upstream-fakes.mjs";

const RECORD_PATH = "/profile/fvoci-sync-state.json";

// One parent paper with a PDF and a highlight, on a server that records every batch.
async function library({ version = 0 } = {}) {
  const parent = regularItem({ id: 1, key: "PARENT01", version, title: "Attention" });
  const att = attachmentItem({ id: 2, key: "ATTACH01", parentID: 1 });
  const ann = annotationItem({ id: 3, key: "ANNOT001", parentID: 2, version });
  const server = recordingServer();
  const z = createUpstreamEnv({ items: [parent, att, ann], fetchImpl: server.fetch });
  await credentialsMod.saveConnection(z.env, { serverUrl: SERVER, token: "fvoci_dav_record" });
  let clock = 1;
  // Zotero sets dateModified on every save, trash and restore (`items.js:1100-1104`), and a
  // zotero.org sync raises the version of a synced library's changed items.
  const touch = (it) => {
    clock += 1;
    it.dateModified = `2026-12-02 00:00:${String(clock).padStart(2, "0")}`;
    if (version > 0) it.version += 1;
  };
  const sync = async () => {
    const before = server.batches.length;
    await syncMod.syncLibrary(z.env);
    return server.batches.slice(before);
  };
  return { z, server, parent, att, ann, touch, sync };
}

const keys = (batches, field) => batches.flatMap((b) => (b[field] ?? []).map((r) => (typeof r === "string" ? r : r.itemKey ?? r)));
const annKeys = (batches) => batches.flatMap((b) => b.annotations.map((a) => a.annotationKey));

describe("what reaches the server after trash, restore and erase", () => {
  beforeEach(() => syncMod.resetErrorNoticeState());

  for (const version of [0, 7]) {
    const kind = version ? "a zotero.org-synced library" : "a local-only library";

    it(`${kind}: trash, restore and erase each reach the server, and a restore brings its annotations back`, async () => {
      const lib = await library({ version });
      let sent = await lib.sync();
      assert.deepEqual(keys(sent, "items"), ["PARENT01"]);
      assert.deepEqual(annKeys(sent), ["ANNOT001"]);

      lib.parent.deleted = true;
      lib.touch(lib.parent);
      sent = await lib.sync();
      assert.deepEqual(keys(sent, "deletedItemKeys"), ["PARENT01"], "the trashed paper is deleted on the server");

      lib.parent.deleted = false;
      lib.touch(lib.parent);
      sent = await lib.sync();
      assert.deepEqual(keys(sent, "items"), ["PARENT01"]);
      assert.deepEqual(annKeys(sent), ["ANNOT001"], "the server dropped the highlight with the paper, so it is sent again");

      // The reader erases a deleted annotation (`reader.js:358`, `annotation.eraseTx`).
      lib.z.erase("ANNOT001");
      sent = await lib.sync();
      assert.deepEqual(keys(sent, "deletedAnnotationKeys"), ["ANNOT001"], "the erased highlight is deleted on the server");

      // Empty Trash and the automatic empty erase items (`items.js:1152-1232`).
      lib.z.erase("PARENT01");
      sent = await lib.sync();
      assert.deepEqual(keys(sent, "deletedItemKeys"), ["PARENT01"], "the erased paper is deleted on the server");

      sent = await lib.sync();
      assert.deepEqual(sent, [], "nothing is sent twice");
    });
  }

  it("a trash emptied after its deletion was sent sends nothing more, and an erased attachment takes its highlights", async () => {
    const lib = await library();
    await lib.sync();
    lib.att.deleted = true;
    lib.touch(lib.att);
    let sent = await lib.sync();
    assert.deepEqual(keys(sent, "deletedAnnotationKeys"), ["ANNOT001"], "a trashed PDF's highlights leave the server");
    assert.deepEqual(keys(sent, "deletedItemKeys"), []);

    lib.parent.deleted = true;
    lib.touch(lib.parent);
    sent = await lib.sync();
    assert.deepEqual(keys(sent, "deletedItemKeys"), ["PARENT01"]);
    lib.z.erase("PARENT01");
    lib.z.erase("ATTACH01");
    lib.z.erase("ANNOT001");
    assert.deepEqual(await lib.sync(), [], "the server already dropped what Empty Trash erased");
  });

  it("only what this profile sent is ever deleted: a key missing here but never sent stays on the server", async () => {
    const lib = await library();
    lib.z.erase("ANNOT001");
    const sent = await lib.sync();
    assert.deepEqual(keys(sent, "deletedAnnotationKeys"), []);
    assert.deepEqual(keys(sent, "deletedItemKeys"), []);
  });

  it("the record lives in a profile file, not in a pref, and Disconnect removes it", async () => {
    const lib = await library();
    await lib.sync();
    const record = JSON.parse(lib.z.files.get(RECORD_PATH));
    assert.equal(record.serverUrl, SERVER);
    assert.deepEqual(Object.keys(record.libraries["users/42"].items), ["PARENT01"]);
    assert.ok(![...lib.z.prefs.values()].some((v) => String(v).includes("PARENT01")), "no sync bookkeeping in prefs");
    await credentialsMod.clearConnection(lib.z.env);
    assert.equal(lib.z.files.has(RECORD_PATH), false);
  });

  it("Connect again resends everything once and still sends the deletions it owes", async () => {
    const lib = await library();
    await lib.sync();
    lib.z.erase("ANNOT001");
    await credentialsMod.saveConnection(lib.z.env, { serverUrl: SERVER, token: "fvoci_dav_other_account" });
    let sent = await lib.sync();
    assert.deepEqual(keys(sent, "items"), ["PARENT01"], "another account behind the same server gets the library");
    assert.deepEqual(keys(sent, "deletedAnnotationKeys"), ["ANNOT001"]);
    sent = await lib.sync();
    assert.deepEqual(sent, []);

    await credentialsMod.saveConnection(lib.z.env, { serverUrl: "https://next.example.com", token: "fvoci_dav_next" });
    lib.z.erase("PARENT01");
    sent = await lib.sync();
    assert.deepEqual(keys(sent, "deletedItemKeys"), [], "nothing recorded for the old server is deleted on a new one");
  });

  it("a batch that fails keeps the progress of the batches before it", async () => {
    const items = Array.from({ length: 150 }, (_, i) => regularItem({ id: i + 1, key: `ITEM${String(i).padStart(4, "0")}` }));
    const server = recordingServer();
    let failNext = 1;
    const fetch = async (url, init) => {
      if (url.endsWith("/api/v1/library/sync") && server.batches.length === 1 && failNext-- > 0) {
        return new Response(JSON.stringify({ detail: "refused" }), { status: 400 });
      }
      return server.fetch(url, init);
    };
    const z = createUpstreamEnv({ items, fetchImpl: fetch });
    await credentialsMod.saveConnection(z.env, { serverUrl: SERVER, token: "fvoci_dav_partial" });
    await assert.rejects(() => syncMod.syncLibrary(z.env), /refused/);
    assert.equal(server.batches.length, 1);
    await syncMod.syncLibrary(z.env);
    assert.equal(server.batches[1].items.length, 50, "only the batch that failed is sent again");
  });

  it("a server whose cursor went back (its rows were lost) gets the whole synced library again", async () => {
    const lib = await library({ version: 7 });
    await lib.sync();
    assert.equal(lib.server.cursor, 7);
    lib.server.cursor = 0;
    const sent = await lib.sync();
    assert.deepEqual(keys(sent, "items"), ["PARENT01"]);
    assert.deepEqual(annKeys(sent), ["ANNOT001"]);
    assert.deepEqual(await lib.sync(), [], "once is enough");
  });

  // A local edit keeps the item's version until Zotero syncs with zotero.org (`items.js:1092`
  // marks it `synced = false`), so the version alone does not show the change.
  it("a local edit in a zotero.org-synced library goes out before Zotero syncs it", async () => {
    const lib = await library({ version: 7 });
    await lib.sync();
    lib.parent.dateModified = "2026-12-03 09:00:00";
    lib.parent.getField = (f) => ({ title: "Attention, revised" }[f] ?? "");
    const sent = await lib.sync();
    assert.deepEqual(sent.flatMap((b) => b.items.map((i) => i.title)), ["Attention, revised"]);
  });

  it("a second Sync Now while one runs shares it instead of sending from the same record", async () => {
    const lib = await library();
    const [a, b] = await Promise.all([syncMod.syncLibrary(lib.z.env), syncMod.syncLibrary(lib.z.env)]);
    assert.equal(a, b);
    assert.equal(lib.server.requests.filter((r) => r.url.includes("/library/sync/cursor")).length, 1);
    assert.equal(lib.server.batches.length, 1);
  });

  it("a newer Zotero version with nothing to send still moves the server cursor", async () => {
    const lib = await library({ version: 7 });
    await lib.sync();
    lib.z.add({ id: 9, key: "NOTE0001", libraryID: 1, version: 12, deleted: false, isRegularItem: () => false, isAnnotation: () => false });
    const sent = await lib.sync();
    assert.deepEqual(sent, [{ libraryId: "users/42", items: [], annotations: [], cursorVersion: 12 }]);
    assert.equal(lib.server.cursor, 12);
  });
});
