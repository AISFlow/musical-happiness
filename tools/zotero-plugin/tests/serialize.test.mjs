import assert from "node:assert/strict";
import { describe, it } from "node:test";

import * as syncMod from "../modules/sync.mjs";
import { annotationItem, attachmentItem, createUpstreamEnv, regularItem } from "./upstream-fakes.mjs";

function serializeInk(position) {
  const items = [
    regularItem({ id: 1, key: "PARENT01" }),
    attachmentItem({ id: 2, key: "ATTACH01", parentID: 1 }),
  ];
  const ink = annotationItem({ id: 3, key: "INKANN01", parentID: 2, type: "ink", position });
  const z = createUpstreamEnv({ items: [...items, ink] });
  return syncMod.serializeAnnotationItem(z.env, ink);
}

describe("annotation positions as Zotero stores them", () => {
  // `zotero/reader` `src/common/types.ts:74-79`: `paths?: number[][]`, each a flat
  // `[x1, y1, x2, y2, …]` list that `src/pdf/lib/render.js:153-157` walks two at a time.
  it("an ink stroke's flat coordinate list becomes [x, y] points", () => {
    const rec = serializeInk({ pageIndex: 0, width: 2.5, paths: [[10, 20, 30, 40, 50, 60], [1, 2, 3, 4, 5]] });
    assert.deepEqual(rec.position.paths, [[[10, 20], [30, 40], [50, 60]], [[1, 2], [3, 4]]]);
    assert.equal(rec.position.width, undefined, "the wire position has no width field and refuses unknown ones");
  });

  it("a stroke longer than the server's 2048 points continues in the next path instead of being cut", () => {
    const flat = Array.from({ length: 3000 }, (_, i) => [i, i + 0.5]).flat();
    const rec = serializeInk({ pageIndex: 1, paths: [flat] });
    const [first, second] = rec.position.paths;
    assert.equal(rec.position.paths.length, 2);
    assert.equal(first.length, 2048);
    assert.deepEqual(second[0], first.at(-1), "the continuation starts where the first part ends");
    assert.deepEqual(second.at(-1), [2999, 2999.5]);
    assert.ok(rec.position.paths.every((p) => p.every((pt) => pt.length === 2 && pt.every(Number.isFinite))));
  });

  it("non-finite coordinates are dropped and at most 256 paths are kept", () => {
    const many = Array.from({ length: 300 }, () => [0, 0, 1, Number.NaN, 2, 2]);
    const rec = serializeInk({ pageIndex: 0, paths: many });
    assert.equal(rec.position.paths.length, 256);
    assert.deepEqual(rec.position.paths[0], [[0, 0], [2, 2]]);
  });
});
