/**
 * The reader's focus timer, one for the app: set going from the hub of today
 * and kept going by `TimeHost` on every other page, in every tab and over a
 * page loaded again (`pomodoro-timer.ts` holds when it was set going, and this
 * browser keeps that).
 *
 * It is tied to the time log through the one tracker the app has
 * (`time.svelte.ts`). A focus that is logged as it goes starts the tracker's
 * timer, or takes over one that runs for the same thing already, so that there
 * are never two. The entry is ended at its focused length, not at the moment
 * somebody looked: a focus that ran out while no page was open is no longer
 * for that. An end that could not be sent is kept and tried again.
 *
 * Titles are held for the visit alone; the browser keeps identifiers.
 */
import { untrack } from 'svelte';
import { on } from 'svelte/events';
import { SvelteMap } from 'svelte/reactivity';

import { readStoredJson, writeStored } from '$lib/device-storage.ts';
import type { DisplayContext } from '$lib/logic/format.ts';
import { blockOf, entryRequestOf, pastEntryOf } from '$lib/logic/pomodoro-log.ts';
import { focusText, readFocus } from '$lib/logic/pomodoro-stored.ts';
import {
  aimAt,
  FIRST_FOCUS,
  focusOn,
  milestonePassed,
  pause,
  remainingOf,
  reset,
  settled,
  skip,
  start,
  withEntry,
  withLengths,
  withoutClosing,
  withoutRecord,
  withTracks,
  type ClosingEntry,
  type FocusLengths,
  type FocusPhase,
  type FocusRecord,
  type FocusState,
} from '$lib/logic/pomodoro-timer.ts';
import type { FocusTarget } from '$lib/logic/today-plan-items.ts';
import { isOwnSpace } from '$lib/state/backend.ts';
import { isBackendError } from '$lib/state/problems.ts';
import { timeTracker, type TimeTracker } from '$lib/state/time.svelte.ts';
import type { TimeTracking } from '$lib/state/time-types.ts';
import { isOpen } from '$lib/state/workspace-entry.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

const PREFIX = 'fvoci:focus:';
const TICK_MS = 1000;
/** A stretch that ended longer ago than this is no news when the page finds out. */
const NEWS_MS = 60_000;

/** What the reader is told of as it happens. */
export type FocusNews =
  | { readonly kind: 'started' | 'ended'; readonly phase: FocusPhase }
  | { readonly kind: 'left'; readonly phase: FocusPhase; readonly minutes: number };

const targetKey = (target: FocusTarget): string => `${target.kind}:${target.refId}`;

export class FocusSession {
  readonly #workspace: Workspace;
  readonly #key: string;
  state = $state.raw<FocusState>(FIRST_FOCUS);
  now = $state(Date.now());
  /** Whether the browser keeps the timer: it is this page's alone otherwise. */
  kept = $state(true);
  news = $state.raw<FocusNews | undefined>(undefined);
  /** An entry of the time log could not be ended yet. */
  closingFailed = $state(false);
  #inView = $state(0);
  readonly #titles = new SvelteMap<string, string>();
  #attached = 0;
  #detach: (() => void) | undefined;
  #tick: ReturnType<typeof setInterval> | undefined;
  #closing: Promise<void> | undefined;

  constructor(workspace: Workspace, userId: string) {
    this.#workspace = workspace;
    this.#key = `${PREFIX}${userId}`;
  }

  get remainingMs(): number {
    return remainingOf(this.state, this.now);
  }

  /** Whether the timer itself is on the screen, which then says its news. */
  get inView(): boolean {
    return this.#inView > 0;
  }

