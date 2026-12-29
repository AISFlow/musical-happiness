/** The diary of the reader's own space, open on today. */

import { dateOfUtc } from '$lib/logic/dates.ts';
import { monthDayOf } from '$lib/logic/diary-days.ts';
import { DiaryStore, firstDiary } from '$lib/state/diary.svelte.ts';
import type { MemoryBackend } from '$lib/state/memory/backend.ts';
// Loaded before a room is opened, as the page has it by then (`memory-diaries.test.ts` too).
import '$lib/state/memory/rooms.ts';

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
  return { ...made, ownId, diary, store, today };
}
