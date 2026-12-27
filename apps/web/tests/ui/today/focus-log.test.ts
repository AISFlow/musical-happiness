/**
 * The focus timer and a time log that is not only its own: the reader stops or
 * changes the entry of a focus, another tab saves the same focus, the clock of
 * the log is not this browser's, an answer is late or lost. The log gets the
 * focused time once, and what it does not have is offered.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { FocusSession } from '$lib/features/today/focus-session.svelte.ts';
import { BackendError, isOwnSpace } from '$lib/state/backend.ts';

import { settle } from '../../state/support.ts';
import { makeFocus, MINUTE, NOON_IN_SEOUL, pass, stopClock } from './support.ts';

const stops: (() => void)[] = [];

beforeEach(() => {
  localStorage.clear();
  stopClock({ ticks: true });
});

afterEach(() => {
  for (const stop of stops.splice(0)) stop();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const inMinutes = (moment: number): number => (moment - NOON_IN_SEOUL) / MINUTE;

/** A focus of 25 minutes set going at noon, logged as it goes unless `tracks` is false. */
async function focused({ tracks = true } = {}) {
  const made = await makeFocus(stops);
  const { session, target, entries } = made;
  session.track(tracks);
  const go = () => session.focusOn(target, 'Write the paper');
  /** The minutes past noon of what is offered to the log, and of what it has. */
  const offered = () =>
    session.state.records.map(({ endedAt, ms }) => [endedAt - ms, endedAt].map(inMinutes));
  const spans = async () =>
    (await entries())
      .map(({ startedAt, endedAt }) => [inMinutes(startedAt), inMinutes(endedAt ?? Infinity)])
      .toSorted((a, b) => (a[0] ?? 0) - (b[0] ?? 0));
  return { ...made, go, offered, spans };
}

/** A gate `work` waits at until it is let go. */
function gate(): { held: Promise<void>; go: () => void } {
  let go: () => void = () => undefined;
  const held = new Promise<void>((resolve) => {
    go = resolve;
  });
  return { held, go };
}

describe('a press just after a focus was over, before the page saw it', () => {
  it.each(['pause', 'reset', 'skip', 'aim'] as const)('%s leaves it finished', async (press) => {
    const { session, go, offered } = await focused({ tracks: false });
    await go();
    // The tick that would end it is held.
    vi.setSystemTime(NOON_IN_SEOUL + 25 * MINUTE + 400);
    if (press === 'aim') session.aim(null);
    else session[press]();
    expect(session.state).toMatchObject({ phase: 'short', status: 'idle', focusesDone: 1 });
    expect(offered()).toEqual([[0, 25]]);
  });

  it('start sets the break going', async () => {
    const { session, go, offered } = await focused({ tracks: false });
    await go();
    vi.setSystemTime(NOON_IN_SEOUL + 25 * MINUTE + 400);
    await session.start();
    expect(session.state).toMatchObject({ phase: 'short', status: 'running', focusesDone: 1 });
    expect(offered()).toEqual([[0, 25]]);
  });
});

describe('an entry the reader took in hand while the focus ran', () => {
  it('stays as they stopped it, and the rest of the focus is offered', async () => {
    const { go, tracker, spans, offered } = await focused();
    await go();
    await pass(10);
    await tracker.stopTimer();
    await pass(15);
    expect((await spans())[0]?.map(Math.round)).toEqual([0, 10]);
    expect(offered().map((span) => span.map(Math.round))).toEqual([[10, 25]]);
  });

  it('keeps the end another tab gave it', async () => {
    const { go, backend, tracker, spans, offered } = await focused();
    await go();
    await pass(12);
    await backend.time.patchTimeEntry(tracker.active?.id ?? '', {
      endedAt: NOON_IN_SEOUL + 8 * MINUTE,
    });
    await pass(13);
    expect((await spans())[0]?.map(Math.round)).toEqual([0, 8]);
    expect(offered().map((span) => span.map(Math.round))).toEqual([[8, 25]]);
  });

  it('keeps its other changes, and is still ended with the focus', async () => {
    const { go, backend, tracker, entries } = await focused();
    await go();
    await pass(5);
    await backend.time.patchTimeEntry(tracker.active?.id ?? '', {
      startedAt: NOON_IN_SEOUL - 5 * MINUTE,
      note: 'began before',
    });
    await pass(20);
    expect(await entries()).toMatchObject([
      { startedAt: NOON_IN_SEOUL - 5 * MINUTE, note: 'began before' },
    ]);
    expect(Math.round(inMinutes((await entries())[0]?.endedAt ?? 0))).toBe(25);
  });

  it('runs on where they set it to start after the focus', async () => {
    const { go, backend, tracker, spans, offered } = await focused();
    await go();
    await pass(5);
    await backend.time.patchTimeEntry(tracker.active?.id ?? '', {
      startedAt: NOON_IN_SEOUL + 40 * MINUTE,
    });
    await pass(20);
    expect(await spans()).toEqual([[40, Infinity]]);
    expect(offered().map((span) => span.map(Math.round))).toEqual([[0, 25]]);
  });

  it('is offered again where they deleted it', async () => {
    const { go, tracker, offered } = await focused();
    await go();
    await pass(5);
    await tracker.deleteEntry(tracker.active?.id ?? '');
    await pass(20);
    expect(offered().map((span) => span.map(Math.round))).toEqual([[0, 25]]);
  });
});