  get tracker(): TimeTracker | undefined {
    return timeTracker(this.#workspace);
  }

  /** How the reader has times shown. */
  get display(): DisplayContext {
    const { locale, regional } = this.#workspace;
    return { locale, timeZone: regional.timeZone, hourCycle: regional.hourCycle };
  }

  /** What `target` is called; empty when it is not known here, or its space is locked. */
  titleOf(target: FocusTarget | null): string {
    if (!target || this.#isHidden(target.workspaceId)) return '';
    const active = this.tracker?.active;
    if (active?.blockId && active.blockId === blockOf(target) && active.targetTitle) {
      return active.targetTitle;
    }
    return this.#titles.get(targetKey(target)) ?? '';
  }

  /**
   * Follows the timer kept in this browser while anything shows or drives it. Called from
   * an effect, it reads and changes the timer without the effect running again for that.
   */
  attach(): () => void {
    this.#attached += 1;
    if (this.#attached === 1) this.#detach = untrack(() => this.#follow());
    return () => {
      this.#attached -= 1;
      if (this.#attached > 0) return;
      this.#detach?.();
      this.#detach = undefined;
    };
  }

  /** Attached, and on the screen. */
  show(): () => void {
    const detach = this.attach();
    untrack(() => {
      this.#inView += 1;
    });
    return () => {
      this.#inView -= 1;
      detach();
    };
  }

  aim(target: FocusTarget | null, title = ''): void {
    this.#name(target, title);
    this.#set(aimAt(this.state, target, this.#look()));
  }

  /** Sets a focus on `target` going, leaving whatever was under way. */
  async focusOn(target: FocusTarget, title: string): Promise<void> {
    this.#name(target, title);
    const now = this.#look();
    await this.#go(focusOn(this.state, target, now));
  }

  async start(): Promise<void> {
    await this.#go(start(this.state, this.#look()));
  }

  pause(): void {
    this.#set(pause(this.state, this.#look()));
  }

  reset(): void {
    this.#set(reset(this.state, this.#look()));
  }

  skip(): void {
    this.#set(skip(this.state, this.#look()));
  }

  choose(lengths: FocusLengths): void {
    this.#set(withLengths(this.state, lengths));
  }

  track(tracks: boolean): void {
    this.#set(withTracks(this.state, tracks));
  }

  /** Puts a record in the time log. Throws what refused it; the record then stays. */
  async save(record: FocusRecord): Promise<void> {
    await this.tracker?.createEntry(pastEntryOf(record, this.titleOf(record.target)));
    this.dismiss(record);
  }

  dismiss(record: FocusRecord): void {
    this.#set(withoutRecord(this.state, record.endedAt));
  }

  hearNews(): void {
    this.news = undefined;
  }

  /** Ends the entries of the time log that focuses left, one after another. */
  async closeEntries(): Promise<void> {
    const api = this.#workspace.backend.time;
    if (!api || this.state.closing.length === 0) return;
    this.#closing ??= this.#closeAll(api);
    await this.#closing;
  }

  async #closeAll(api: TimeTracking): Promise<void> {
    this.closingFailed = false;
    try {
      for (let next = this.state.closing[0]; next; next = this.state.closing[0]) {
        await this.#close(next, api);
        this.#set(withoutClosing(this.state, next.entryId));
      }
    } catch {
      // Said on the screen, and tried again as the page is looked at or comes online.
      this.closingFailed = true;
    } finally {
      this.#closing = undefined;
    }
  }

  async #close({ entryId, ms, workspaceId }: ClosingEntry, api: TimeTracking): Promise<void> {
    const active = await api.getActiveTimeEntry();
    if (!active && this.#isHidden(workspaceId)) throw new Error('its space is locked');
    // Ended or changed for another since, by the reader: that is theirs to say.
    if (active?.id !== entryId) return;
    try {
      await this.tracker?.patchEntry(entryId, { endedAt: active.startedAt + ms });
    } catch (error) {
      if (!isBackendError(error) || error.status !== 404) throw error;
    }
  }

  /** Whether the space is locked: its titles, and its entries, are not to be seen. */
  #isHidden(workspaceId: string | null): boolean {
    const space = this.#workspace.workspaces.find((one) =>
      workspaceId === null ? isOwnSpace(one) : one.id === workspaceId,
    );
    return space !== undefined && !isOpen(space);
  }

  #name(target: FocusTarget | null, title: string): void {
    if (target && title) this.#titles.set(targetKey(target), title);
  }

