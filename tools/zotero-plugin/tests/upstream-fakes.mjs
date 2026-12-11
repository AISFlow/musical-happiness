// Fakes shaped on the upstream sources the plugin runs against, not on the plugin's own calls:
// Zotero 10.0.10 (`zotero/zotero@10.0.10`) and its Gecko, Firefox 140 ESR.
//
// - WebDAV: `xpcom/storage/webdav.js:31` defines only the class `Zotero.Sync.Storage.Mode.WebDAV`;
//   the instance comes from `Zotero.Sync.Runner.getStorageController('webdav')`
//   (`xpcom/sync/syncRunner.js:840-851`), and `setPassword` returns early without a username
//   (`webdav.js:312-317`). There is no `Zotero.Sync.Storage.WebDAV`.
// - Login Manager: `nsILoginManager.idl@esr140:45-104` has `addLoginAsync` and the synchronous
//   `removeLogin` and `modifyLogin`; later Gecko (`main`) has only `removeLoginAsync` and
//   `modifyLoginAsync`.
// - Items: `Zotero.Items.getAll(libraryID, onlyTopLevel, includeDeleted)` (`items.js:122`)
//   leaves trashed items out unless asked, and an erased item is gone from every lookup.
// - Files: `Zotero.File.getContentsAsync` reads with `IOUtils.read`, which rejects for a
//   missing file (`file.js:225,304`); `putContentsAsync` writes atomically (`file.js:418`).

export const SERVER = "https://fvoci.example.com";

function loginManager(store, flavor) {
  const base = {
    searchLoginsAsync: async ({ origin, httpRealm }) =>
      store.filter((l) => l.origin === origin && l.httpRealm === httpRealm),
    addLoginAsync: async (info) => { store.push({ ...info }); return info; },
  };
  const remove = (entry) => {
    const idx = store.indexOf(entry);
    if (idx < 0) throw new Error("No matching logins");
    store.splice(idx, 1);
  };
  const modify = (oldInfo, newInfo) => {
    const idx = store.indexOf(oldInfo);
    if (idx < 0) throw new Error("No matching logins");
    store[idx] = { ...newInfo };
  };
  if (flavor === "async") {
    return { ...base, removeLoginAsync: async (e) => remove(e), modifyLoginAsync: async (o, n) => modify(o, n) };
  }
  return { ...base, removeLogin: remove, modifyLogin: modify };
}

function storageRunner(prefs, log) {
  const controllers = {};
  class WebDavController {
    constructor() { this.id = log.controllers.push(this); }
    clearCachedCredentials() { log.cleared.push(this.id); }
    async getPassword() { return log.password; }
    async setPassword(password) {
      if (log.failSetPassword) throw new Error("keystore unavailable");
      if (!prefs.get("sync.storage.username")) return;
      log.password = password;
      log.passwords.push(password);
    }
  }
  return {
    getStorageController(mode) {
      if (mode !== "webdav") throw new Error(`unexpected mode ${mode}`);
      controllers[mode] ??= new WebDavController();
      return controllers[mode];
    },
    resetStorageController(mode) { delete controllers[mode]; log.resets.push(mode); },
  };
}

function itemsApi(db) {
  return {
    getAll: async (_libraryID, onlyTopLevel, includeDeleted) => {
      if (onlyTopLevel) throw new Error("the plugin reads child items too");
      return [...db.values()].filter((it) => includeDeleted === true || !it.deleted);
    },
    get: (id) => [...db.values()].find((it) => it.id === id) ?? null,
    getByLibraryAndKey: (_libraryID, key) => db.get(key) ?? null,
  };
}

function fileApi(files) {
  return {
    getContentsAsync: async (path) => {
      if (!files.has(path)) {
        const err = new Error(`Could not open the file at ${path}`);
        err.name = "NotFoundError";
        throw err;
      }
      return files.get(path);
    },
    putContentsAsync: async (path, data) => { files.set(path, String(data)); },
    removeIfExists: async (path) => files.delete(path),
  };
}

