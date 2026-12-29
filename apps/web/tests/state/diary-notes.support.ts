/** The diary of the reader's own space, open on today. */
import { expect, vi } from 'vitest';

import { dateOfUtc } from '$lib/logic/dates.ts';
import { monthDayOf } from '$lib/logic/diary-days.ts';
import { DiaryStore, firstDiary } from '$lib/state/diary.svelte.ts';
import type { MemoryBackend } from '$lib/state/memory/backend.ts';
// Loaded before a room is opened, as the page has it by then (`memory-diaries.test.ts` too).
import '$lib/state/memory/rooms.ts';

import { held } from '../support/held.ts';
import { setup } from './support.ts';

export async function ownSpace(backend: MemoryBackend): Promise<string> {
  const own = (await backend.workspaces()).find((workspace) => workspace.kind === 'personal');
  if (!own) throw new Error('no own space');
  return own.id;
}

/** The reader's own space open in the workspace, its diary's page on today. */
export async function aPage() {
  const made = setup();
  const ownId = await ownSpace(made.backend);
  await made.workspace.load(ownId);
  const diary = await firstDiary(made.workspace);
  if (!diary) throw new Error('no diary');
  const store = new DiaryStore(made.workspace, diary.id);
  const today = dateOfUtc(made.world.now());
  await store.show(monthDayOf(today));
  /** The day's entry as the backend has it. */
  const stored = async () => (await made.backend.diary.entriesOn(diary.id, monthDayOf(today)))[0];
  return { ...made, ownId, diary, store, today, stored };
}

/** That page with an entry of today, `there`, made before it was shown, and its mood if any. */
export async function aDayMade(mood?: 'bad') {
  const made = await aPage();
  const { store, backend, diary, today } = made;
  const there = await backend.diary.createEntry(diary.id, today);
  if (mood) await backend.diary.patchEntry(diary.id, there.id, { mood });
  await store.show(monthDayOf(today));
  const entry = store.day(today);
  if (mood) {
    await vi.waitFor(() => {
      expect(entry.entry?.mood).toBe(mood);
    });
  }
  return { ...made, there, entry };
}

/** Holds the next `count` writes of an entry on their way, each until its `release` lets it through. */
export function holdPatches(backend: MemoryBackend, count = 1) {
  const patch = backend.diary.patchEntry.bind(backend.diary);
  const patching = vi.spyOn(backend.diary, 'patchEntry');
  const release = Array.from({ length: count }, () => {
    const gate = held<undefined>();
    patching.mockImplementationOnce(async (...args) => {
      await gate.promise;
      return patch(...args);
    });
    return () => {
      gate.answer(undefined);
    };
  });
  return { patching, release: () => release.shift()?.() };
}
