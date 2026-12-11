import assert from "node:assert/strict";
import { beforeEach, describe, it } from "node:test";

import * as credentialsMod from "../modules/credentials.mjs";
import * as syncMod from "../modules/sync.mjs";
import { SERVER, createUpstreamEnv, recordingServer, regularItem } from "./upstream-fakes.mjs";

// Two papers whose citation key the server could not settle, as `POST /library/sync` answers
// them: one new, which has no key, and one that keeps the key it had.
const UNSETTLED = [
  { libraryId: "users/42", itemKey: "NOKEY001", wanted: "kim2026deep" },
  { libraryId: "users/42", itemKey: "KEPT0001", wanted: "lee2025graphs", kept: "lee2025old" },
];

async function synced({ unsettled }) {
  const items = [
    regularItem({ id: 1, key: "NOKEY001", version: 3, title: "Deep costs" }),
    regularItem({ id: 2, key: "KEPT0001", version: 4, title: "Graphs of old" }),
    regularItem({ id: 3, key: "PLAIN001", version: 5, title: "Keyed at once" }),
  ];
  const server = recordingServer({ unsettled });
  const z = createUpstreamEnv({ items, fetchImpl: server.fetch });
  await credentialsMod.saveConnection(z.env, { serverUrl: SERVER, token: "fvoci_dav_keys" });
  const res = await syncMod.syncLibrary(z.env);
  return { z, res };
}

describe("papers the server could give no citation key", () => {
  beforeEach(() => syncMod.resetErrorNoticeState());

  it("are named to the reader by their titles, with no key or the key each keeps", async () => {
    const { z, res } = await synced({ unsettled: (body) => UNSETTLED.filter((u) => body.items.some((i) => i.itemKey === u.itemKey)) });
    assert.deepEqual(res.unsettled.map((u) => u.itemKey).sort(), ["KEPT0001", "NOKEY001"]);
    assert.equal(z.alerts.length, 1, "one notice for the sync");
    const [{ title, msg }] = z.alerts;
    assert.equal(title, "fvoci Citation Keys");
    assert.match(msg, /Deep costs: no key/);
    assert.match(msg, /Graphs of old: still lee2025old/);
    assert.doesNotMatch(msg, /Keyed at once/, "a paper keyed as it asked is not named");
  });

  it("say nothing when every paper is keyed", async () => {
    const { z, res } = await synced({ unsettled: () => [] });
    assert.deepEqual(res.unsettled, []);
    assert.deepEqual(z.alerts, []);
  });
});