describe('an entry whose end could not be sent', () => {
  it.each([
    ['before the focus is over', 5],
    ['after it', 30],
  ])('is not run on by the focus that is resumed: online again %s', async (_, minutes) => {
    const { go, session, backend, spans, offered } = await focused();
    await go();
    const patching = vi
      .spyOn(backend.time, 'patchTimeEntry')
      .mockRejectedValue(new BackendError(0));
    const starting = vi.spyOn(backend.time, 'startTimeEntry');
    await pass(10);
    session.pause();
    await pass(3);
    await session.start();
    expect(session.state).toMatchObject({ status: 'running', entry: null });
    expect(starting).not.toHaveBeenCalled();
    await pass(minutes);
    patching.mockRestore();
    window.dispatchEvent(new Event('online'));
    await settle();
    await pass(30);
    expect((await spans()).map((span) => span.map(Math.round))).toEqual([[0, 10]]);
    expect(offered().map((span) => span.map(Math.round))).toEqual([[13, 28]]);
  });
});

describe('an entry in a space that is locked', () => {
  /** A focus in the reader's own space, which locks as it runs, and is over. */
  async function lockedOut() {
    const made = await focused();
    const { session, workspace, world } = made;
    const own = workspace.workspaces.find(isOwnSpace);
    const kept = world.ownSpaces.get(workspace.me?.id ?? '');
    if (!own || !kept) throw new Error('the seed has no space of the reader’s own');
    const lock = (passwordRequired: boolean) => {
      kept.passwordRequired = passwordRequired;
      workspace.workspaces = workspace.workspaces.map((one) =>
        one.id === own.id ? { ...one, passwordRequired } : one,
      );
    };
    const routine = { kind: 'routine', workspaceId: own.id, containerId: '', refId: 'r' } as const;
    await session.focusOn(routine, 'Stretch');
    await pass(5);
    lock(true);
    await pass(20);
    expect(session.state.closing).toHaveLength(1);
    expect(session.closingFailed).toBe(true);
    return { ...made, lock };
  }

  it('keeps no later focus elsewhere from being logged, and gets its own end once open', async () => {
    const { go, session, spans, offered, lock } = await lockedOut();
    session.skip();
    await pass(10);
    await go();
    expect(session.state.entry).not.toBeNull();
    await pass(25);
    // The one elsewhere has its end; the one that is locked is still owed its own.
    expect(session.state.closing).toMatchObject([{ target: { kind: 'routine' } }]);
    expect((await spans()).map((span) => span.map(Math.round))).toEqual([[35, 60]]);

    // The log ended it as the later timer was set going, ten minutes after its focus.
    lock(false);
    expect((await spans())[0]?.map(Math.round)).toEqual([0, 35]);
    await session.closeEntries();
    expect(session.state.closing).toEqual([]);
    expect(session.closingFailed).toBe(false);
    expect((await spans()).map((span) => span.map(Math.round))).toEqual([
      [0, 25],
      [35, 60],
    ]);
    expect(offered()).toEqual([]);
  });

  it('stays as the reader set it, up to when another began', async () => {
    const { go, session, backend, entries, spans, lock } = await lockedOut();
    session.skip();
    await pass(10);
    await go();
    await pass(25);
    lock(false);
    const first = (await entries()).find((entry) => entry.note === 'Stretch');
    await backend.time.patchTimeEntry(first?.id ?? '', { endedAt: first?.endedAt ?? 0 });
    await session.closeEntries();
    expect((await spans())[0]?.map(Math.round)).toEqual([0, 35]);
  });
});