export function createUpstreamEnv({ items = [], collections = {}, userID = 42, fetchImpl, logins = "esr140" } = {}) {
  const prefs = new Map();
  const loginStore = [];
  const files = new Map();
  const errors = [];
  const alerts = [];
  const timers = [];
  const db = new Map(items.map((it) => [it.key, it]));
  const webdav = { controllers: [], cleared: [], resets: [], passwords: [], password: "", failSetPassword: false };
  const syncStateResets = [];
  const readerListeners = [];
  const Zotero = {
    isWin: false,
    debug: () => {},
    logError: (err) => errors.push(err),
    Prefs: { get: (n) => prefs.get(n), set: (n, v) => prefs.set(n, v) },
    Profile: { dir: "/profile" },
    File: fileApi(files),
    Sync: {
      Runner: storageRunner(prefs, webdav),
      Storage: { Local: { resetAllSyncStates: async (libraryID) => { syncStateResets.push(libraryID); } } },
    },
    Libraries: { userLibraryID: 1, get: (id) => ({ id, libraryType: "user" }) },
    Users: { getCurrentUserID: () => userID },
    Items: itemsApi(db),
    Collections: { get: (id) => collections[id] ?? null },
    Reader: { registerEventListener: (type, handler, pluginID) => readerListeners.push({ type, handler, pluginID }) },
    getMainWindows: () => [],
  };
  const prompts = { prompt: () => false, select: () => true, alert: (_w, title, msg) => alerts.push({ title, msg }) };
  const Services = { logins: loginManager(loginStore, logins), prompt: prompts };
  const Cc = {
    "@mozilla.org/login-manager/loginInfo;1": {
      createInstance: () => ({
        init(origin, formActionOrigin, httpRealm, username, password) {
          Object.assign(this, { origin, formActionOrigin, httpRealm, username, password });
        },
      }),
    },
  };
  const setTimeout = (fn, ms) => { timers.push(ms); fn(); return timers.length; };
  const env = { Zotero, Services, Cc, Ci: { nsILoginInfo: "nsILoginInfo" }, fetch: fetchImpl, setTimeout };
  return {
    env, prefs, logins: loginStore, files, errors, alerts, timers, webdav, syncStateResets, readerListeners, prompts,
    erase: (key) => db.delete(key),
    add: (it) => db.set(it.key, it),
  };
}

export function regularItem({ id, key, version = 0, dateModified = "2026-12-01 00:00:00", title = "Paper", deleted = false }) {
  return {
    id, key, libraryID: 1, version, dateModified, deleted,
    isRegularItem: () => true,
    isAnnotation: () => false,
    getField: (f) => ({ title }[f] ?? ""),
    getCreators: () => [],
    getCollections: () => [],
    getTags: () => [],
    getBestAttachment: async () => null,
    getAttachments: () => [],
  };
}

export function attachmentItem({ id, key, parentID, deleted = false }) {
  return { id, key, libraryID: 1, parentID, version: 0, dateModified: "2026-12-01 00:00:00", deleted, isRegularItem: () => false, isAnnotation: () => false };
}

export function annotationItem({ id, key, parentID, version = 0, dateModified = "2026-12-01 00:00:00", type = "highlight", position, text, comment }) {
  return {
    id, key, libraryID: 1, parentID, version, dateModified, deleted: false,
    isRegularItem: () => false,
    isAnnotation: () => true,
    annotationType: type,
    annotationText: text,
    annotationComment: comment,
    annotationPosition: JSON.stringify(position ?? { pageIndex: 0, rects: [[1, 2, 3, 4]] }),
  };
}

// A server that records every batch and answers like `POST /api/v1/library/sync`: 413 past
// `limitBytes`, and past `slowBytes` the 408 a link too slow for a body of that size gets.
// `attempts` holds each batch sent, by its records, and whether it was taken; `unsettled`
// answers, for a batch taken, the papers whose citation key could not be settled.
export function recordingServer({ cursor = 0, limitBytes = Infinity, slowBytes = Infinity, unsettled = () => [] } = {}) {
  const state = { cursor, batches: [], requests: [], rejected: 0, attempts: [], slowBytes };
  state.fetch = async (url, init = {}) => {
    state.requests.push({ url, method: init.method ?? "GET", body: init.body });
    if (url.includes("/library/sync/cursor")) {
      return new Response(JSON.stringify({ libraryId: "users/42", cursorVersion: state.cursor }), { status: 200 });
    }
    if (url.includes("/library/sync/cards")) {
      return new Response(JSON.stringify({ cards: [{ id: "card-9", title: "Lit Review", boardId: "b-1", boardTitle: "Papers" }] }), { status: 200 });
    }
    if (url.endsWith("/library/sync/workspaces")) {
      return new Response(JSON.stringify({ workspaces: [{ id: "ws-1", title: "Lab" }] }), { status: 200 });
    }
    if (url.endsWith("/api/v1/library/sync")) {
      const bytes = new TextEncoder().encode(init.body).length;
      const sent = JSON.parse(init.body);
      const records = sent.items.length + sent.annotations.length;
      if (bytes > limitBytes) {
        state.rejected += 1;
        state.attempts.push({ records, taken: false });
        return new Response(JSON.stringify({ detail: "payload too large" }), { status: 413 });
      }
      if (bytes > state.slowBytes) {
        state.attempts.push({ records, taken: false });
        return new Response(JSON.stringify({ detail: "the request body came too slowly", reason: "request_too_slow" }), { status: 408 });
      }
      state.attempts.push({ records, taken: true });
      const body = sent;
      state.batches.push(body);
      if (body.cursorVersion !== undefined) state.cursor = Math.max(state.cursor, body.cursorVersion);
      return new Response(JSON.stringify({
        libraryId: body.libraryId,
        cursorVersion: state.cursor,
        upsertedItems: body.items.length,
        upsertedAnnotations: body.annotations.length,
        deletedItems: (body.deletedItemKeys ?? []).length,
        deletedAnnotations: (body.deletedAnnotationKeys ?? []).length,
        rekeyed: [],
        unsettled: unsettled(body),
      }), { status: 200 });
    }
    return new Response(JSON.stringify({ id: "cit-1" }), { status: 201 });
  };
  return state;
}
