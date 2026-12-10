import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";

import * as credentialsMod from "../modules/credentials.mjs";
import * as l10nMod from "../modules/l10n.mjs";
import * as syncMod from "../modules/sync.mjs";

const PLUGIN_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const PANE_SCRIPT = fs.readFileSync(path.join(PLUGIN_ROOT, "preferences.js"), "utf8");
const SERVER = "https://fvoci.example.com";
const { PREF_WORKSPACE_ID } = credentialsMod;

// A server whose `GET /library/sync/workspaces` answers `state.workspaces` (or 401).
function createServerEnv(state) {
  const prefs = new Map();
  const files = new Map();
  const prefWrites = [];
  const logins = [];
  const webdavPasswords = [];
  const Zotero = {
    logError: () => {},
    getMainWindows: () => [],
    Prefs: { get: (n) => prefs.get(n), set: (n, v) => { prefWrites.push(n); prefs.set(n, v); } },
    // Zotero 10 hands out the WebDAV controller from the sync runner (`syncRunner.js:840`).
    Sync: {
      Runner: {
        getStorageController: () => ({ clearCachedCredentials() {}, setPassword: async (pw) => { webdavPasswords.push(pw); } }),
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
    Libraries: { userLibraryID: 1 },
  };
  const Services = {
    logins: {
      searchLoginsAsync: async ({ origin, httpRealm }) =>
        logins.filter((l) => l.origin === origin && l.httpRealm === httpRealm),
      addLoginAsync: async (info) => { logins.push({ ...info }); },
      // Gecko 140 ESR: only the synchronous remove and modify (`nsILoginManager.idl@esr140:83,104`).
      modifyLogin: (oldInfo, newInfo) => { logins[logins.indexOf(oldInfo)] = { ...newInfo }; },
      removeLogin: (entry) => { logins.splice(logins.indexOf(entry), 1); },
    },
  };
  const Cc = {
    "@mozilla.org/login-manager/loginInfo;1": {
      createInstance: () => ({
        init(origin, _form, httpRealm, username, password) {
          Object.assign(this, { origin, httpRealm, username, password });
        },
      }),
    },
  };
  const fetch = async (url) => {
    if (!url.includes("/library/sync/workspaces")) return new Response("{}", { status: 200 });
    if (state.failAuth) return new Response(JSON.stringify({ detail: "invalid token" }), { status: 401 });
    return new Response(JSON.stringify(state.workspaces), { status: 200 });
  };
  const env = { Zotero, Services, Cc, Ci: { nsILoginInfo: "nsILoginInfo" }, fetch };
  return { env, prefs, prefWrites, logins, webdavPasswords };
}

function makeEl(init = {}) {
  const listeners = new Map();
  const attrs = new Map();
  return {
    value: "", disabled: false, hidden: false, textContent: "",
    ...init,
    addEventListener(type, fn) { listeners.set(type, [...(listeners.get(type) ?? []), fn]); },
    async dispatch(type) { for (const fn of listeners.get(type) ?? []) await fn({ target: this }); },
    toggleAttribute: (name, on) => { if (on) attrs.set(name, ""); else attrs.delete(name); },
    hasAttribute: (name) => attrs.has(name),
    setAttribute: (name, v) => { attrs.set(name, String(v)); },
    getAttribute: (name) => attrs.get(name) ?? null,
  };
}

// Runs preferences.js against the elements preferences.xhtml declares.
function openPane(server) {
  const first = makeEl();
  first.setAttribute("data-l10n-id", "fvoci-prefs-workspace-ask");
  const select = makeEl({
    options: [first],
    remove(idx) { this.options.splice(idx, 1); },
    appendChild(opt) { this.options.push(opt); },
  });
  // Like a real <select>, a value no option has selects nothing.
  let selected = "";
  Object.defineProperty(select, "value", {
    get: () => selected,
    set: (v) => { selected = select.options.some((o) => o.value === v) ? v : ""; },
  });
  const ids = ["server-url", "device-token", "connect-btn", "sync-btn", "disconnect-btn", "status"];
  const byId = new Map(ids.map((id) => [`fvoci-${id}`, makeEl()]));
  byId.set("fvoci-workspace-id", select);
  byId.set("fvoci-pin-note", makeEl({ hidden: true }));
  const document = {
    readyState: "complete",
    getElementById: (id) => byId.get(id) ?? null,
    createElementNS: () => makeEl(),
  };
  const runtime = { env: server.env, credentials: credentialsMod, syncMod, l10n: l10nMod };
  vm.runInNewContext(PANE_SCRIPT, {
    document, window: { document, addEventListener: () => {} }, Zotero: { FvociPlugin: runtime },
  });
  const el = (id) => byId.get(`fvoci-${id}`);
  const connect = async (token) => {
    el("server-url").value = SERVER;
    el("device-token").value = token;
    await el("connect-btn").dispatch("click");
  };
  return { el, select, connect };
}

// What each option shows: its own text, or the Fluent message that will name it.
const labels = (select) =>
  select.options.map((o) => o.textContent || `l10n:${o.getAttribute("data-l10n-id")}`);

async function waitFor(cond) {
  for (let i = 0; i < 200 && !cond(); i += 1) await new Promise((r) => setTimeout(r, 1));
  assert.ok(cond(), "pane settled");
}

describe("Wave 25C Blue-Team R2: target workspace is not the WebDAV root", () => {
  it("R2-P1-1: Personal Space unpinned token keeps /dav/personal and never shows the workspace UUID", async () => {
    const server = createServerEnv({ workspaces: { workspaces: [{ id: "019b-personal-ws", title: "" }] } });
    const pane = openPane(server);
    await pane.connect("fvoci_dav_personal");

    assert.equal(server.prefs.get("sync.storage.url"), "fvoci.example.com/dav/personal");
    assert.equal(server.prefs.get(PREF_WORKSPACE_ID), "", "the only workspace is not picked for the user");
    assert.equal(pane.select.value, "");
    assert.deepEqual(labels(pane.select), ["l10n:fvoci-prefs-workspace-ask", "l10n:fvoci-prompt-personal-space"]);
    assert.equal(pane.el("pin-note").hidden, true);
    assert.equal(pane.select.disabled, false);

    // Reopening with the personal workspace saved as target names it before and after loading.
    server.prefs.set(PREF_WORKSPACE_ID, "019b-personal-ws");
    const reopened = openPane(server);
    assert.deepEqual(labels(reopened.select), ["l10n:fvoci-prefs-workspace-ask", "l10n:fvoci-prefs-workspace-saved"]);
    assert.equal(reopened.select.value, "019b-personal-ws");
    await waitFor(() => labels(reopened.select)[1] === "l10n:fvoci-prompt-personal-space");
    assert.equal(reopened.select.value, "019b-personal-ws");
    assert.ok(reopened.select.options.every((o) => o.textContent !== "019b-personal-ws"));
  });

  it("R2-P1-1: a one-workspace shared org with an unpinned token keeps files out of the shared WebDAV", async () => {
    const server = createServerEnv({ workspaces: { workspaces: [{ id: "019b-shared-ws", title: "Lab" }] } });
    const pane = openPane(server);
    await pane.connect("fvoci_dav_shared_one");

    assert.equal(server.prefs.get("sync.storage.url"), "fvoci.example.com/dav/personal");
    assert.equal(server.prefs.get(PREF_WORKSPACE_ID), "");
    assert.equal(pane.select.value, "");
    assert.deepEqual(labels(pane.select), ["l10n:fvoci-prefs-workspace-ask", "Lab"]);
  });

  it("R2-P1-1: changing the target workspace writes only the target, never sync.storage.*", async () => {
    const workspaces = [{ id: "ws-a", title: "Lab A" }, { id: "ws-b", title: "Lab B" }];
    const server = createServerEnv({ workspaces: { workspaces } });
    const pane = openPane(server);
    await pane.connect("fvoci_dav_multi");
    const writesBefore = server.prefWrites.length;

    pane.select.value = "ws-b";
    await pane.select.dispatch("change");
    assert.equal(server.prefs.get(PREF_WORKSPACE_ID), "ws-b");
    assert.deepEqual(server.prefWrites.slice(writesBefore), [PREF_WORKSPACE_ID]);
    assert.equal(server.prefs.get("sync.storage.url"), "fvoci.example.com/dav/personal");
    assert.deepEqual(server.webdavPasswords, ["fvoci_dav_multi"]);
    assert.equal(pane.el("status").textContent, "Target workspace updated.");

    // Reconnecting keeps a target that is still listed, and WebDAV where it was.
    await pane.connect("fvoci_dav_multi_rotated");
    assert.equal(server.prefs.get(PREF_WORKSPACE_ID), "ws-b");
    assert.equal(server.prefs.get("sync.storage.url"), "fvoci.example.com/dav/personal");
  });

  it("R2-P1-1: a workspace-pinned token uses its pin for WebDAV, locks the target, and explains Sync Now", async () => {
    const state = { workspaces: { workspaces: [{ id: "ws-pin", title: "Lab" }], pinnedWorkspaceId: "ws-pin" } };
    const server = createServerEnv(state);
    const pane = openPane(server);
    await pane.connect("fvoci_dav_pinned");

    assert.equal(server.prefs.get("sync.storage.url"), "fvoci.example.com/dav/w/ws-pin");
    assert.equal(server.prefs.get(PREF_WORKSPACE_ID), "ws-pin");
    assert.equal(pane.select.value, "ws-pin");
    assert.equal(pane.select.disabled, true);
    assert.equal(pane.el("sync-btn").disabled, true);
    assert.equal(pane.el("pin-note").hidden, false);
    assert.equal(pane.el("status").textContent, `Connected to ${SERVER}`, "the note is not the status line");

    const reopened = openPane(server);
    await waitFor(() => reopened.select.disabled);
    assert.equal(reopened.el("pin-note").hidden, false);
    assert.equal(reopened.el("sync-btn").disabled, true);

    await reopened.el("disconnect-btn").dispatch("click");
    assert.equal(reopened.el("pin-note").hidden, true);
    assert.equal(reopened.select.disabled, false);
    assert.equal(reopened.el("sync-btn").disabled, false);

    // A later unpinned token unlocks the pane and moves WebDAV back to /dav/personal.
    state.workspaces = { workspaces: [{ id: "ws-pin", title: "Lab" }] };
    await pane.connect("fvoci_dav_unpinned");
    assert.equal(server.prefs.get("sync.storage.url"), "fvoci.example.com/dav/personal");
    assert.equal(pane.el("pin-note").hidden, true);
    assert.equal(pane.select.disabled, false);
    assert.equal(pane.el("sync-btn").disabled, false);
  });

  it("P1-5: a refused token overwrites neither the saved token nor the WebDAV password", async () => {
    const state = { workspaces: { workspaces: [] } };
    const server = createServerEnv(state);
    const pane = openPane(server);
    await pane.connect("fvoci_dav_good");
    state.failAuth = true;
    await pane.connect("fvoci_dav_bad");

    assert.equal(await credentialsMod.loadStoredToken(server.env), "fvoci_dav_good");
    assert.deepEqual(server.webdavPasswords, ["fvoci_dav_good"]);
    assert.ok(pane.el("status").hasAttribute("data-error"));
    // The reader's words, not the server's English detail, which Zotero's error log keeps.
    assert.equal(pane.el("status").textContent, l10nMod.formatMessageSync(server.env, "fvoci-error-token"));
  });

  it("R2-P3-1: prefs.js declares a default for every extensions.fvoci preference", () => {
    const declared = [...fs.readFileSync(path.join(PLUGIN_ROOT, "prefs.js"), "utf8").matchAll(/^pref\("([^"]+)"/gm)]
      .map((m) => m[1])
      .sort();
    const used = Object.entries(credentialsMod)
      .filter(([name]) => name.startsWith("PREF_"))
      .map(([, pref]) => pref)
      .sort();
    assert.deepEqual(declared, used);
  });
});
