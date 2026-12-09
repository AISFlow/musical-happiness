import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as credentialsMod from "../modules/credentials.mjs";
import * as syncMod from "../modules/sync.mjs";
import { SERVER, createUpstreamEnv } from "./upstream-fakes.mjs";

const connect = (env, over = {}) =>
  credentialsMod.saveConnection(env, { serverUrl: SERVER, token: "fvoci_dav_first", ...over });

describe("Connect and Disconnect against Zotero 10 and Gecko 140 ESR", () => {
  it("Connect sets the WebDAV password through the storage controller, as Zotero's own pane does", async () => {
    const z = createUpstreamEnv();
    z.prefs.set("sync.storage.protocol", "zotero");
    await connect(z.env);
    assert.deepEqual(z.webdav.passwords, ["fvoci_dav_first"], "the password reached the WebDAV controller");
    assert.equal(z.webdav.cleared.length, 1, "the cached controller dropped its old root and credentials");
    assert.deepEqual(z.webdav.resets, ["webdav"]);
    assert.deepEqual(z.syncStateResets, [1], "a new storage server re-checks every attachment, as preferences_account.jsx does");
    assert.equal(z.prefs.get("sync.storage.username"), "fvoci");
    assert.equal(z.prefs.get("sync.storage.url"), "fvoci.example.com/dav/personal");

    await connect(z.env, { token: "fvoci_dav_rotated" });
    assert.deepEqual(z.webdav.passwords, ["fvoci_dav_first", "fvoci_dav_rotated"]);
    assert.deepEqual(z.syncStateResets, [1], "the same storage server keeps its sync states");
  });

  it("a WebDAV password Zotero cannot store leaves the previous storage settings and connection as they were", async () => {
    const z = createUpstreamEnv();
    await connect(z.env);
    z.webdav.failSetPassword = true;
    await assert.rejects(() => connect(z.env, { serverUrl: "https://other.example.com", token: "fvoci_dav_other" }), /keystore/);
    assert.equal(z.prefs.get("sync.storage.url"), "fvoci.example.com/dav/personal");
    assert.equal(z.prefs.get("sync.storage.enabled"), true);
    assert.equal(z.prefs.get(credentialsMod.PREF_SERVER_URL), SERVER);
    assert.equal(await credentialsMod.loadStoredToken(z.env), "fvoci_dav_first", "the saved connection still finds its token");
  });

  it("Disconnect clears the WebDAV password on the storage controller", async () => {
    const z = createUpstreamEnv();
    await connect(z.env);
    await credentialsMod.clearConnection(z.env);
    assert.equal(z.webdav.password, "", "no fvoci token is left as the WebDAV password");
    assert.equal(z.webdav.passwords.at(-1), "");
    assert.equal(z.prefs.get("sync.storage.enabled"), false);
    assert.equal(z.logins.length, 0);
  });

  for (const flavor of ["esr140", "async"]) {
    it(`token rotation, a server change and Disconnect use the ${flavor} Login Manager`, async () => {
      const z = createUpstreamEnv({ logins: flavor });
      await connect(z.env);
      await connect(z.env, { token: "fvoci_dav_rotated" });
      assert.equal(z.logins.length, 1);
      assert.equal(await credentialsMod.loadStoredToken(z.env), "fvoci_dav_rotated");

      await connect(z.env, { serverUrl: "https://next.example.com", token: "fvoci_dav_next" });
      assert.deepEqual(z.logins.map((l) => l.username), ["https://next.example.com"], "the old server's login is gone");
      assert.equal(await credentialsMod.loadStoredToken(z.env), "fvoci_dav_next");

      await credentialsMod.clearConnection(z.env);
      assert.equal(z.logins.length, 0);
      assert.equal(z.prefs.get(credentialsMod.PREF_SERVER_URL), "");
    });
  }

  it("Connect to another server forgets which collections were shared on the old one", async () => {
    const z = createUpstreamEnv();
    await connect(z.env);
    const shared = JSON.stringify(["users/42:COLL1234"]);
    z.prefs.set(credentialsMod.PREF_SHARED_COLLECTIONS, shared);
    await connect(z.env, { token: "fvoci_dav_rotated" });
    assert.equal(z.prefs.get(credentialsMod.PREF_SHARED_COLLECTIONS), shared, "a new token for the same server keeps them");
    await connect(z.env, { serverUrl: "https://next.example.com", token: "fvoci_dav_next" });
    assert.equal(z.prefs.get(credentialsMod.PREF_SHARED_COLLECTIONS), "[]");
  });

  // Modules load into Gecko's shared system global, which defines no timers
  // (`mozJSModuleLoader.cpp@esr140:141-143,409`); the plugin scope has them (`plugins.js:172-176`).
  it("retries wait on the plugin scope's setTimeout, not a module global", async () => {
    let calls = 0;
    const fetchImpl = async () => {
      calls += 1;
      return calls === 1
        ? new Response(JSON.stringify({ detail: "busy" }), { status: 503 })
        : new Response(JSON.stringify({ cursorVersion: 3 }), { status: 200 });
    };
    const z = createUpstreamEnv({ fetchImpl });
    const client = syncMod.createClient(z.env, { serverUrl: SERVER, token: "fvoci_dav_timer" });
    assert.equal((await client.getCursor("users/42")).cursorVersion, 3);
    assert.deepEqual(z.timers, [300]);
  });
});
