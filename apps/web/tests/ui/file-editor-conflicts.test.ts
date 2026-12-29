/**
 * What the writer is asked as an edited document is saved: where the save loses
 * something of it, and where the file got a newer version meanwhile. The session
 * itself is in `file-editor-session.test.ts`.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Recount } from '$lib/file-viewer/editor-protocol.ts';

import { LOSS, HWPX, editing } from './file-editor-session.support.ts';

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

describe('a save that loses something of the document', () => {
  it('stores nothing until the writer chose, and nothing when they chose neither', async () => {
    const { session, made, opened, exports, settled, kinds } = editing();
    await opened();
    session.save();
    exports(HWPX, [LOSS]);
    await settled();
    expect(session.saving).toMatchObject({ name: 'lossy', count: 1, losses: [LOSS] });
    expect(session.busy).toBe(true);
    expect(made.uploads).toEqual([]);
    session.dismiss();
    await settled();
    expect(session.saving).toEqual({ name: 'idle' });
    expect(made.uploads).toEqual([]);
    expect(kinds()).not.toContain('stored');
  });

  it('becomes a new version when the writer says so all the same', async () => {
    const { session, made, opened, exports, settled } = editing();
    await opened();
    session.save();
    exports(HWPX, [LOSS]);
    session.saveWithLosses();
    await settled();
    expect(made.added.map(({ base }) => base)).toEqual([4]);
    expect(made.apart).toEqual([]);
    expect(session.saved).toMatchObject({ as: 'version', version: { version: 5 } });
  });

  it('is asked about where a distribution document is saved as an open one, losses or none', async () => {
    const { session, made, opened, exports, settled, kinds } = editing();
    await opened();
    session.save();
    exports(HWPX, [], true);
    await settled();
    expect(session.saving).toMatchObject({
      name: 'lossy',
      count: 0,
      losses: [],
      unprotected: true,
    });
    expect(made.uploads).toEqual([]);
    session.dismiss();
    await settled();
    expect(session.saving).toEqual({ name: 'idle' });
    expect(made.uploads).toEqual([]);
    expect(kinds()).not.toContain('stored');
    session.save();
    exports(HWPX, [LOSS], true);
    await settled();
    expect(session.saving).toMatchObject({ name: 'lossy', count: 1, unprotected: true });
    session.saveWithLosses();
    await settled();
    expect(made.added.map(({ base }) => base)).toEqual([4]);
  });

  it('is asked about where the saved file reads back with other counts, nothing lost', async () => {
    const { session, made, opened, exports, settled, kinds } = editing();
    await opened();
    const recounts: Recount[] = [
      { of: 'pages', before: 157, after: 159 },
      { of: 'controls', id: 'pgnp', before: 3, after: 2 },
    ];
    session.save();
    exports(HWPX, [], false, recounts);
    await settled();
    expect(session.saving).toMatchObject({ name: 'lossy', count: 0, unprotected: false, recounts });
    session.dismiss();
    await settled();
    expect(made.uploads).toEqual([]);
    expect(kinds()).not.toContain('stored');
    session.save();
    exports(HWPX, [], false, recounts);
    await settled();
    session.saveWithLosses();
    await settled();
    expect(made.added.map(({ base }) => base)).toEqual([4]);
  });

  it('becomes a file of its own, the edited file left as it is', async () => {
    const { session, made, opened, exports, settled, kinds } = editing();
    await opened();
    session.save();
    exports(HWPX, [LOSS]);
    session.saveApart();
    await settled();
    expect(made.added).toEqual([]);
    // It went up under its own name, and is attached under it.
    expect(made.uploads.map((file) => file.name)).toEqual(['copy of 회의록.hwpx']);
    expect(made.apart).toEqual(['copy of 회의록.hwpx']);
    expect(session.saved).toEqual({ as: 'apart', name: 'copy of 회의록.hwpx' });
    expect(kinds().at(-1)).toBe('stored');
  });
});

describe('a file that got a newer version while it was edited', () => {
  it('is not written over: the writer is asked, and the edit kept as a file of its own', async () => {
    const { session, made, opened, exports, settled, kinds } = editing();
    await opened();
    made.head = 5;
    session.save();
    exports(HWPX);
    await settled();
    expect(session.saving).toMatchObject({ name: 'stale', upload: { fileId: 'upload-1' } });
    expect(made.added.map(({ base }) => base)).toEqual([4]);
    expect(made.head).toBe(5);
    expect(session.saved).toBeUndefined();
    expect(kinds()).not.toContain('stored');

    session.saveApart();
    await settled();
    // What went up for the version is attached, by the name it went up with: nothing again.
    expect(made.uploads).toHaveLength(1);
    expect(made.apart).toEqual(['copy of 회의록.hwpx']);
    expect(session.saved).toEqual({ as: 'apart', name: 'copy of 회의록.hwpx' });
    expect(session.saving).toEqual({ name: 'idle' });
  });

  it('is left as it is when the writer chose not to keep the edit', async () => {
    const { session, made, opened, exports, settled } = editing();
    await opened();
    made.head = 9;
    session.save();
    exports(HWPX);
    await settled();
    session.dismiss();
    expect(session.saving).toEqual({ name: 'idle' });
    expect(made.apart).toEqual([]);
    expect(made.head).toBe(9);
  });

  it('keeps the edit as a file of its own when the editor was closed meanwhile', async () => {
    const { session, made, opened, exports, settled } = editing();
    await opened();
    made.head = 5;
    session.save();
    exports(HWPX);
    session.close();
    await settled();
    expect(made.apart).toEqual(['copy of 회의록.hwpx']);
    expect(session.saved).toEqual({ as: 'apart', name: 'copy of 회의록.hwpx' });
  });

  it('is said under the name the server kept, which the card shows', async () => {
    // Marked, the name is longer than the server keeps: it is cut, and said as cut.
    const name = `${'회'.repeat(83)}.hwpx`;
    const { session, made, opened, exports, settled } = editing({ name });
    await opened();
    made.head = 5;
    session.save();
    exports(HWPX);
    await settled();
    session.saveApart();
    await settled();
    const kept = `copy of ${'회'.repeat(80)}.hwpx`;
    expect(made.apart).toEqual([kept]);
    expect(session.saved).toEqual({ as: 'apart', name: kept });
  });

  it('says so when the file of its own is refused too', async () => {
    const { session, made, opened, exports, settled } = editing();
    await opened();
    made.head = 5;
    session.save();
    exports(HWPX);
    await settled();
    made.refusing = true;
    session.saveApart();
    await settled();
    expect(session.saving).toEqual({ name: 'failed', reason: 'refused' });
    expect(session.saved).toBeUndefined();
  });
});
