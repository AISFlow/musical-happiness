/**
 * The reader's focus timer, one for the app: set going from the hub of today
 * and kept going by `TimeHost` on every other page, in every tab and over a
 * page loaded again (`pomodoro-timer.ts` holds when it was set going, and this
 * browser keeps that).
 *
 * It is tied to the time log through the one tracker the app has
 * (`time.svelte.ts`, asked in `focus-log.ts`). A focus that is logged as it
 * goes starts the tracker's timer, or takes over one that runs for the same
 * thing already, so that there are never two. The entry is ended where the
 * focus was, not at the moment somebody looked: a focus that ran out while no
 * page was open is no longer for that. An end that could not be sent is kept
 * and tried again; until it is, a focus runs without an entry and is offered
 * to the log once over, as that entry would be the one to end.
 *
 * Titles are held for the visit alone; the browser keeps identifiers.
 */
import { untrack } from 'svelte';
import { on } from 'svelte/events';
import { SvelteMap } from 'svelte/reactivity';

import { readStoredJson, writeStored } from '$lib/device-storage.ts';
import type { DisplayContext } from '$lib/logic/format.ts';
import { blockOf } from '$lib/logic/pomodoro-log.ts';
import { readFocus } from '$lib/logic/pomodoro-stored.ts';
import {
  aimAt,
  FIRST_FOCUS,
  focusOn,
  isSavedElsewhere,
  milestonePassed,
  pause,
  remainingOf,
  reset,
  settled,
  skip,
  start,
  withClosed,
  withEntry,
  withLengths,
  withoutRecord,
  withSaving,
  withTracks,
  type ClosingEntry,
  type FocusLengths,
  type FocusPhase,
  type FocusRecord,
  type FocusState,
} from '$lib/logic/pomodoro-timer.ts';
import type { FocusTarget } from '$lib/logic/today-plan-items.ts';
import { createId } from '$lib/logic/wire.ts';
import { isOwnSpace } from '$lib/state/backend.ts';
import { isBackendError } from '$lib/state/problems.ts';
import { timeTracker, type TimeTracker } from '$lib/state/time.svelte.ts';
import type { TimeTracking } from '$lib/state/time-types.ts';
import { isOpen } from '$lib/state/workspace-entry.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { endEntry, logRecord, runEntry } from './focus-log.ts';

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
  /** This page, among the tabs that have the same timer. */
  readonly #tab = createId('none');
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
  /** The records this page is putting in the time log. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing on the screen reads it
  readonly #saving = new Set<string>();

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
      // It was said there, which is no news to the page they go on to.
      if (this.#inView === 0) this.hearNews();
      detach();
    };
  }

  aim(target: FocusTarget | null, title = ''): void {
    this.#name(target, title);
    const now = this.#look();
    this.#set(aimAt(this.state, target, now));
  }

  /** Sets a focus on `target` going, leaving whatever was under way. */
  async focusOn(target: FocusTarget, title: string): Promise<void> {
    this.#name(target, title);
    const now = this.#look();
    await this.#go(focusOn(this.state, target, now));
  }

  async start(): Promise<void> {
    const now = this.#look();
    await this.#go(start(this.state, now));
  }

  pause(): void {
    const now = this.#look();
    this.#set(pause(this.state, now));
  }

  reset(): void {
    const now = this.#look();
    this.#set(reset(this.state, now));
  }

  /**
   * Pauses what is under way and ends its entry, for a reader about to sign out: the browser then
   * forgets what would have ended it. The timer is the one it keeps, which a page that has shown
   * none yet has not read. Paused, it goes on from there if they could not be signed out.
   */
  async endForSignOut(): Promise<void> {
    this.#read();
    this.pause();
    await this.closeEntries();
  }

  skip(): void {
    const { runningSince } = this.state;
    const now = this.#look();
    // The stretch it was pressed on may just have ended: the next one is not to be skipped too.
    if (this.state.runningSince === runningSince) this.#set(skip(this.state, now));
  }

  choose(lengths: FocusLengths): void {
    this.#set(withLengths(this.state, lengths));
  }

  track(tracks: boolean): void {
    this.#set(withTracks(this.state, tracks));
  }

  /**
   * Puts a record in the time log, once however many tabs offer it: `elsewhere` where another
   * is doing so. Throws what refused it; the record then stays.
   */
  async save({ id }: FocusRecord): Promise<'saved' | 'elsewhere'> {
    const { tracker } = this;
    const api = this.#workspace.backend.time;
    if (!tracker || !api) throw new Error('there is no time log');
    if (this.#saving.has(id)) return 'elsewhere';
    // What another tab did with it a moment ago may not have been heard of here yet.
    if (this.kept) this.#take(readFocus(readStoredJson(this.#key)));
    const record = this.state.records.find((one) => one.id === id);
    if (!record) return 'saved';
    const now = Date.now();
    if (isSavedElsewhere(record, this.#tab, now)) return 'elsewhere';
    this.#saving.add(id);
    this.#set(withSaving(this.state, id, { by: this.#tab, at: now }));
    try {
      await logRecord(tracker, api, record, this.titleOf(record.target));
      this.#set(withoutRecord(this.state, id));
      return 'saved';
    } catch (error) {
      this.#set(withSaving(this.state, id, null));
      throw error;
    } finally {
      this.#saving.delete(id);
    }
  }

  dismiss(record: FocusRecord): void {
    this.#set(withoutRecord(this.state, record.id));
  }

  hearNews(): void {
    this.news = undefined;
  }

  /**
   * Ends the entries of the time log that focuses left, one after another. One in a space that
   * is locked waits for it to be opened, and keeps none of the others waiting.
   */
  async closeEntries(): Promise<void> {
    const api = this.#workspace.backend.time;
    if (!api || this.state.closing.length === 0) return;
    this.#closing ??= this.#closeAll(api).finally(() => {
      this.#closing = undefined;
    });
    await this.#closing;
  }

  async #closeAll(api: TimeTracking): Promise<void> {
    const { tracker } = this;
    if (!tracker) return;
    try {
      for (let next = this.#toClose(); next; next = this.#toClose()) {
        this.#set(withClosed(this.state, next, await endEntry(tracker, api, next)));
      }
      this.closingFailed = this.state.closing.length > 0;
    } catch {
      // Said on the screen, and tried again as the page is looked at or comes online.
      this.closingFailed = true;
    }
  }

  /** The first entry to end whose space is open. */
  #toClose(): ClosingEntry | undefined {
    return this.state.closing.find(({ target }) => !this.#isHidden(target?.workspaceId ?? null));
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
    this.kept = writeStored(this.#key, JSON.stringify(next));
    if (next.closing.length > 0) void this.closeEntries();
  }

  /** Shows `next` and ticks while it runs. */
  #take(next: FocusState): void {
    this.state = next;
    // Moved on from, here or in another tab: that it was over is no news any more.
    if (next.ended === null && this.news?.kind === 'ended') this.news = undefined;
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
    // What was logged before ends first: run on with this focus, or stopped by it, it would
    // end at the wrong time. One in a locked space is put right once that is open (`endEntry`).
    await this.closeEntries();
    const isOn = (): boolean => this.state.runningSince === focus.runningSince;
    if (!isOn() || this.#toClose()) return;
    try {
      const entry = await runEntry(tracker, focus.target, this.titleOf(focus.target));
      if (!entry) return;
      const { id, aheadMs, isNew } = entry;
      if (isOn()) this.#set(withEntry(this.state, { id, aheadMs }));
      // Paused or left before the timer had started: that entry is of nothing.
      else if (isNew) await tracker.deleteEntry(id);
    } catch (error) {
      // The tracker says itself that a session is over, or a space locked.
      if (!isBackendError(error) || error.status !== 401) this.#workspace.report('save', error);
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
