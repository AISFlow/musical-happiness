/** An editing session with its frame and the file's versions stood in for. */
import { vi } from 'vitest';

import {
  EditingSession,
  type EditedFile,
  type EditLimits,
} from '$lib/file-viewer/editing.svelte.ts';
import type { FromEditor, Loss, Recount, ToEditor } from '$lib/file-viewer/editor-protocol.ts';
import type { WriteRefusal } from '$lib/file-viewer/lease.svelte.ts';
import type {
  FileVersion,
  VersionsSource,
  VersionUpload,
} from '$lib/file-viewer/versions.svelte.ts';
import { cleanFilename } from '$lib/save.ts';

import { koreanHwp, koreanHwpx } from '../support/hwp-files.ts';

export const LIMITS: EditLimits = {
  bytes: 1 << 20,
  ready: 1_000,
  open: 2_000,
  export: 3_000,
  engine: 4_000,
};

export const LOSS: Loss = {
  code: 'binaryContentEmptied',
  subject: 'binaryData',
  reason: 'resourceReadFailedOrLimitExceeded',
  path: 'BinData/image1.png',
};

export const bufferOf = (data: Uint8Array): ArrayBuffer => {
  const copy = new ArrayBuffer(data.byteLength);
  new Uint8Array(copy).set(data);
  return copy;
};

export const HWPX = koreanHwpx();

export const HWP = koreanHwp();

/** An export that loses nothing, as the frame says it. */
export const EXPORTED = {
  kind: 'exported',
  count: 0,
  losses: [],
  unprotected: false,
  recounts: [],
} as const;

export class Stale extends Error {}

/** A file's versions: what was uploaded, written and attached, and what the next write comes to. */
export function versions() {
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
export function editing(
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
