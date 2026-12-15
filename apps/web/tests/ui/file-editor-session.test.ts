/**
 * The saving of an edited document (lib/file-viewer/editing.svelte.ts), with
 * a frame and a file's versions stood in for: nothing is stored that is not a
 * document of the format opened, nothing that loses something without the
 * writer's choice, and nothing over a newer version of the file.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import FileViewer from '$lib/components/file-viewer/FileViewer.svelte';
import {
  EditingSession,
  editorAddress,
  type EditedFile,
  type EditLimits,
} from '$lib/file-viewer/editing.svelte.ts';
import type { FromEditor, Loss, Recount, ToEditor } from '$lib/file-viewer/editor-protocol.ts';
import { setHangulSource } from '$lib/file-viewer/hangul.ts';
import type { HeldFileLease, WriteRefusal } from '$lib/file-viewer/lease.svelte.ts';
import type {
  FileVersion,
  VersionsSource,
  VersionUpload,
} from '$lib/file-viewer/versions.svelte.ts';
import { cleanFilename } from '$lib/save.ts';

import { koreanHwp, koreanHwpx } from '../support/hwp-files.ts';
import { koreanPdf } from '../support/viewer-files.ts';

const LIMITS: EditLimits = {
  bytes: 1 << 20,
  ready: 1_000,
  open: 2_000,
  export: 3_000,
  engine: 4_000,
};

const LOSS: Loss = {
  code: 'binaryContentEmptied',
  subject: 'binaryData',
  reason: 'resourceReadFailedOrLimitExceeded',
  path: 'BinData/image1.png',
};

const bufferOf = (data: Uint8Array): ArrayBuffer => {
  const copy = new ArrayBuffer(data.byteLength);
  new Uint8Array(copy).set(data);
  return copy;
};

const HWPX = koreanHwpx();
const HWP = koreanHwp();
/** An export that loses nothing, as the frame says it. */
const EXPORTED = {
  kind: 'exported',
  count: 0,
  losses: [],
  unprotected: false,
  recounts: [],
} as const;

class Stale extends Error {}

/** A file's versions: what was uploaded, written and attached, and what the next write comes to. */
function versions() {
  const made = {
    uploads: [] as File[],
    kept: new Map<string, string>(),
    added: [] as { base: number; upload: VersionUpload }[],
    /** Attached as a file of its own, by the name the card shows: its upload's, as kept (cut). */
    apart: [] as string[],
    /** The file's newest version. */
    head: 4,
    /** What the upload comes to: up, failed (told elsewhere), or given up there. */
    uploading: true as boolean | 'stopped',
    refusing: false,
  };
  const source: VersionsSource = {
    canWrite: true,
    list: () => Promise.resolve([]),
    bytes: () => Promise.resolve(new Blob()),
    upload: (file): Promise<VersionUpload | 'stopped' | undefined> => {
      made.uploads.push(file);
      if (made.uploading === 'stopped') return Promise.resolve('stopped');
      if (!made.uploading) return Promise.resolve(undefined);
      const fileId = `upload-${String(made.uploads.length)}`;
      const fitted = cleanFilename(file.name);
      const name = 'name' in fitted ? fitted.name : '';
      made.kept.set(fileId, name);
      return Promise.resolve({ fileId, name, size: file.size, contentType: file.type });
    },
    add: (base, upload) => {
      made.added.push({ base, upload });
      if (made.refusing) return Promise.reject(new Error('refused'));
      if (base !== made.head) return Promise.reject(new Stale());
      made.head += 1;
      return Promise.resolve({ version: made.head } as FileVersion);
    },
    restore: () => Promise.reject(new Error('not asked here')),
    attachApart: (upload) => {
      made.apart.push(made.kept.get(upload.fileId) ?? '');
      return made.refusing ? Promise.reject(new Error('refused')) : Promise.resolve();
    },
    refusalOf: (error): WriteRefusal => (error instanceof Stale ? 'stale' : 'failed'),
    userName: () => undefined,
    learnUsers: () => Promise.resolve(),
    me: 'me',
    lease: () => Promise.resolve({ editing: false, editorId: '' }),
    holdLease: () => Promise.resolve({ leaseId: 'lease', seconds: 90 }),
    releaseLease: () => Promise.resolve(),
  };
  return { made, source };
}

