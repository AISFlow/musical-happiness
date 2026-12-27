/**
 * Where a review is saved: the journals of a workspace the reader may write
 * in. A diary is no journal and is not listed among them. What is not listed
 * is refused before anything is asked of it, so the identifier of a diary, had
 * it come here, would reach neither the server nor the diary.
 */
import type { DocNode } from '$lib/editor/schema.ts';
import type { Container } from '$lib/logic/wire.ts';
import { accessOf } from '$lib/state/authority-types.ts';
import { isBackendError } from '$lib/state/problems.ts';
import type { Backend } from '$lib/state/backend.ts';

import { inTurns } from './in-turns.ts';

export type JournalBackend = Pick<
  Backend,
  'container' | 'joinContainer' | 'journalList' | 'journals'
>;

type Writes = 'member' | 'joining';

export interface ReviewJournal {
  readonly id: string;
  readonly title: string;
  /** How the reader may add an entry: as they are, or by joining. Undefined where they may not. */
  readonly writes: Writes | undefined;
}

export interface ReviewEntry {
  readonly title: string;
  readonly tag: string;
  readonly body: DocNode;
}

const AT_ONCE = 4;
/** The most journals offered. */
const MOST = 50;
/** The most journals looked into for whether the reader may write there, each one request. */
const MOST_ASKED = 100;

async function journalsOf(backend: JournalBackend, workspaceId: string): Promise<Container[]> {
  const listed = (await backend.journalList?.(workspaceId)) ?? [];
  return listed.filter((one) => one.kind === 'journal' && !one.isTemplate);
}

/** Whether the reader may write in it as they are, or only once they have joined. */
async function writingIn(backend: JournalBackend, journalId: string): Promise<Writes | undefined> {
  const { canEdit, joinPermissions } = accessOf(await backend.container(journalId));
  if (canEdit) return 'member';
  return joinPermissions?.canEdit ? 'joining' : undefined;
}

export interface JournalChoice {
  readonly journals: readonly ReviewJournal[];
  /** Journals not looked into, past the most that are: the reader may be able to write in one. */
  readonly unasked: number;
}

/**
 * The journals to choose from: up to `MOST` the reader may write in among the first
 * `MOST_ASKED`, and after them those they may only read, while there is room. One that is
 * gone or closed to them since it was listed is not there.
 */
export async function reviewJournals(
  backend: JournalBackend,
  workspaceId: string,
  signal?: AbortSignal,
): Promise<JournalChoice> {
  if (!backend.journals) return { journals: [], unasked: 0 };
  const listed = await journalsOf(backend, workspaceId);
  const asked = new Map<string, ReviewJournal>();
  let writable = 0;
  await inTurns(listed.slice(0, MOST_ASKED), AT_ONCE, async ({ id, title }) => {
    signal?.throwIfAborted();
    if (writable >= MOST) return;
    try {
      const writes = await writingIn(backend, id);
      if (writes) writable += 1;
      asked.set(id, { id, title, writes });
    } catch (error) {
      if (!isBackendError(error) || (error.status !== 403 && error.status !== 404)) throw error;
    }
  });
  const known = listed.map(({ id }) => asked.get(id)).filter((one) => one !== undefined);
  const writableFirst = [
    ...known.filter((one) => one.writes),
    ...known.filter((one) => !one.writes),
  ];
  return {
    journals: writableFirst.slice(0, MOST),
    unasked: writable < MOST ? Math.max(0, listed.length - MOST_ASKED) : 0,
  };
}

/**
 * Adds `entry` to a journal of the workspace, joining it first where that is what lets the
 * reader write. `onJoined` hears that they have, which stays so if the entry is refused.
 */
export async function saveReview(
  backend: JournalBackend,
  workspaceId: string,
  journalId: string,
  entry: ReviewEntry,
  onJoined?: () => void,
): Promise<string> {
  const journals = await journalsOf(backend, workspaceId);
  if (!backend.journals || !journals.some(({ id }) => id === journalId)) {
    throw new Error('a review is saved in a journal of the workspace and nowhere else');
  }
  if ((await writingIn(backend, journalId)) === 'joining') {
    await backend.joinContainer(journalId);
    onJoined?.();
  }
  const api = await backend.journals();
  const { title, tag, body } = entry;
  const made = await api.createEntry(journalId, { title, tags: [tag], body });
  return made.id;
}
