import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { describe, it, beforeEach } from "node:test";
import { fileURLToPath } from "node:url";

import * as apiMod from "../modules/api.mjs";
import * as actionsMod from "../modules/actions.mjs";
import * as credentialsMod from "../modules/credentials.mjs";
import * as l10nMod from "../modules/l10n.mjs";
import * as syncMod from "../modules/sync.mjs";

const PLUGIN_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

function createMockEnv({ items = [], collections = {}, userID = 42, fetchImpl } = {}) {
  const prefs = new Map();
  const files = new Map();
  const logins = [];
  const webdavPasswords = [];
  const alerts = [];
  const errors = [];
  const registeredMenus = [];
  const unregisteredMenus = [];
  const readerListeners = [];
  const unregisteredReaderListeners = [];
  const registeredPanes = [];
  const unregisteredPanes = [];
  const ftlAdded = [];
  const ftlRemoved = [];
  const windowLinks = new Set();

  const itemById = new Map();
  const itemByKey = new Map();
  for (const it of items) {
    itemById.set(it.id, it);
    itemByKey.set(it.key, it);
  }

  const promptHandlers = {
    prompt: () => true,
    select: () => true,
    alert: (_win, title, msg) => alerts.push({ title, msg }),
  };

  const Zotero = {
    debug: () => {},
    logError: (err) => errors.push(err),
    Prefs: {
      get: (name) => prefs.get(name),
      set: (name, val) => prefs.set(name, val),
    },
    Sync: {
      // Zotero 10 hands out the WebDAV controller from the sync runner (`syncRunner.js:840`).
      Runner: {
        getStorageController: () => ({
          clearCachedCredentials() {},
          setPassword: async (pw) => {
            webdavPasswords.push(pw);
          },
        }),
        resetStorageController() {},
      },
      Storage: { Local: { resetAllSyncStates: async () => {} } },
    },
    // The sync record is a profile file read and written through `Zotero.File` (`file.js:225,418`).
    Profile: { dir: "/profile" },
    File: {
      getContentsAsync: async (p) => { if (!files.has(p)) throw new Error(`missing ${p}`); return files.get(p); },
      putContentsAsync: async (p, data) => { files.set(p, String(data)); },
      removeIfExists: async (p) => files.delete(p),
    },
    Libraries: {
      userLibraryID: 1,
      get: (id) => ({ id, libraryType: "user" }),
    },
    Users: {
      getCurrentUserID: () => userID,
    },
    Items: {
      getAll: async () => items,
      get: (id) => itemById.get(id) ?? null,
      getByLibraryAndKey: (_libId, key) => itemByKey.get(key) ?? null,
    },
    Collections: {
      get: (id) => collections[id] ?? null,
    },
    MenuManager: {
      registerMenu: (opts) => {
        const regId = `reg-${opts.menuID}`;
        registeredMenus.push({ regId, opts });
        return regId;
      },
      unregisterMenu: (regId) => unregisteredMenus.push(regId),
    },
    PreferencePanes: {
      register: async (opts) => {
        registeredPanes.push(opts);
        return opts.id;
      },
      unregister: (id) => unregisteredPanes.push(id),
    },
    Reader: {
      registerEventListener: (type, handler, pluginID) => {
        readerListeners.push({ type, handler, pluginID });
      },
      unregisterEventListener: (type, handler) => {
        unregisteredReaderListeners.push({ type, handler });
      },
    },
    ftl: {
      addResourceIds: (ids) => ftlAdded.push(...ids),
      removeResourceIds: (ids) => ftlRemoved.push(...ids),
    },
    getMainWindows: () => [
      {
        MozXULElement: {
          insertFTLIfNeeded: (href) => windowLinks.add(href),
        },
        document: {
          querySelector: (sel) =>
            sel === 'link[href="fvoci.ftl"]' && windowLinks.has("fvoci.ftl")
              ? { remove: () => windowLinks.delete("fvoci.ftl") }
              : null,
        },
      },
    ],
  };

  const Services = {
    io: {
      newURI: (spec) => ({ spec }),
    },
    logins: {
      searchLoginsAsync: async ({ origin, httpRealm }) =>
        logins.filter((l) => l.origin === origin && l.httpRealm === httpRealm),
      addLoginAsync: async (info) => {
        logins.push({ ...info });
      },
      // Gecko 140 ESR: only the synchronous remove and modify (`nsILoginManager.idl@esr140:83,104`).
      modifyLogin: (oldInfo, newInfo) => {
        const idx = logins.indexOf(oldInfo);
        if (idx >= 0) logins[idx] = { ...newInfo };
      },
      removeLogin: (entry) => {
        const idx = logins.indexOf(entry);
        if (idx >= 0) logins.splice(idx, 1);
      },
    },
    prompt: promptHandlers,
  };

  const chromeDestructs = [];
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
    "@mozilla.org/addons/addon-manager-startup;1": {
      getService: () => ({
        registerChrome: (manifestURI, entries) => ({
          manifestURI,
          entries,
          destruct: () => chromeDestructs.push(true),
        }),
      }),
    },
  };
  const Ci = { nsILoginInfo: "nsILoginInfo", amIAddonManagerStartup: "amIAddonManagerStartup" };

  return {
    env: { Zotero, Services, Cc, Ci, fetch: fetchImpl },
    prefs, logins, webdavPasswords, alerts, errors, promptHandlers,
    registeredMenus, unregisteredMenus, readerListeners, unregisteredReaderListeners,
    registeredPanes, unregisteredPanes, ftlAdded, ftlRemoved, windowLinks, chromeDestructs,
  };
}

