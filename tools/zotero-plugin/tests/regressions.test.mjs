import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { describe, it, beforeEach } from "node:test";
import { fileURLToPath } from "node:url";

import * as apiMod from "../modules/api.mjs";
import * as credentialsMod from "../modules/credentials.mjs";
import * as l10nMod from "../modules/l10n.mjs";
import * as syncMod from "../modules/sync.mjs";

const PLUGIN_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

function createMockEnv({ items = [], collections = {}, userID = 42, fetchImpl } = {}) {
  const prefs = new Map();
  const logins = [];
  const webdavPasswords = [];
  const alerts = [];
  const errors = [];
  const itemById = new Map();
  const itemByKey = new Map();
  for (const it of items) {
    itemById.set(it.id, it);
    itemByKey.set(it.key, it);
  }
  const Zotero = {
    debug: () => {},
    logError: (err) => errors.push(err),
    Prefs: { get: (n) => prefs.get(n), set: (n, v) => prefs.set(n, v) },
    Sync: { Storage: { WebDAV: { setPassword: async (pw) => { webdavPasswords.push(pw); } } } },
    Libraries: { userLibraryID: 1, get: (id) => ({ id, libraryType: "user" }) },
    Users: { getCurrentUserID: () => userID },
    Items: {
      getAll: async () => items,
      get: (id) => itemById.get(id) ?? null,
      getByLibraryAndKey: (_libId, key) => itemByKey.get(key) ?? null,
    },
    Collections: { get: (id) => collections[id] ?? null },
    getMainWindows: () => [],
  };
  const Services = {
    logins: {
      searchLoginsAsync: async ({ origin, httpRealm }) =>
        logins.filter((l) => l.origin === origin && l.httpRealm === httpRealm),
      addLoginAsync: async (info) => { logins.push({ ...info }); },
      modifyLoginAsync: async (oldInfo, newInfo) => {
        const idx = logins.indexOf(oldInfo);
        if (idx >= 0) logins[idx] = { ...newInfo };
      },
      removeLoginAsync: async (entry) => {
        const idx = logins.indexOf(entry);
        if (idx >= 0) logins.splice(idx, 1);
      },
    },
    prompt: { alert: (_win, title, msg) => alerts.push({ title, msg }) },
  };
  const Cc = {
    "@mozilla.org/login-manager/loginInfo;1": {
      createInstance: () => ({
        init(origin, formActionOrigin, httpRealm, username, password) {
          this.origin = origin;
          this.formActionOrigin = formActionOrigin;
          this.httpRealm = httpRealm;
          this.username = username;
          this.password = password;
        },
      }),
    },
  };
  const Ci = { nsILoginInfo: "nsILoginInfo" };
  return { env: { Zotero, Services, Cc, Ci, fetch: fetchImpl }, prefs, logins, webdavPasswords, alerts, errors };
}

function makeRegularItem({ id, key, version, dateModified, deleted = false, title = "Paper", tags = [], collections = [], creators }) {
  return {
    id, key, libraryID: 1, version, dateModified, deleted,
    isRegularItem: () => true,
    isAnnotation: () => false,
    getField: (f) => ({ title }[f] ?? ""),
    getCreators: () => creators ?? [],
    getCollections: () => collections,
    getTags: () => tags.map((tag) => ({ tag })),
    getBestAttachment: async () => null,
    getAttachments: () => [],
  };
}