  /** The time now, with a stretch whose time is up ended first. */
  #look(): number {
    const before = this.remainingMs;
    this.now = Date.now();
    const next = settled(this.state, this.now);
    if (next !== this.state) {
      this.#set(next);
      if (next.ended && this.now - next.ended.at < NEWS_MS) {
        this.news = { kind: 'ended', phase: next.ended.phase };
      }
      return this.now;
    }
    if (this.state.status === 'running') {
      const minutes = milestonePassed(this.state, before, this.remainingMs);
      if (minutes) this.news = { kind: 'left', phase: this.state.phase, minutes };
    }
    return this.now;
  }

  #set(next: FocusState): void {
    if (next === this.state) return;
    this.#take(next);
    this.kept = writeStored(this.#key, focusText(next));
    if (next.closing.length > 0) void this.closeEntries();
  }

  /** Shows `next` and ticks while it runs. */
  #take(next: FocusState): void {
    this.state = next;
    const ticks = next.status === 'running' && this.#attached > 0;
    if (!ticks) {
      clearInterval(this.#tick);
      this.#tick = undefined;
    } else {
      this.#tick ??= setInterval(() => this.#look(), TICK_MS);
    }
  }

  async #go(next: FocusState): Promise<void> {
    if (next === this.state) return;
    this.#set(next);
    this.news = { kind: 'started', phase: next.phase };
    if (next.phase === 'focus' && next.tracks) await this.#log(next);
  }

  /** Has the tracker log the focus that was just set going. */
  async #log(focus: FocusState): Promise<void> {
    const tracker = this.tracker;
    if (!tracker) return;
    // What was logged before ends first, so that starting this does not find it running.
    await this.closeEntries();
    const { active } = tracker;
    const block = blockOf(focus.target);
    if (this.state.runningSince !== focus.runningSince) return;
    if (block && active && tracker.isRunningFor(block)) {
      const leadMs = Math.max(0, (focus.runningSince ?? 0) - active.startedAt);
      this.#set(withEntry(this.state, { id: active.id, leadMs }));
      return;
    }
    // Refused, it has said why; the focus goes on, and is offered to the time log once over.
    const started = await tracker.startTimer(
      entryRequestOf(focus.target, this.titleOf(focus.target)),
    );
    if (!started) return;
    if (this.state.runningSince === focus.runningSince) {
      this.#set(withEntry(this.state, { id: started.entry.id, leadMs: 0 }));
    } else {
      // Paused or left before the timer had started: that entry is of nothing.
      await tracker.deleteEntry(started.entry.id);
    }
  }

  #follow(): () => void {
    this.#read();
    const look = (): void => {
      if (document.visibilityState !== 'visible') return;
      this.#look();
      void this.closeEntries();
    };
    const offs = [
      on(window, 'storage', (event) => {
        if (this.kept && (event.key === null || event.key === this.#key)) this.#read();
      }),
      on(document, 'visibilitychange', look),
      on(window, 'online', look),
    ];
    void this.closeEntries();
    return () => {
      for (const off of offs) off();
      clearInterval(this.#tick);
      this.#tick = undefined;
    };
  }

  /** Takes the timer the browser keeps; where it keeps none of this page's, the page's own stays. */
  #read(): void {
    if (this.kept) this.#take(readFocus(readStoredJson(this.#key)));
    else this.#take(this.state);
    this.now = Date.now();
    this.#look();
  }
}

const sessions = new WeakMap<Workspace, { userId: string; session: FocusSession }>();

/** The focus timer of whoever is signed in to `workspace`; none while nobody is. */
export function focusSession(workspace: Workspace): FocusSession | undefined {
  const userId = workspace.me?.id;
  if (!userId) return undefined;
  const known = sessions.get(workspace);
  if (known?.userId === userId) return known.session;
  const session = new FocusSession(workspace, userId);
  sessions.set(workspace, { userId, session });
  return session;
}