describe('the clock of the log', () => {
  it('ends an entry with the focus and not later, however late its start was answered', async () => {
    const { go, backend, spans, offered } = await focused();
    const starting = backend.time.startTimeEntry.bind(backend.time);
    const slow = gate();
    vi.spyOn(backend.time, 'startTimeEntry').mockImplementationOnce(async (request) => {
      await slow.held;
      return starting(request);
    });
    const going = go();
    await pass(2);
    slow.go();
    await going;
    await pass(23);
    expect((await spans()).map((span) => span.map(Math.round))).toEqual([[2, 25]]);
    expect(offered().map((span) => span.map(Math.round))).toEqual([[0, 2]]);
  });

  it.each([
    ['fast', 10],
    ['slow', -10],
  ])('is kept to by a browser whose own is %s', async (_, minutes) => {
    const { go, world, tracker, backend, target, logged, offered } = await focused();
    vi.setSystemTime(NOON_IN_SEOUL + 60 * MINUTE);
    world.useClock(() => Date.now() - minutes * MINUTE);
    await go();
    await pass(25);
    expect((await logged()).map(Math.round)).toEqual([25]);
    expect(offered()).toEqual([]);

    // The same for a timer the focus takes over, which had run for 20 minutes.
    const { workspaceId, containerId, refId: blockId } = target;
    await tracker.startTimer({ workspaceId, containerId, blockId, kind: 'work' });
    await pass(20);
    await go();
    const starting = vi.spyOn(backend.time, 'startTimeEntry');
    await pass(25);
    expect(starting).not.toHaveBeenCalled();
    expect((await logged()).map(Math.round).toSorted((a, b) => a - b)).toEqual([25, 45]);
  });
});

describe('a focus put in the log', () => {
  async function overIn(two: 'one tab' | 'two tabs') {
    const made = await focused({ tracks: false });
    const { session, go, workspace } = made;
    await go();
    const other = two === 'one tab' ? session : new FocusSession(workspace, workspace.me?.id ?? '');
    if (other !== session) stops.push(other.attach());
    await pass(25);
    const [record] = session.state.records;
    if (!record) throw new Error('nothing was offered to the time log');
    return { ...made, other, record };
  }

  it.each(['one tab', 'two tabs'] as const)('is there once, saved twice from %s', async (two) => {
    const { backend, session, other, record, spans } = await overIn(two);
    // Each tab saw it end by itself, and offers the same.
    expect(other.state.records).toEqual([record]);
    const creating = backend.time.createTimeEntry.bind(backend.time);
    const slow = gate();
    const create = vi.spyOn(backend.time, 'createTimeEntry').mockImplementation(async (request) => {
      await slow.held;
      return creating(request);
    });
    const saving = session.save(record);
    expect(await other.save(record)).toBe('elsewhere');
    slow.go();
    expect(await saving).toBe('saved');
    // The other has not heard of it, and is pressed again.
    expect(await other.save(record)).toBe('saved');
    expect(create).toHaveBeenCalledOnce();
    expect(await spans()).toEqual([[0, 25]]);
    expect(other.state.records).toEqual([]);
  });

  it('is there once, though the answer to the first try was lost', async () => {
    const { backend, session, record, spans } = await overIn('one tab');
    const creating = backend.time.createTimeEntry.bind(backend.time);
    vi.spyOn(backend.time, 'createTimeEntry').mockImplementationOnce(async (request) => {
      await creating(request);
      throw new BackendError(0);
    });
    await expect(session.save(record)).rejects.toThrow();
    expect(session.state.records).toMatchObject([{ id: record.id, saving: null }]);
    expect(await session.save(record)).toBe('saved');
    expect(await spans()).toEqual([[0, 25]]);
    expect(session.state.records).toEqual([]);
  });

  it('may be saved by this tab where the one that began to is gone', async () => {
    const { backend, session, other, record, spans } = await overIn('two tabs');
    vi.spyOn(backend.time, 'createTimeEntry').mockReturnValueOnce(new Promise(() => undefined));
    void other.save(record);
    await settle();
    expect(await session.save(record)).toBe('elsewhere');
    await pass(1);
    expect(await session.save(record)).toBe('saved');
    expect(await spans()).toEqual([[0, 25]]);
  });
});