function createFakeDom(readyState = "complete") {
  const listeners = new Map();
  const makeEl = (id, init = {}) => {
    const elListeners = new Map();
    const attrs = new Set();
    const el = {
      id,
      value: "",
      disabled: false,
      textContent: "",
      options: [],
      ...init,
      addEventListener: (type, fn) => {
        if (!elListeners.has(type)) elListeners.set(type, []);
        elListeners.get(type).push(fn);
      },
      dispatch: async (type) => {
        for (const fn of elListeners.get(type) ?? []) await fn({ target: el });
      },
      toggleAttribute: (name, on) => { if (on) attrs.add(name); else attrs.delete(name); },
      hasAttribute: (name) => attrs.has(name),
    };
    return el;
  };
  const wsSelect = makeEl("fvoci-workspace-id", {
    options: [{ value: "", textContent: "Personal Space" }],
    remove(idx) { this.options.splice(idx, 1); },
    appendChild(opt) { this.options.push(opt); },
  });
  const byId = new Map([
    ["fvoci-server-url", makeEl("fvoci-server-url")],
    ["fvoci-device-token", makeEl("fvoci-device-token")],
    ["fvoci-workspace-id", wsSelect],
    ["fvoci-connect-btn", makeEl("fvoci-connect-btn")],
    ["fvoci-sync-btn", makeEl("fvoci-sync-btn")],
    ["fvoci-disconnect-btn", makeEl("fvoci-disconnect-btn")],
    ["fvoci-status", makeEl("fvoci-status")],
  ]);
  const document = {
    readyState,
    getElementById: (id) => byId.get(id) ?? null,
    createElementNS: (_ns, _tag) => ({ value: "", textContent: "" }),
  };
  const windowObj = {
    document,
    addEventListener: (type, fn) => {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(fn);
    },
    dispatchLoad: () => {
      for (const fn of listeners.get("load") ?? []) fn();
    },
  };
  return { document, window: windowObj, byId };
}

