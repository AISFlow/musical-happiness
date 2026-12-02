/**
 * What is being written in the studio and not yet saved, kept on this browser
 * so that a tab closed by mistake, or a page loaded again, finds it.
 *
 * A draft is kept by reader, container, file and the version it was written
 * from (`base`): half a second after the last change (`DraftKeeper`), and at
 * once as the page goes. When the file is opened again its drafts are looked
 * at: one written from the version it is now is offered back ("복구" /
 * "버리기"); one written from an older version (somebody saved a newer one
 * meanwhile) is not put over it, and said as a conflict, its text there to be
 * copied out. A draft goes once the file is saved, or thrown away.
 *
 * Nothing of a diary or of the reader's own space is kept here (`keeps`):
 * what they hold stays on the server alone. Signing out forgets every draft
 * (`STUDIO_KEYS`, `forgetUnscoped`).
 */
import { STUDIO_KEYS } from '$lib/file-viewer/studio.ts';

const PREFIX = `${STUDIO_KEYS}draft:`;

/** The most text a draft keeps, in characters: past it the draft is not kept. */
export const DRAFT_TEXT_LIMIT = 2_000_000;
/** How long after the last change a draft is kept. */
export const DRAFT_DELAY = 500;

/** What a draft holds: a text file's text, or the paragraphs changed of a document. */
export type DraftBody =
  | { readonly kind: 'text'; readonly text: string }
  | {
      readonly kind: 'blocks';
      /** How many paragraphs the document had: a draft for another count is not applied. */
      readonly count: number;
      readonly edits: readonly (readonly [number, string])[];
    };

export interface StudioDraft {
  /** The version it was written from. */
  readonly base: number;
  /** When it was kept, in milliseconds since 1970. */
  readonly savedAt: number;
  readonly body: DraftBody;
}

/** Whose draft of which file. */
export interface DraftPlace {
  readonly userId: string;
  readonly containerId: string;
  readonly fileId: string;
}

const fileKey = ({ userId, containerId, fileId }: DraftPlace): string =>
  `${PREFIX}${userId}:${containerId}:${fileId}:`;

function storage(): Storage | undefined {
  try {
    return localStorage;
  } catch {
    return undefined;
  }
}

function isBody(value: unknown): value is DraftBody {
  if (typeof value !== 'object' || value === null) return false;
  const body = value as Record<string, unknown>;
  if (body.kind === 'text') return typeof body.text === 'string';
  return (
    body.kind === 'blocks' &&
    Number.isInteger(body.count) &&
    Array.isArray(body.edits) &&
    body.edits.every(
      (edit: unknown) =>
        Array.isArray(edit) &&
        edit.length === 2 &&
        Number.isInteger(edit[0]) &&
        typeof edit[1] === 'string',
    )
  );
}

function readDraft(raw: string | null): StudioDraft | undefined {
  if (raw === null) return undefined;
  try {
    const value: unknown = JSON.parse(raw);
    if (typeof value !== 'object' || value === null) return undefined;
    const { base, savedAt, body } = value as Record<string, unknown>;
    if (!Number.isInteger(base) || typeof savedAt !== 'number' || !isBody(body)) return undefined;
    return { base: base as number, savedAt, body };
  } catch {
    return undefined;
  }
}

const sizeOf = (body: DraftBody): number =>
  body.kind === 'text'
    ? body.text.length
    : body.edits.reduce((sum, [, text]) => sum + text.length, 0);

/** Keeps a draft written from `base`; whether it was kept (storage full or refused: not). */
export function keepDraft(
  place: DraftPlace,
  base: number,
  body: DraftBody,
  now = Date.now(),
): boolean {
  const kept = storage();
  if (!kept || sizeOf(body) > DRAFT_TEXT_LIMIT) return false;
  try {
    kept.setItem(`${fileKey(place)}${base}`, JSON.stringify({ base, savedAt: now, body }));
    return true;
  } catch {
    return false;
  }
}

/** The drafts kept of a file, the one written from the newest version first. */
export function draftsOf(place: DraftPlace): StudioDraft[] {
  const kept = storage();
  if (!kept) return [];
  const start = fileKey(place);
  const drafts: StudioDraft[] = [];
  try {
    for (const key of Object.keys(kept)) {
      if (!key.startsWith(start)) continue;
      const draft = readDraft(kept.getItem(key));
      if (draft && key === `${start}${draft.base}`) drafts.push(draft);
    }
  } catch {
    return [];
  }
  return drafts.sort((a, b) => b.base - a.base);
}

/** Forgets the draft of a file written from `base`. */
export function dropDraft(place: DraftPlace, base: number): void {
  try {
    storage()?.removeItem(`${fileKey(place)}${base}`);
  } catch {
    // Nothing to forget without storage.
  }
}

/** Forgets the drafts of a file. */
export function dropDrafts(place: DraftPlace): void {
  const kept = storage();
  if (!kept) return;
  try {
    const start = fileKey(place);
    for (const key of Object.keys(kept)) if (key.startsWith(start)) kept.removeItem(key);
  } catch {
    // Nothing to forget without storage.
  }
}

/**
 * What the drafts of a file come to, the file being at version `current`:
 * one to offer back (written from `current`), and one in conflict (written
 * from an older version), each the newest of its kind.
 */
export function pickDrafts(
  drafts: readonly StudioDraft[],
  current: number,
): { restore: StudioDraft | undefined; conflict: StudioDraft | undefined } {
  return {
    restore: drafts.find((draft) => draft.base === current),
    conflict: drafts.find((draft) => draft.base < current),
  };
}

/** Whether a draft of a file in this container is kept at all: none of a diary or the own space. */
export function keeps(
  container: { readonly kind: string } | undefined,
  ownSpace: boolean,
): boolean {
  return container !== undefined && container.kind !== 'diary' && !ownSpace;
}

/** Runs `write` once changes have rested for `delay`, or at once when flushed. */
export class DraftKeeper {
  readonly #write: () => void;
  readonly #delay: number;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(write: () => void, delay = DRAFT_DELAY) {
    this.#write = write;
    this.#delay = delay;
  }

  /** A change: the draft is kept once changes rest. */
  schedule(): void {
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => {
      this.#timer = undefined;
      this.#write();
    }, this.#delay);
  }

  /** Keeps a draft waiting now (the page goes). */
  flush(): void {
    if (this.#timer === undefined) return;
    clearTimeout(this.#timer);
    this.#timer = undefined;
    this.#write();
  }

  /** Forgets a draft waiting (it was saved, or thrown away). */
  cancel(): void {
    clearTimeout(this.#timer);
    this.#timer = undefined;
  }
}