function makeRegularItem({ id, key, version, title, attachment, collections = [], tags = [], doi, date, venue, citekey }) {
  return {
    id,
    key,
    libraryID: 1,
    version,
    deleted: false,
    isRegularItem: () => true,
    isAnnotation: () => false,
    getField: (f) => ({ title, DOI: doi, date, publicationTitle: venue, citationKey: citekey }[f] ?? ""),
    getCreators: () => [{ firstName: "Jisoo", lastName: "Kim", fieldMode: 0 }],
    getCollections: () => collections,
    getTags: () => tags.map((tag) => ({ tag })),
    getBestAttachment: async () => attachment ?? null,
    getAttachments: () => (attachment ? [attachment.id] : []),
  };
}

describe("fvoci Zotero plugin", () => {
  beforeEach(() => {
    syncMod.resetErrorNoticeState();
  });

  it("one-step setup stores token only in Login Manager and configures Zotero WebDAV prefs", async () => {
    const mock = createMockEnv();
    await credentialsMod.saveConnection(mock.env, {
      serverUrl: "https://fvoci.example.com/app/",
      token: "fvoci_dav_secret_token_value",
      workspaceId: "",
    });

    // Token is NEVER written to plain Zotero preferences.
    for (const [k, v] of mock.prefs.entries()) {
      assert.ok(!String(v).includes("fvoci_dav_"), `token leaked into pref ${k}`);
    }
    assert.equal(mock.prefs.get("extensions.fvoci.serverUrl"), "https://fvoci.example.com/app");
    assert.equal(mock.prefs.get("sync.storage.protocol"), "webdav");
    assert.equal(mock.prefs.get("sync.storage.scheme"), "https");
    assert.equal(mock.prefs.get("sync.storage.url"), "fvoci.example.com/app/dav/personal");
    assert.equal(mock.prefs.get("sync.storage.username"), "fvoci");
    assert.deepEqual(mock.webdavPasswords, ["fvoci_dav_secret_token_value"]);

    const loaded = await credentialsMod.loadStoredToken(mock.env);
    assert.equal(loaded, "fvoci_dav_secret_token_value");
    assert.equal(mock.logins.length, 1);

    // Updating replaces in place via modifyLogin; a target workspace leaves WebDAV
    // on /dav/personal, and only the token's own pin moves it.
    await credentialsMod.saveConnection(mock.env, {
      serverUrl: "https://fvoci.example.com/app",
      token: "fvoci_dav_rotated_token",
      workspaceId: "ws-123",
    });
    assert.equal(mock.logins.length, 1);
    assert.equal(await credentialsMod.loadStoredToken(mock.env), "fvoci_dav_rotated_token");
    assert.equal(mock.prefs.get("extensions.fvoci.workspaceId"), "ws-123");
    assert.equal(mock.prefs.get("sync.storage.url"), "fvoci.example.com/app/dav/personal");
    await credentialsMod.saveConnection(mock.env, {
      serverUrl: "https://fvoci.example.com/app",
      token: "fvoci_dav_rotated_token",
      workspaceId: "ws-other",
      pinnedWorkspaceId: "ws-123",
    });
    assert.equal(mock.prefs.get("extensions.fvoci.workspaceId"), "ws-123", "a pin is the target");
    assert.equal(mock.prefs.get("sync.storage.url"), "fvoci.example.com/app/dav/w/ws-123");

    // Rejects cleartext HTTP for non-localhost servers.
    await assert.rejects(
      () => credentialsMod.saveConnection(mock.env, { serverUrl: "http://evil.example.com", token: "fvoci_dav_secret" }),
      /HTTPS/,
    );
  });

  it("incremental sync batches <= 100 items, preserves parent + attachment keys, and syncs annotations", async () => {
    const items = [];
    for (let i = 0; i < 105; i += 1) {
      const parentKey = `ITEM${String(i).padStart(4, "0")}`;
      const attKey = `ATT0${String(i).padStart(4, "0")}`;
      const att = { id: 1000 + i, key: attKey, parentID: i + 1, deleted: false, isRegularItem: () => false, isAnnotation: () => false };
      items.push(att);
      items.push(makeRegularItem({
        id: i + 1,
        key: parentKey,
        version: 10 + i,
        title: `Paper ${i}`,
        attachment: att,
        collections: [77],
        tags: ["ml"],
        doi: `10.1000/p.${i}`,
        date: "2026-03-01",
        venue: "NeurIPS",
        citekey: `kim2026p${i}`,
      }));
    }
    // Add one PDF highlight annotation pointing to item 0 via attachment 1000.
    items.push({
      id: 9001,
      key: "ANN00001",
      libraryID: 1,
      parentID: 1000,
      version: 200,
      deleted: false,
      isRegularItem: () => false,
      isAnnotation: () => true,
      annotationType: "highlight",
      annotationText: "Key finding on page 3",
      annotationComment: "Check ablation",
      annotationColor: "#FFD400",
      annotationPageLabel: "3",
      annotationSortIndex: "00002|000100|00050",
      annotationPosition: JSON.stringify({ pageIndex: 2, rects: [[10, 20, 100, 35]], rotation: 0 }),
    });

    const sentBatches = [];
    const mock = createMockEnv({
      items,
      collections: { 77: { key: "COLL0077", name: "Reading List" } },
      fetchImpl: async (url, init) => {
        if (url.includes("/api/v1/library/sync/cursor")) {
          return new Response(JSON.stringify({ libraryId: "users/42", cursorVersion: 0, workspaces: [] }), { status: 200 });
        }
        const body = JSON.parse(init.body);
        sentBatches.push(body);
        return new Response(JSON.stringify({
          libraryId: body.libraryId,
          cursorVersion: body.cursorVersion,
          upsertedItems: body.items.length,
          upsertedAnnotations: body.annotations.length,
        }), { status: 200 });
      },
    });
    await credentialsMod.saveConnection(mock.env, {
      serverUrl: "https://fvoci.example.com",
      token: "fvoci_dav_sync_token",
    });

    const summary = await syncMod.syncLibrary(mock.env);
    assert.equal(sentBatches.length, 2);
    assert.equal(sentBatches[0].items.length, 100);
    assert.equal(sentBatches[0].cursorVersion, undefined, "intermediate batch omits cursorVersion");
    assert.equal(sentBatches[1].items.length, 5);
    assert.equal(sentBatches[1].cursorVersion, 200, "final batch advances cursorVersion");
    assert.equal(sentBatches[0].items[0].itemKey, "ITEM0000");
    assert.equal(sentBatches[0].items[0].attachmentKey, "ATT00000");
    assert.deepEqual(sentBatches[0].items[0].collections, [{ key: "COLL0077", name: "Reading List" }]);
    assert.equal(sentBatches[1].annotations.length, 1);
    assert.equal(sentBatches[1].annotations[0].annotationKey, "ANN00001");
    assert.equal(sentBatches[1].annotations[0].itemKey, "ITEM0000");
    assert.equal(sentBatches[1].annotations[0].attachmentKey, "ATT00000");
    assert.equal(sentBatches[1].annotations[0].color, "#ffd400");
    assert.equal(summary.upsertedItems, 105);
    assert.equal(summary.upsertedAnnotations, 1);
    assert.equal(summary.cursorVersion, 200);
  });

  it("retries transient 503 with backoff and alerts member only once on persistent failure", async () => {
    let calls = 0;
    const sleeps = [];
    const client = apiMod.createApiClient({
      serverUrl: "https://fvoci.example.com",
      token: "fvoci_dav_retry_token",
      sleepImpl: async (ms) => sleeps.push(ms),
      fetchImpl: async () => {
        calls += 1;
        if (calls < 3) {
          return new Response(JSON.stringify({ detail: "busy" }), { status: 503 });
        }
        return new Response(JSON.stringify({ libraryId: "users/1", cursorVersion: 7, workspaces: [] }), { status: 200 });
      },
    });
    const res = await client.getCursor("users/1");
    assert.equal(res.cursorVersion, 7);
    assert.deepEqual(sleeps, [300, 600]);

    const mock = createMockEnv({
      fetchImpl: async () => new Response(JSON.stringify({ detail: "token revoked" }), { status: 401 }),
    });
    await credentialsMod.saveConnection(mock.env, {
      serverUrl: "https://fvoci.example.com",
      token: "fvoci_dav_revoked_token",
    });

    await assert.rejects(() => syncMod.syncLibrary(mock.env), /token revoked/);
    await assert.rejects(() => syncMod.syncLibrary(mock.env), /token revoked/);
    assert.equal(mock.errors.length, 2, "every failure is logged");
    assert.equal(mock.alerts.length, 1, "repeated identical failure alerts member once");
    assert.equal(mock.alerts[0].msg, l10nMod.formatMessageSync(mock.env, "fvoci-error-token"));
  });

  it("alerts a refusal in the reader's words and logs the server's detail", async () => {
    syncMod.resetErrorNoticeState();
    const detail = "too many large request bodies are being read at once; retry later";
    const mock = createMockEnv({
      fetchImpl: async () => new Response(JSON.stringify({ detail }), { status: 400 }),
    });
    await credentialsMod.saveConnection(mock.env, {
      serverUrl: "https://fvoci.example.com",
      token: "fvoci_dav_refused_token",
    });

    await assert.rejects(() => syncMod.syncLibrary(mock.env), (error) => error.message === detail);
    assert.equal(mock.errors[0].message, detail, "the log keeps what the server said");
    assert.equal(mock.alerts.length, 1);
    assert.equal(mock.alerts[0].msg, "That did not work with fvoci.");
    assert.ok(!mock.alerts[0].msg.includes(detail));
  });

  it("alerts each different failure once, though the reader's words for them are the same", () => {
    syncMod.resetErrorNoticeState();
    const mock = createMockEnv({ fetchImpl: async () => new Response(null, { status: 204 }) });
    const sharing = l10nMod.formatMessageSync(mock.env, "fvoci-error-sharing-title");
    const citation = l10nMod.formatMessageSync(mock.env, "fvoci-error-citation-title");
    const refused = (detail) => new apiMod.FvociApiError(detail, { status: 400 });
    assert.equal(syncMod.reportSyncErrorOnce(mock.env, refused("not visible"), sharing), true);
    assert.equal(syncMod.reportSyncErrorOnce(mock.env, refused("not visible"), sharing), false);
    assert.equal(syncMod.reportSyncErrorOnce(mock.env, refused("no such card"), citation), true);
    assert.equal(syncMod.reportSyncErrorOnce(mock.env, refused("card is locked"), citation), true);
    assert.deepEqual(
      mock.alerts.map((alert) => alert.title),
      [sharing, citation, citation],
    );
    assert.ok(mock.alerts.every((alert) => alert.msg === "That did not work with fvoci."));
  });

  it("toggles collection sharing via collectionTreeRows and cites via card search picker", async () => {
    const requests = [];
    const mock = createMockEnv({
      fetchImpl: async (url, init) => {
        requests.push({
          method: init.method,
          url,
          headers: init.headers,
          body: init.body ? JSON.parse(init.body) : null,
        });
        if (url.includes("/api/v1/library/sync/workspaces")) {
          return new Response(JSON.stringify({
            workspaces: [{ id: "ws-shared", title: "Lab" }],
          }), { status: 200 });
        }
        if (url.includes("/api/v1/w/ws-shared/library/sync/cards")) {
          return new Response(JSON.stringify({
            cards: [{ id: "card-99", title: "Lit Review", boardId: "b-1", boardTitle: "Papers Board" }],
          }), { status: 200 });
        }
        if (url.includes("/library/visibility")) {
          return new Response(JSON.stringify({ updated: 1 }), { status: 200 });
        }
        return new Response(JSON.stringify({ id: "cit-1", cardId: "card-99" }), { status: 201 });
      },
    });
    mock.promptHandlers.prompt = (_win, _title, _msg, box) => {
      box.value = "Lit Review";
      return true;
    };
    await credentialsMod.saveConnection(mock.env, {
      serverUrl: "https://fvoci.example.com",
      token: "fvoci_dav_action_token",
      workspaceId: "ws-shared",
    });

    const collectionRow = {
      isCollection: () => true,
      ref: {
        key: "COLL1234",
        libraryID: 1,
        getChildItems: () => [
          makeRegularItem({ id: 1, key: "ABCD1234", version: 2, title: "Attention" }),
        ],
      },
    };
    const shared = await actionsMod.toggleCollectionSharing(mock.env, [collectionRow]);
    assert.equal(shared.visibility, "workspace");
    assert.equal(shared.updated, 1);
    assert.deepEqual(shared.itemKeys, ["ABCD1234"]);
    const visReq = requests.find((r) => r.url.includes("/w/ws-shared/library/visibility"));
    assert.equal(visReq.method, "POST");
    assert.equal(visReq.headers["X-Requested-With"], "XMLHttpRequest");
    assert.deepEqual(visReq.body, {
      items: [{ libraryId: "users/42", itemKey: "ABCD1234" }],
      visibility: "workspace",
    });

    const priv = await actionsMod.toggleCollectionSharing(mock.env, [collectionRow]);
    assert.equal(priv.visibility, "owner");

    const cited = await actionsMod.citeTargetOnCard(mock.env, {
      libraryID: 1,
      itemKey: "ABCD1234",
      page: 4,
      quote: "Scaled dot-product attention",
    });
    assert.equal(cited.cardId, "card-99");
    const citeReq = requests.find((r) => r.url.includes("/w/ws-shared/cards/card-99/citations"));
    assert.equal(citeReq.method, "POST");
    assert.equal(citeReq.headers["X-Requested-With"], "XMLHttpRequest");
    assert.deepEqual(citeReq.body, {
      libraryId: "users/42",
      itemKey: "ABCD1234",
      page: 4,
      quote: "Scaled dot-product attention",
    });
  });

  it("bootstrap startup registers chrome, prefs, menus, reader hook and shutdown cleans up", async () => {
    const mock = createMockEnv();
    const sandbox = {
      Zotero: mock.env.Zotero,
      Services: mock.env.Services,
      Cc: mock.env.Cc,
      Ci: mock.env.Ci,
      fetch: mock.env.fetch,
      // Zotero's plugin scope carries the timers (`plugins.js:172-176`).
      setTimeout,
      ChromeUtils: {
        importESModule: (uri) => {
          if (uri.endsWith("credentials.mjs")) return credentialsMod;
          if (uri.endsWith("sync.mjs")) return syncMod;
          if (uri.endsWith("actions.mjs")) return actionsMod;
          if (uri.endsWith("l10n.mjs")) return l10nMod;
          throw new Error(`unexpected module ${uri}`);
        },
      },
    };
    const code = fs.readFileSync(path.join(PLUGIN_ROOT, "bootstrap.js"), "utf8");
    vm.runInNewContext(code, sandbox);

    await sandbox.startup({ id: "fvoci@fvoci.dev", version: "0.1.0", rootURI: "jar:file:///fvoci.xpi!/" });
    assert.equal(mock.registeredPanes.length, 1);
    assert.equal(mock.registeredMenus.length, 3);
    assert.equal(mock.readerListeners.length, 1);
    assert.ok(mock.windowLinks.has("fvoci.ftl"));

    sandbox.shutdown();
    assert.equal(mock.unregisteredMenus.length, 3);
    assert.equal(mock.unregisteredReaderListeners.length, 1);
    assert.equal(mock.unregisteredPanes.length, 1);
    assert.equal(mock.chromeDestructs.length, 1);
    assert.ok(!mock.windowLinks.has("fvoci.ftl"));
  });

  it("manifest bounds, CSP hygiene, and ko/en Fluent string parity hold", () => {
    const manifest = JSON.parse(fs.readFileSync(path.join(PLUGIN_ROOT, "manifest.json"), "utf8"));
    assert.equal(manifest.manifest_version, 2);
    assert.equal(manifest.applications.zotero.id, "fvoci@fvoci.dev");
    assert.equal(manifest.applications.zotero.update_url, undefined, "no hardcoded external update_url");
    assert.equal(manifest.applications.zotero.strict_min_version, "10.0");
    assert.equal(manifest.applications.zotero.strict_max_version, "11.*");

    const xhtml = fs.readFileSync(path.join(PLUGIN_ROOT, "preferences.xhtml"), "utf8");
    assert.ok(!/<script\b/i.test(xhtml), "no inline <script> (Zotero 11 CSP)");
    assert.ok(!/\bon[a-z]+\s*=/i.test(xhtml), "no inline event handlers (Zotero 11 CSP)");

    const parseFtlKeys = (rel) =>
      fs.readFileSync(path.join(PLUGIN_ROOT, rel), "utf8")
        .split(/\r?\n/)
        .map((line) => line.match(/^([a-z0-9-]+)\s*=/)?.[1])
        .filter(Boolean)
        .sort();
    assert.deepEqual(
      parseFtlKeys("locale/ko/fvoci.ftl"),
      parseFtlKeys("locale/en-US/fvoci.ftl"),
      "ko and en-US Fluent files define identical keys",
    );
  });
});
