// The plugin's world as its first tests take it: Zotero's objects, the windows and the
// services of Gecko it touches, each keeping what was asked of it for a test to read.
// (upstream-fakes.mjs is shaped on the upstream sources instead, for the later tests.)

export function createMockEnv({ items = [], collections = {}, userID = 42, fetchImpl } = {}) {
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

export function makeRegularItem({ id, key, version, title, attachment, collections = [], tags = [], doi, date, venue, citekey }) {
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
