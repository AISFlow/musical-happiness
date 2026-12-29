/**
 * The calendar of a diary: its written days and runs, which follow what is
 * written in the diary, read again after a change and dropped after a close.
 * What a day carries besides its body is in `diary-notes.test.ts`.
 */
import { describe, expect, it, vi } from 'vitest';

import { addDays } from '$lib/logic/dates.ts';
import { monthDayOf } from '$lib/logic/diary-days.ts';
import { BackendError } from '$lib/state/backend.ts';
import { DiaryStore } from '$lib/state/diary.svelte.ts';
// Loaded before a room is opened, as the page has it by then (`memory-diaries.test.ts` too).
import '$lib/state/memory/rooms.ts';

import { settle } from './support.ts';
import { aPage } from './diary-notes.support.ts';

describe('the calendar of a diary', () => {
  it('marks the written days of its month by mood, and follows what is written and deleted', async () => {
    const { store, backend, diary, today } = await aPage();
    await vi.waitFor(() => {
      expect(store.calendar.counted).toBe(true);
    });
    expect(store.calendar.runs).toEqual([]);
    await store.calendar.showMonth(today);
    expect(store.calendar.days).toEqual([]);
    const device = backend.as(backend.userId).diary;
    const made = await device.createEntry(diary.id, today);
    await device.patchEntry(diary.id, made.id, { mood: 'great' });
    await vi.waitFor(() => {
      expect(store.calendar.days).toEqual([{ date: today, entryId: made.id, mood: 'great' }]);
      expect(store.calendar.runs).toEqual([{ from: today, to: today, days: 1 }]);
    });
    await device.deleteEntry(diary.id, made.id);
    await vi.waitFor(() => {
      expect(store.calendar.days).toEqual([]);
      expect(store.calendar.runs).toEqual([]);
    });
    store.close();
  });

  it('counts again what was written while it was first counted', async () => {
    const { store: first, backend, diary, today, workspace } = await aPage();
    // The page's own store reads no more: the reads counted are the new one's.
    first.close();
    const runs = backend.diary.runs.bind(backend.diary);
    let release = (): void => undefined;
    const reading = vi.spyOn(backend.diary, 'runs').mockImplementationOnce(
      (id) =>
        new Promise((resolve, reject) => {
          const answer = runs(id);
          release = () => {
            answer.then(resolve, reject);
          };
        }),
    );
    const store = new DiaryStore(workspace, diary.id);
    await store.show(monthDayOf(today));
    // Written while the first count is on its way, which read the diary before.
    await backend.as(backend.userId).diary.createEntry(diary.id, today);
    await settle();
    release();
    await vi.waitFor(() => {
      expect(store.calendar.runs).toEqual([{ from: today, to: today, days: 1 }]);
    });
    expect(reading).toHaveBeenCalledTimes(2);
    store.close();
  });

  it('counts once what is missed is read, where the first count was refused', async () => {
    const { store: first, backend, diary, today, workspace } = await aPage();
    first.close();
    await backend.diary.createEntry(diary.id, today);
    const reading = vi
      .spyOn(backend.diary, 'runs')
      .mockRejectedValueOnce(new BackendError(500, { detail: 'down' }));
    const store = new DiaryStore(workspace, diary.id);
    await store.show(monthDayOf(today));
    await settle();
    expect(store.calendar.counted).toBe(false);
    // What is heard meanwhile (every key typed in a note) does not read the runs again.
    store.calendar.heard(await backend.diary.entriesOn(diary.id, monthDayOf(today)));
    await settle();
    expect(reading).toHaveBeenCalledTimes(1);
    store.calendar.resync();
    await vi.waitFor(() => {
      expect(store.calendar.runs).toEqual([{ from: today, to: today, days: 1 }]);
    });
    store.close();
  });

  it('waits for resync when a later recount is refused, instead of asking on every edit', async () => {
    const { store: first, backend, diary, today, workspace } = await aPage();
    first.close();
    const store = new DiaryStore(workspace, diary.id);
    const reading = vi.spyOn(backend.diary, 'runs');
    await store.show(monthDayOf(today));
    await vi.waitFor(() => {
      expect(store.calendar.counted).toBe(true);
    });
    expect(reading).toHaveBeenCalledTimes(1);
    // Next recount (triggered by a new entry) is refused with 500.
    reading.mockRejectedValueOnce(new BackendError(500, { detail: 'down' }));
    const made = await backend.as(backend.userId).diary.createEntry(diary.id, today);
    await vi.waitFor(() => {
      expect(reading).toHaveBeenCalledTimes(2);
    });
    await settle();
    // Repeated edits on that day do not re-trigger `runs` while refused.
    store.calendar.heard([made]);
    store.calendar.heard([made]);
    await settle();
    expect(reading).toHaveBeenCalledTimes(2);
    // Resync retries and clears the refused state.
    store.calendar.resync();
    await vi.waitFor(() => {
      expect(store.calendar.runs).toEqual([{ from: today, to: today, days: 1 }]);
    });
    expect(reading).toHaveBeenCalledTimes(3);
    store.close();
  });

  it('still retries after a failing in-flight count when resync arrived meanwhile', async () => {
    const { store: first, backend, diary, today, workspace } = await aPage();
    first.close();
    await backend.diary.createEntry(diary.id, today);
    let rejectInFlight = (): void => undefined;
    const reading = vi.spyOn(backend.diary, 'runs').mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          rejectInFlight = () => {
            reject(new BackendError(500, { detail: 'connection dropped' }));
          };
        }),
    );
    const store = new DiaryStore(workspace, diary.id);
    await store.show(monthDayOf(today));
    expect(reading).toHaveBeenCalledTimes(1);
    // Resync arrives while the first (doomed) count is still in flight.
    store.calendar.resync();
    rejectInFlight();
    await vi.waitFor(() => {
      expect(store.calendar.runs).toEqual([{ from: today, to: today, days: 1 }]);
    });
    expect(reading).toHaveBeenCalledTimes(2);
    store.close();
  });

  it('is each diary’s own', async () => {
    const { store, backend, ownId, today, workspace } = await aPage();
    const other = await backend.diary.createDiary(ownId, { title: 'Runs' });
    workspace.receiveContainer(other);
    const yesterday = addDays(today, -1);
    await backend.diary.createEntry(other.id, yesterday);
    await backend.diary.createEntry(other.id, today);
    const second = new DiaryStore(workspace, other.id);
    await second.show(monthDayOf(today));
    await vi.waitFor(() => {
      expect(second.calendar.runs).toEqual([{ from: yesterday, to: today, days: 2 }]);
      expect(store.calendar.counted).toBe(true);
    });
    expect(store.calendar.runs).toEqual([]);
    await store.calendar.showMonth(today);
    expect(store.calendar.days).toEqual([]);
    store.close();
    second.close();
  });

  it('ignores in-flight entries, month days, and runs completions or errors after close()', async () => {
    const { store: first, backend, diary, today, workspace } = await aPage();
    first.close();
    const reportSpy = vi.spyOn(workspace, 'report');

    let rejectEntries!: () => void;
    vi.spyOn(backend.diary, 'entriesOn').mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          rejectEntries = () => {
            reject(new BackendError(500, { detail: 'late entries failure' }));
          };
        }),
    );
    let rejectDays!: () => void;
    vi.spyOn(backend.diary, 'days').mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          rejectDays = () => {
            reject(new BackendError(500, { detail: 'late days failure' }));
          };
        }),
    );
    let rejectRuns!: () => void;
    const runsSpy = vi.spyOn(backend.diary, 'runs').mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          rejectRuns = () => {
            reject(new BackendError(500, { detail: 'late runs failure' }));
          };
        }),
    );

    const store = new DiaryStore(workspace, diary.id);
    const showing = store.show(monthDayOf(today));
    const showingMonth = store.calendar.showMonth(today);
    // Queue a recount so #count's finally would retry if not guarded by close().
    store.calendar.resync();
    store.close();

    rejectEntries();
    rejectDays();
    rejectRuns();
    await Promise.all([showing, showingMonth]);
    await settle();

    expect(reportSpy).not.toHaveBeenCalled();
    expect(runsSpy).toHaveBeenCalledTimes(1);
    expect(store.calendar.counted).toBe(false);
    expect(store.calendar.days).toEqual([]);
  });

  it('does not overwrite newer realtime writes or deletes when an earlier showMonth read resolves late', async () => {
    const { store, backend, diary, today } = await aPage();
    const device = backend.as(backend.userId).diary;
    const origDays = backend.diary.days.bind(backend.diary);

    // 1) Realtime write arrives while showMonth is in flight with a stale empty snapshot.
    let releaseStaleWriteRead!: () => void;
    let calls = 0;
    const daysSpy = vi.spyOn(backend.diary, 'days').mockImplementation((id, from, to) => {
      calls += 1;
      if (calls === 1) {
        return new Promise((resolve) => {
          releaseStaleWriteRead = () => {
            resolve([]);
          };
        });
      }
      return origDays(id, from, to);
    });

    const showingWrite = store.calendar.showMonth(today);
    await vi.waitFor(() => {
      expect(releaseStaleWriteRead).toBeDefined();
    });
    const made = await device.createEntry(diary.id, today);
    await vi.waitFor(() => {
      expect(store.calendar.days).toEqual([{ date: today, entryId: made.id, mood: null }]);
    });

    releaseStaleWriteRead();
    await showingWrite;
    expect(store.calendar.days).toEqual([{ date: today, entryId: made.id, mood: null }]);
    expect(daysSpy).toHaveBeenCalledTimes(2);

    // 2) Realtime delete arrives while showMonth is in flight with a stale snapshot containing `made`.
    let releaseStaleDeleteRead!: () => void;
    daysSpy.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          releaseStaleDeleteRead = () => {
            resolve([{ date: today, entryId: made.id, mood: null }]);
          };
        }),
    );

    const showingDelete = store.calendar.showMonth(today);
    await vi.waitFor(() => {
      expect(releaseStaleDeleteRead).toBeDefined();
    });
    await device.deleteEntry(diary.id, made.id);
    await vi.waitFor(() => {
      expect(store.calendar.days).toEqual([]);
    });

    releaseStaleDeleteRead();
    await showingDelete;
    expect(store.calendar.days).toEqual([]);
    expect(daysSpy).toHaveBeenCalledTimes(4);
    store.close();
  });
});