/** A session on a frame in the page, with what it sent the frame and a way to answer as the frame. */
function editing(
  file: Partial<EditedFile> = {},
  engine = () => Promise.resolve(new ArrayBuffer(8)),
) {
  const left = vi.fn();
  const input = vi.fn();
  const { made, source } = versions();
  const edited: EditedFile = {
    name: '회의록.hwpx',
    format: 'hwpx',
    bytes: bufferOf(HWPX),
    version: 4,
    ...file,
  };
  const session = new EditingSession(edited, source, {
    theme: () => 'dark',
    lang: () => 'ko',
    apartName: (name) => `copy of ${name}`,
    limits: LIMITS,
    engine,
    onLeave: left,
    onInput: input,
  });
  const frame = document.createElement('iframe');
  document.body.append(frame);
  const sent: { message: ToEditor; transfer: unknown[] }[] = [];
  const inside = frame.contentWindow;
  if (!inside) throw new Error('the frame has no window');
  vi.spyOn(inside, 'postMessage').mockImplementation(((message: ToEditor, _to, transfer) => {
    sent.push({ message, transfer: (transfer as unknown[] | undefined) ?? [] });
  }) as Window['postMessage']);
  const detach = session.attach(frame);
  const says = (
    data: FromEditor | Record<string, unknown>,
    source: Window | null = inside,
    origin = 'null',
  ) => {
    window.dispatchEvent(new MessageEvent('message', { data, origin, source }));
  };
  const settled = async (): Promise<void> => {
    await vi.advanceTimersByTimeAsync(0);
  };
  /** The document open, as far as the frame says. */
  const opened = async (): Promise<void> => {
    says({ kind: 'ready' });
    await settled();
    says({ kind: 'opened', pages: 2 });
    await settled();
  };
  /** The frame's answer to the last request to export. */
  const exports = (
    data: Uint8Array,
    losses: Loss[] = [],
    unprotected = false,
    recounts: Recount[] = [],
  ): void => {
    const asked = sent.findLast(({ message }) => message.kind === 'export')?.message;
    if (asked?.kind !== 'export') throw new Error('no export was asked');
    says({
      kind: 'exported',
      request: asked.request,
      bytes: bufferOf(data),
      count: losses.length,
      losses,
      unprotected,
      recounts,
    });
  };
  const kinds = (): string[] => sent.map(({ message }) => message.kind);
  return {
    session,
    made,
    frame,
    sent,
    says,
    settled,
    opened,
    exports,
    kinds,
    detach,
    edited,
    left,
    input,
  };
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

describe('a document handed to the editor’s frame', () => {
  it('goes with rhwp’s engine once the frame is ready, both handed over, and opens', async () => {
    const { session, sent, says, settled, edited } = editing();
    expect(session.status).toEqual({ name: 'opening' });
    expect(sent).toEqual([]);
    says({ kind: 'ready' });
    await settled();
    expect(sent).toHaveLength(1);
    const [{ message, transfer }] = sent as [(typeof sent)[number]];
    expect(message).toMatchObject({
      kind: 'open',
      format: 'hwpx',
      name: '회의록.hwpx',
      theme: 'dark',
      lang: 'ko',
    });
    if (message.kind !== 'open') throw new Error('not opened');
    expect(message.bytes).toBe(edited.bytes);
    expect(transfer).toEqual([message.bytes, message.engine]);
    // A second "ready" hands nothing over again.
    says({ kind: 'ready' });
    await settled();
    expect(sent).toHaveLength(1);
    says({ kind: 'opened', pages: 2 });
    expect(session.status).toEqual({ name: 'ready', pages: 2 });
    says({ kind: 'changed', dirty: true });
    expect(session.dirty).toBe(true);
  });

  it('is not handed over when the engine does not come', async () => {
    const { session, sent, says, settled } = editing({}, () => Promise.reject(new Error('gone')));
    says({ kind: 'ready' });
    await settled();
    expect(session.status).toEqual({ name: 'failed', reason: 'engine' });
    expect(sent).toEqual([]);
  });

  it('is given up when the frame, the engine or the opening takes too long, each told apart', async () => {
    const never = editing();
    await vi.advanceTimersByTimeAsync(LIMITS.ready);
    expect(never.session.status).toEqual({ name: 'failed', reason: 'unstarted' });
    // Given up, it is not heard, nor handed the document, when it says it is ready after all.
    never.says({ kind: 'ready' });
    await never.settled();
    expect(never.session.status).toEqual({ name: 'failed', reason: 'unstarted' });
    expect(never.sent).toEqual([]);

    let arrive = (_bytes: ArrayBuffer): void => undefined;
    const asked = vi.fn(() => new Promise<ArrayBuffer>((resolve) => (arrive = resolve)));
    const waiting = editing({}, asked);
    waiting.says({ kind: 'ready' });
    await vi.advanceTimersByTimeAsync(LIMITS.engine - 1);
    expect(waiting.session.status).toEqual({ name: 'opening' });
    await vi.advanceTimersByTimeAsync(1);
    expect(waiting.session.status).toEqual({ name: 'failed', reason: 'engine' });
    // An engine that comes after it was given up hands the frame nothing.
    expect(asked).toHaveBeenCalledTimes(1);
    arrive(new ArrayBuffer(8));
    await vi.advanceTimersByTimeAsync(0);
    expect(waiting.session.status).toEqual({ name: 'failed', reason: 'engine' });
    expect(waiting.sent).toEqual([]);

    const slow = editing();
    slow.says({ kind: 'ready' });
    await slow.settled();
    await vi.advanceTimersByTimeAsync(LIMITS.open);
    expect(slow.session.status).toEqual({ name: 'failed', reason: 'slow' });
    // What a failed frame says afterwards is not heard.
    slow.says({ kind: 'opened', pages: 2 });
    expect(slow.session.status).toEqual({ name: 'failed', reason: 'slow' });
  });

  it('fails as the frame says, and when the frame loads another document', async () => {
    const refused = editing();
    refused.says({ kind: 'ready' });
    await refused.settled();
    refused.says({ kind: 'failed', reason: 'locked' });
    expect(refused.session.status).toEqual({ name: 'failed', reason: 'locked' });

    const away = editing();
    await away.opened();
    away.frame.dispatchEvent(new Event('load'));
    expect(away.session.status.name).toBe('ready');
    expect(away.frame.isConnected).toBe(true);
    away.frame.dispatchEvent(new Event('load'));
    expect(away.session.status).toEqual({ name: 'failed', reason: 'editor' });
    expect(away.frame.isConnected).toBe(false);
    expect(away.frame.src).toBe('about:blank');
  });

  it('hears only its own frame, opaque null origin, and only the protocol’s messages', async () => {
    const { session, says, settled, sent, detach } = editing();
    says({ kind: 'ready' }, window);
    says({ kind: 'ready' }, null);
    says({ kind: 'ready' }, undefined, 'https://evil.example');
    says({ kind: 'ready' }, undefined, '');
    says({ kind: 'ready', more: true });
    await settled();
    expect(sent).toEqual([]);
    detach();
    says({ kind: 'ready' });
    await settled();
    expect(sent).toEqual([]);
    expect(session.status).toEqual({ name: 'opening' });
  });

  it('lets the writer out to the app’s controls when the frame says they asked (F6)', async () => {
    const { opened, says, left } = editing();
    await opened();
    expect(left).not.toHaveBeenCalled();
    says({ kind: 'leave' });
    expect(left).toHaveBeenCalledOnce();
  });

  it('tells the writer’s input in the document, which holds the file’s lease', async () => {
    const { opened, says, input } = editing();
    await opened();
    expect(input).not.toHaveBeenCalled();
    says({ kind: 'input' });
    says({ kind: 'input' });
    expect(input).toHaveBeenCalledTimes(2);
    // Not in the protocol's shape: nothing is told.
    says({ kind: 'input', at: 1 });
    expect(input).toHaveBeenCalledTimes(2);
  });

  it('is at the editor’s address, with the profile of a host that saves', () => {
    expect(editorAddress(document)).toMatch(/\/editor-frame\.html\?chrome=embed$/);
  });
});

describe('saving what was edited', () => {
  it('ignores save-asked without userActivation, and requires parent confirmation when save-asked is active', async () => {
    const { session, made, opened, exports, settled, kinds, says } = editing();
    await opened();
    Object.defineProperty(navigator, 'userActivation', {
      value: { isActive: false, hasBeenActive: false },
      configurable: true,
    });
    says({ kind: 'save-asked' });
    expect(session.saving).toEqual({ name: 'idle' });
    expect(kinds()).toEqual(['open']);

    Object.defineProperty(navigator, 'userActivation', {
      value: { isActive: true, hasBeenActive: true },
      configurable: true,
    });
    says({ kind: 'save-asked' });
    expect(session.saving).toEqual({ name: 'exporting' });
    exports(HWPX);
    await settled();
    // Even with zero losses, frame-initiated saves stop at parent confirmation first.
    expect(session.saving).toMatchObject({ name: 'confirm' });
    expect(made.uploads).toEqual([]);
    session.dismiss();
    expect(session.saving).toEqual({ name: 'idle' });
    expect(made.uploads).toEqual([]);

    says({ kind: 'save-asked' });
    exports(HWPX);
    await settled();
    expect(session.saving).toMatchObject({ name: 'confirm' });
    session.confirmSave();
    await settled();
    expect(made.added.map(({ base }) => base)).toEqual([4]);
    expect(session.saved).toMatchObject({ as: 'version', version: { version: 5 } });
  });

  it('makes it the file’s new version when saved from the parent toolbar, written from the one opened, and then from that', async () => {
    const { session, made, opened, exports, settled, kinds, says, frame } = editing();
    session.save();
    expect(kinds()).toEqual([]);
    await opened();
    says({ kind: 'changed', dirty: true });
    const focus = vi.spyOn(frame, 'focus');
    session.save();
    expect(session.saving).toEqual({ name: 'exporting' });
    expect(session.busy).toBe(true);
    // Asked once: a second request while the first is under way is not sent.
    session.save();
    expect(kinds()).toEqual(['open', 'export']);
    exports(HWPX);
    await settled();
    expect(made.uploads).toHaveLength(1);
    expect(made.uploads[0]?.name).toBe('copy of 회의록.hwpx'); // a version keeps the file's name
    expect(made.uploads[0]?.type).toBe('application/hwp+zip');
    expect(made.uploads[0]?.size).toBe(HWPX.length);
    expect(made.added.map(({ base }) => base)).toEqual([4]);
    expect(session.saved).toMatchObject({ as: 'version', version: { version: 5 } });
    expect(session.saving).toEqual({ name: 'idle' });
    expect(kinds()).toEqual(['open', 'export', 'stored']);
    expect(focus).toHaveBeenCalled();

    session.save();
    exports(HWPX);
    await settled();
    expect(made.added.map(({ base }) => base)).toEqual([4, 5]);
    expect(session.saved).toMatchObject({ as: 'version', version: { version: 6 } });
  });

  it('saves an HWP as an HWP', async () => {
    const { session, made, opened, exports, settled } = editing({
      name: '회의록.hwp',
      format: 'hwp',
      bytes: bufferOf(HWP),
    });
    await opened();
    session.save();
    exports(HWP);
    await settled();
    expect(made.uploads[0]?.type).toBe('application/x-hwp');
    expect(session.saved).toMatchObject({ as: 'version' });
  });

  it.each([
    ['a PDF', koreanPdf(1), 'not-a-document'],
    ['an HWP where an HWPX was opened', HWP, 'not-a-document'],
    ['nothing', new Uint8Array(0), 'not-a-document'],
    ['bytes of no kind', new Uint8Array(64).fill(7), 'not-a-document'],
    ['more than is saved', new Uint8Array(LIMITS.bytes + 1), 'too-large'],
  ])('stores nothing when the frame hands back %s', async (_, data, reason) => {
    const { session, made, opened, exports, settled, kinds } = editing();
    await opened();
    session.save();
    exports(data);
    await settled();
    expect(session.saving).toEqual({ name: 'failed', reason });
    expect(made.uploads).toEqual([]);
    expect(session.saved).toBeUndefined();
    expect(kinds()).not.toContain('stored');
    session.dismiss();
    expect(session.saving).toEqual({ name: 'idle' });
  });

  it('stores nothing when the export fails, does not come, or is not the one asked for', async () => {
    const { session, made, opened, says, settled, sent } = editing();
    await opened();
    session.save();
    says({ kind: 'export-failed', request: 7 });
    expect(session.saving).toEqual({ name: 'exporting' });
    says({ ...EXPORTED, request: 7, bytes: bufferOf(HWPX) });
    await settled();
    expect(made.uploads).toEqual([]);
    says({ kind: 'export-failed', request: 1 });
    expect(session.saving).toEqual({ name: 'failed', reason: 'export' });

    session.dismiss();
    session.save();
    expect(sent.at(-1)?.message).toEqual({ kind: 'export', request: 2 });
    await vi.advanceTimersByTimeAsync(LIMITS.export);
    expect(session.saving).toEqual({ name: 'failed', reason: 'export' });
    // The answer to a request given up, or to the one before, stores nothing.
    says({ ...EXPORTED, request: 2, bytes: bufferOf(HWPX) });
    says({ ...EXPORTED, request: 1, bytes: bufferOf(HWPX) });
    await settled();
    expect(made.uploads).toEqual([]);
  });

  it('says so when the upload or the writing is refused', async () => {
    const up = editing();
    await up.opened();
    up.made.uploading = false;
    up.session.save();
    up.exports(HWPX);
    await up.settled();
    expect(up.session.saving).toEqual({ name: 'failed', reason: 'upload' });
    expect(up.made.added).toEqual([]);

    // Given up in the stack of uploads, which then says nothing of it: said here.
    const stopped = editing();
    await stopped.opened();
    stopped.made.uploading = 'stopped';
    stopped.session.save();
    stopped.exports(HWPX);
    await stopped.settled();
    expect(stopped.session.saving).toEqual({ name: 'failed', reason: 'stopped' });
    expect(stopped.made.added).toEqual([]);

    const refused = editing();
    await refused.opened();
    refused.made.refusing = true;
    refused.session.save();
    refused.exports(HWPX);
    await refused.settled();
    expect(refused.session.saving).toEqual({ name: 'failed', reason: 'refused' });
    expect(refused.kinds()).not.toContain('stored');
  });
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

describe('FileViewer lease acquisition across version switches', () => {
  beforeEach(() => {
    vi.useRealTimers();
    setHangulSource(() => Promise.resolve(true));
  });

  afterEach(() => {
    cleanup();
    setHangulSource(() => Promise.resolve(true));
  });

  it('releases the acquired lease and discards refusal effects when switching to a historical version while Edit is pending', async () => {
    const blob = new Blob([bufferOf(HWPX)], { type: 'application/hwp+zip' });
    const v2: FileVersion = {
      version: 2,
      createdAt: 20,
      createdBy: 'me',
      size: HWPX.byteLength,
      isCurrent: true,
      restoredFrom: null,
    };
    const v1: FileVersion = {
      version: 1,
      createdAt: 10,
      createdBy: 'me',
      size: HWPX.byteLength,
      isCurrent: false,
      restoredFrom: null,
    };

    const released: string[] = [];
    let resolveHold!: (value: HeldFileLease | 'editing') => void;
    let rejectHold: ((error: unknown) => void) | undefined;
    let holdCalls = 0;
    const { source } = versions();
    const viewerSource: VersionsSource = {
      ...source,
      list: () => Promise.resolve([v2, v1]),
      bytes: () => Promise.resolve(blob),
      holdLease: () => {
        holdCalls += 1;
        return new Promise((resolve, reject) => {
          resolveHold = resolve;
          rejectHold = reject;
        });
      },
      releaseLease: (leaseId) => {
        released.push(leaseId);
        return Promise.resolve();
      },
    };

    const onEdit = vi.fn();
    render(FileViewer, {
      props: {
        file: { name: '회의록.hwpx', size: HWPX.byteLength, read: () => Promise.resolve(blob) },
        versions: viewerSource,
        onClose: () => undefined,
        onEdit,
      },
    });

    // Wait for the frame to mount, mark the latest v2 shown, and click Edit.
    const frame = await screen.findByTestId<HTMLIFrameElement>('file-viewer-frame');
    await waitFor(() => {
      expect(frame.contentWindow).not.toBeNull();
    });
    window.dispatchEvent(
      new MessageEvent('message', {
        data: { kind: 'shown', pages: 1 },
        origin: 'null',
        source: frame.contentWindow,
      }),
    );
    const editBtn = await screen.findByTestId('file-viewer-edit');
    await fireEvent.click(editBtn);
    await waitFor(() => {
      expect(holdCalls).toBe(1);
    });

    // Open Versions and switch to historical v1 while lease acquisition for v2 is still pending.
    await fireEvent.click(screen.getByTestId('file-viewer-versions'));
    const listEl = await screen.findByTestId('file-versions-list');
    const v1Row = listEl.querySelector<HTMLElement>('li[data-version="1"]');
    if (!v1Row) throw new Error('expected version 1 row');
    await fireEvent.click(within(v1Row).getByTestId('file-version-view'));
    await waitFor(() => {
      expect(screen.getByTestId('file-viewer-older')).toBeTruthy();
    });

    // Lease settles as held for superseded v2: must release lease and NOT launch editor over v1.
    resolveHold({ leaseId: 'stale-lease-1', seconds: 90 });
    await waitFor(() => {
      expect(released).toEqual(['stale-lease-1']);
    });
    expect(onEdit).not.toHaveBeenCalled();
    expect(screen.getByTestId('file-viewer-older')).toBeTruthy();

    // Also verify refusal path: switch back to v2, click Edit, switch to v1, reject lease -> no stale editNote on v1.
    const v2Row = listEl.querySelector<HTMLElement>('li[data-version="2"]');
    if (!v2Row) throw new Error('expected version 2 row');
    await fireEvent.click(within(v2Row).getByTestId('file-version-view'));
    const frame2 = await screen.findByTestId<HTMLIFrameElement>('file-viewer-frame');
    await waitFor(() => {
      expect(frame2.contentWindow).not.toBeNull();
    });
    window.dispatchEvent(
      new MessageEvent('message', {
        data: { kind: 'shown', pages: 1 },
        origin: 'null',
        source: frame2.contentWindow,
      }),
    );
    await fireEvent.click(await screen.findByTestId('file-viewer-edit'));
    await waitFor(() => {
      expect(holdCalls).toBe(2);
    });
    await fireEvent.click(within(v1Row).getByTestId('file-version-view'));
    await waitFor(() => {
      expect(screen.getByTestId('file-viewer-older')).toBeTruthy();
    });
    rejectHold?.(new Error('network failure'));
    await Promise.resolve();
    await Promise.resolve();
    expect(onEdit).not.toHaveBeenCalled();
    expect(screen.getByTestId('file-viewer-editing').textContent.trim()).toBe('');
  });
});