describe("Wave 25C Blue-Team R1 plugin regressions", () => {
  beforeEach(() => {
    syncMod.resetErrorNoticeState();
  });

  it("P1-3: local version===0 items never poison monotonic cursorVersion with Unix epoch", async () => {
    const items = [
      makeRegularItem({ id: 1, key: "LOCL0001", version: 0, dateModified: "2026-12-08T12:00:00Z", title: "Local Draft" }),
      makeRegularItem({ id: 2, key: "CLUD0001", version: 42, title: "Cloud Paper 1" }),
    ];
    let serverCursor = 0;
    const batches = [];
    const mock = createMockEnv({
      items,
      fetchImpl: async (url, init) => {
        if (url.includes("/library/sync/cursor")) {
          return new Response(JSON.stringify({ libraryId: "users/42", cursorVersion: serverCursor }), { status: 200 });
        }
        const body = JSON.parse(init.body);
        batches.push(body);
        if (body.cursorVersion !== undefined) serverCursor = Math.max(serverCursor, body.cursorVersion);
        return new Response(JSON.stringify({
          libraryId: body.libraryId,
          cursorVersion: serverCursor,
          upsertedItems: body.items.length,
          upsertedAnnotations: body.annotations.length,
        }), { status: 200 });
      },
    });
    await credentialsMod.saveConnection(mock.env, { serverUrl: "https://fvoci.example.com", token: "fvoci_dav_local_test" });

    assert.equal(syncMod.effectiveItemVersion(items[0]), 0);
    const first = await syncMod.syncLibrary(mock.env);
    assert.equal(first.cursorVersion, 42, "cursorVersion stays in Zotero version domain, never Unix epoch");
    assert.equal(serverCursor, 42);
    assert.equal(batches[0].items.find((i) => i.itemKey === "LOCL0001").itemVersion, 0);

    // Sync #2 with a new cloud item at version 43 must pick up CLUD0002 and skip unchanged LOCL0001.
    items.push(makeRegularItem({ id: 3, key: "CLUD0002", version: 43, title: "Cloud Paper 2" }));
    const second = await syncMod.syncLibrary(mock.env);
    assert.equal(second.upsertedItems, 1);
    assert.equal(second.cursorVersion, 43);
    assert.equal(batches[1].items[0].itemKey, "CLUD0002");

    // Editing local item dateModified re-syncs LOCL0001 without touching serverCursor.
    items[0].dateModified = "2026-12-08T13:00:00Z";
    const third = await syncMod.syncLibrary(mock.env);
    assert.equal(third.upsertedItems, 1);
    assert.equal(batches[2].items[0].itemKey, "LOCL0001");
    assert.equal(batches[2].cursorVersion, undefined);
    assert.equal(serverCursor, 43);
  });

  it("P1-4: multi-batch sync sorts deterministically, omits cursorVersion on intermediate batches, and recovers on retry", async () => {
    const items = [];
    for (let i = 0; i < 100; i += 1) {
      items.push(makeRegularItem({ id: i + 1, key: `HIGH${String(i).padStart(4, "0")}`, version: 500 + i }));
    }
    items.push(makeRegularItem({ id: 101, key: "LOW00001", version: 100 }));

    let serverCursor = 0;
    let failSecondBatch = true;
    const syncedKeys = new Set();
    const batchRecords = [];
    const mock = createMockEnv({
      items,
      fetchImpl: async (url, init) => {
        if (url.includes("/library/sync/cursor")) {
          return new Response(JSON.stringify({ libraryId: "users/42", cursorVersion: serverCursor }), { status: 200 });
        }
        const body = JSON.parse(init.body);
        batchRecords.push(body);
        if (failSecondBatch && body.items.length === 1) {
          throw new Error("simulated network drop on batch 2");
        }
        for (const it of body.items) syncedKeys.add(it.itemKey);
        if (body.cursorVersion !== undefined) serverCursor = Math.max(serverCursor, body.cursorVersion);
        return new Response(JSON.stringify({
          libraryId: body.libraryId,
          cursorVersion: serverCursor,
          upsertedItems: body.items.length,
          upsertedAnnotations: 0,
        }), { status: 200 });
      },
    });
    const client = apiMod.createApiClient({
      serverUrl: "https://fvoci.example.com",
      token: "fvoci_dav_batch_test",
      fetchImpl: mock.env.fetch,
      sleepImpl: async () => {},
    });

    await assert.rejects(() => syncMod.syncLibrary(mock.env, { apiClient: client }), /network drop/);
    assert.equal(batchRecords[0].items[0].itemKey, "LOW00001", "sorted ascending by itemVersion");
    assert.equal(batchRecords[0].cursorVersion, undefined, "intermediate batch must not send cursorVersion");
    assert.equal(serverCursor, 0, "server cursor did not advance after partial batch failure");

    // Retry must sync all 101 items and only then advance cursorVersion to 599.
    failSecondBatch = false;
    const retry = await syncMod.syncLibrary(mock.env, { apiClient: client });
    assert.equal(retry.upsertedItems, 101);
    assert.equal(retry.cursorVersion, 599);
    assert.equal(syncedKeys.size, 101);
    assert.ok(syncedKeys.has("LOW00001"));
    assert.ok(syncedKeys.has("HIGH0099"));
  });

  it("P1-5 & P3-4: preferences.js validates before saving, persists pinned workspace + WebDAV URL, handles change & reload", async () => {
    let failAuth = false;
    let workspaces = [{ id: "ws-pinned-123", title: "Lab WS" }];
    const mock = createMockEnv({
      fetchImpl: async (url) => {
        if (url.includes("/library/sync/workspaces")) {
          if (failAuth) return new Response(JSON.stringify({ detail: "invalid token" }), { status: 401 });
          return new Response(JSON.stringify({ workspaces }), { status: 200 });
        }
        return new Response(JSON.stringify({}), { status: 200 });
      },
    });
    const dom = createFakeDom("complete");
    const prefsCode = fs.readFileSync(path.join(PLUGIN_ROOT, "preferences.js"), "utf8");
    const runtime = { env: mock.env, credentials: credentialsMod, syncMod, l10n: l10nMod };

    // P3-4: initialized immediately even when document.readyState === "complete".
    vm.runInNewContext(prefsCode, {
      document: dom.document,
      window: dom.window,
      Zotero: { FvociPlugin: runtime },
    });

    dom.byId.get("fvoci-server-url").value = "https://fvoci.example.com";
    dom.byId.get("fvoci-device-token").value = "fvoci_dav_pinned_good";
    await dom.byId.get("fvoci-connect-btn").dispatch("click");

    assert.equal(dom.byId.get("fvoci-workspace-id").value, "ws-pinned-123");
    assert.equal(mock.prefs.get(credentialsMod.PREF_WORKSPACE_ID), "ws-pinned-123");
    assert.equal(mock.prefs.get("sync.storage.url"), "fvoci.example.com/dav/w/ws-pinned-123");
    assert.equal(await credentialsMod.loadStoredToken(mock.env), "fvoci_dav_pinned_good");

    // Failed connect (401) must NEVER overwrite valid saved credentials or WebDAV password.
    failAuth = true;
    dom.byId.get("fvoci-device-token").value = "fvoci_dav_bad_token";
    await dom.byId.get("fvoci-connect-btn").dispatch("click");
    assert.equal(await credentialsMod.loadStoredToken(mock.env), "fvoci_dav_pinned_good");
    assert.deepEqual(mock.webdavPasswords, ["fvoci_dav_pinned_good"]);
    assert.ok(dom.byId.get("fvoci-status").hasAttribute("data-error"));

    // Workspace <select> change listener updates pref and WebDAV URL.
    failAuth = false;
    workspaces = [{ id: "ws-pinned-123", title: "Lab WS" }, { id: "ws-other-456", title: "Second WS" }];
    dom.byId.get("fvoci-workspace-id").value = "ws-other-456";
    await dom.byId.get("fvoci-workspace-id").dispatch("change");
    assert.equal(mock.prefs.get(credentialsMod.PREF_WORKSPACE_ID), "ws-other-456");
    assert.equal(mock.prefs.get("sync.storage.url"), "fvoci.example.com/dav/w/ws-other-456");

    // Re-opening Preferences pane while already connected populates workspace dropdown.
    const dom2 = createFakeDom("complete");
    vm.runInNewContext(prefsCode, {
      document: dom2.document,
      window: dom2.window,
      Zotero: { FvociPlugin: runtime },
    });
    await new Promise((r) => setTimeout(r, 10));
    assert.equal(dom2.byId.get("fvoci-workspace-id").value, "ws-other-456");
    assert.ok(dom2.byId.get("fvoci-workspace-id").options.some((o) => o.value === "ws-pinned-123"));
    assert.ok(dom2.byId.get("fvoci-workspace-id").options.some((o) => o.value === "ws-other-456"));
  });

  it("P2-3 & P2-4: guards orphan/malformed annotations, strips NUL/clamps oversize fields, and syncs trashed deletions", async () => {
    const deletedParent = makeRegularItem({ id: 1, key: "DELP0001", version: 5, deleted: true });
    const attOfDeleted = { id: 2, key: "ATTA0001", parentID: 1, deleted: false, isRegularItem: () => false, isAnnotation: () => false };
    const orphanAnn = {
      id: 3, key: "ORPH0001", libraryID: 1, parentID: 2, version: 6, deleted: false,
      isRegularItem: () => false, isAnnotation: () => true,
      annotationType: "highlight", annotationPosition: JSON.stringify({ pageIndex: 0 }),
    };
    const liveParent = makeRegularItem({
      id: 10, key: "LIVE0001", version: 7,
      title: `PDF\0Title ${"x".repeat(2500)}`,
      creators: [{ firstName: "A\0da", lastName: "Lovelace", fieldMode: 0 }],
      tags: ["good\t\x01tag", "valid-tag"],
      collections: [77],
    });
    const liveAtt = { id: 11, key: "LIVEATT1", parentID: 10, deleted: false, isRegularItem: () => false, isAnnotation: () => false };
    const corruptAnn = {
      id: 12, key: "CORR0001", libraryID: 1, parentID: 11, version: 8, deleted: false,
      isRegularItem: () => false, isAnnotation: () => true,
      annotationType: "highlight", annotationPosition: "{not-json",
    };
    const validAnn = {
      id: 13, key: "GOOD0001", libraryID: 1, parentID: 11, version: 9, deleted: false,
      isRegularItem: () => false, isAnnotation: () => true,
      annotationType: "highlight",
      annotationText: `Quote\0${"q".repeat(21_000)}`,
      annotationPosition: JSON.stringify({ pageIndex: 1, rects: Array.from({ length: 600 }, () => [0, 0, 1, 1]), rotation: 45 }),
    };
    const deletedAnn = {
      id: 14, key: "DELA0001", libraryID: 1, parentID: 11, version: 10, deleted: true,
      isRegularItem: () => false, isAnnotation: () => true,
    };

    const batches = [];
    const mock = createMockEnv({
      items: [deletedParent, attOfDeleted, orphanAnn, liveParent, liveAtt, corruptAnn, validAnn, deletedAnn],
      collections: { 77: { key: "COLL0077", name: "Bad\x00Col" } },
      fetchImpl: async (url, init) => {
        if (url.includes("/library/sync/cursor")) {
          return new Response(JSON.stringify({ libraryId: "users/42", cursorVersion: 0 }), { status: 200 });
        }
        const body = JSON.parse(init.body);
        batches.push(body);
        return new Response(JSON.stringify({
          libraryId: body.libraryId,
          cursorVersion: body.cursorVersion ?? 0,
          upsertedItems: body.items.length,
          upsertedAnnotations: body.annotations.length,
          deletedItems: (body.deletedItemKeys ?? []).length,
          deletedAnnotations: (body.deletedAnnotationKeys ?? []).length,
        }), { status: 200 });
      },
    });
    await credentialsMod.saveConnection(mock.env, { serverUrl: "https://fvoci.example.com", token: "fvoci_dav_p24_test" });

    const res = await syncMod.syncLibrary(mock.env);
    assert.equal(batches.length, 1);
    const b = batches[0];
    assert.deepEqual(b.deletedItemKeys, ["DELP0001"]);
    assert.deepEqual(b.deletedAnnotationKeys, ["DELA0001"]);
    assert.equal(b.items.length, 1);
    assert.equal(b.items[0].itemKey, "LIVE0001");
    assert.ok(!b.items[0].title.includes("\0"));
    assert.equal(b.items[0].title.length, 2000);
    assert.equal(b.items[0].authors[0].given, "Ada");
    assert.deepEqual(b.items[0].collections, [{ key: "COLL0077", name: "BadCol" }]);
    assert.deepEqual(b.items[0].tags, ["goodtag", "valid-tag"]);
    assert.equal(b.annotations.length, 1, "orphan and corrupt annotations skipped cleanly");
    assert.equal(b.annotations[0].annotationKey, "GOOD0001");
    assert.ok(!b.annotations[0].text.includes("\0"));
    assert.equal(b.annotations[0].text.length, 20_000);
    assert.equal(b.annotations[0].position.rects.length, 512);
    assert.equal(b.annotations[0].position.rotation, undefined, "invalid 45-degree rotation omitted");
    assert.equal(mock.errors.length, 1, "corrupt annotation logged");
    assert.equal(res.deletedItems, 1);
    assert.equal(res.deletedAnnotations, 1);
  });

  it("P2-7 & P3-5: clearConnection wipes WebDAV password/prefs/sharedCollections and api.mjs wraps non-JSON 200 into FvociApiError", async () => {
    const mock = createMockEnv();
    await credentialsMod.saveConnection(mock.env, {
      serverUrl: "https://fvoci.example.com",
      token: "fvoci_dav_disconnect_secret",
      workspaceId: "ws-1",
    });
    mock.prefs.set(credentialsMod.PREF_SHARED_COLLECTIONS, JSON.stringify(["users/42:COLL1234"]));
    mock.prefs.set(credentialsMod.PREF_LOCAL_WATERMARKS, JSON.stringify({ "users/42:item:LOCL0001": "2026-12-08" }));

    await credentialsMod.clearConnection(mock.env);
    assert.equal(mock.logins.length, 0);
    assert.equal(mock.webdavPasswords.at(-1), "", "WebDAV password cleared");
    assert.equal(mock.prefs.get("sync.storage.enabled"), false);
    assert.equal(mock.prefs.get("sync.storage.verified"), false);
    assert.equal(mock.prefs.get("sync.storage.url"), "");
    assert.equal(mock.prefs.get(credentialsMod.PREF_SHARED_COLLECTIONS), "");
    assert.equal(mock.prefs.get(credentialsMod.PREF_LOCAL_WATERMARKS), "");

    // P3-5: non-JSON 200 OK HTML proxy page throws FvociApiError instead of raw SyntaxError.
    const client = apiMod.createApiClient({
      serverUrl: "https://fvoci.example.com",
      token: "fvoci_dav_html_test",
      fetchImpl: async () => new Response("<html><body>Gateway Login</body></html>", { status: 200 }),
    });
    await assert.rejects(
      () => client.listWorkspaces(),
      (err) => err instanceof apiMod.FvociApiError && err.status === 200,
    );
  });
});
