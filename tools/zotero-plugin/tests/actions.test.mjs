import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as actionsMod from "../modules/actions.mjs";
import * as credentialsMod from "../modules/credentials.mjs";
import { SERVER, annotationItem, attachmentItem, createUpstreamEnv, recordingServer, regularItem } from "./upstream-fakes.mjs";

async function waitFor(cond) {
  for (let i = 0; i < 100 && !cond(); i += 1) await new Promise((r) => setTimeout(r, 1));
  return cond();
}

async function connectedEnv(items) {
  const server = recordingServer();
  const z = createUpstreamEnv({ items, fetchImpl: server.fetch });
  await credentialsMod.saveConnection(z.env, { serverUrl: SERVER, token: "fvoci_dav_cite", workspaceId: "ws-1" });
  z.prompts.prompt = (_win, _title, _label, box) => { box.value = "Lit"; return true; };
  return { z, server };
}

const citations = (server) => server.requests.filter((r) => r.url.includes("/citations"));

describe("citing from Zotero 10", () => {
  // The reader hands plugins annotation keys: `json.id = item.key` (`reader.js:1611`), and the
  // context menu filters `reader._state.annotations` by those ids (`zotero/reader`
  // `src/common/context-menu.js:272`).
  it("the reader's annotation menu resolves the annotation key in the reader's library", async () => {
    const parent = regularItem({ id: 10, key: "PARENT01", title: "Attention Is All You Need" });
    const att = attachmentItem({ id: 11, key: "ATTACH01", parentID: 10 });
    const other = attachmentItem({ id: 21, key: "ATTACH02", parentID: 10 });
    const ann = annotationItem({ id: 12, key: "ANNKEY01", parentID: 11, text: "scaled dot-product", position: { pageIndex: 3, rects: [] } });
    const { z, server } = await connectedEnv([parent, att, other, ann]);
    actionsMod.registerReaderAnnotationMenu({ id: "fvoci@fvoci.dev", env: z.env });
    const [{ type, handler }] = z.readerListeners;
    assert.equal(type, "createAnnotationContextMenu");

    const open = (reader) => {
      const appended = [];
      handler({ reader, params: { ids: ["ANNKEY01"] }, append: (...opts) => appended.push(...opts) });
      return appended;
    };
    open({ _item: other, itemID: other.id })[0]?.onCommand();
    const [entry] = open({ _item: att, itemID: att.id });
    entry.onCommand();
    assert.ok(await waitFor(() => citations(server).length > 0), "the citation was sent");
    assert.equal(citations(server).length, 1, "an annotation of another attachment is not cited");
    assert.deepEqual(JSON.parse(citations(server)[0].body), {
      libraryId: "users/42", itemKey: "PARENT01", page: 4, quote: "scaled dot-product",
    });
  });

  it("a quote cut at the limit keeps whole characters, so the JSON stays valid UTF-8", async () => {
    const { z, server } = await connectedEnv([]);
    const quote = `${"a".repeat(1999)}😀 and more`;
    await actionsMod.citeTargetOnCard(z.env, { libraryID: 1, itemKey: "PARENT01", quote });
    const sent = JSON.parse(citations(server)[0].body).quote;
    assert.equal([...sent].length, 2000);
    assert.ok(sent.endsWith("😀"), "the emoji is kept whole");
    assert.ok(!/[\uD800-\uDBFF]$/.test(sent), "no lone high surrogate");
  });
});
