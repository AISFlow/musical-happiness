/**
 * One trip on the screen: its snapshot (notes, the places they name, travelers,
 * expenses, settlement), what the reader may do with it, who is on it, and every
 * change, each followed by a fresh read so that the computed parts (the places
 * and days of the notes, the settlement) stay the server's. A note's body is not
 * written here: it is edited in its room (`TripNoteStore`).
 *
 * Order: a read is shown only if no write began or ended while it was on the
 * way (`#generation`); one overtaken is read again once the writes settle.
 * Changes heard from others (`tripChanged`, a note written in its room, a resync)
 * and the echo of the reader's own come together into one read (`#soon`).
 */
import type { Container, ContainerMember } from '../logic/wire.ts';

import { accessOf, type MyContainerPermissions } from './authority-types.ts';
import type { Backend } from './backend.ts';
import { BackendError, isBackendError } from './problems.ts';
import type {
  NewTripNote,
  TripDraft,
  TripImport,
  TripListName,
  TripLists,
  TripNote,
  TripNotePatch,
  TripSettings,
  TripSettingsUpdate,
  TripSnapshot,
  Trips,
} from './trip-types.ts';
import type { ActiveTrip } from './workspace-types.ts';

export type TripStatus = 'loading' | 'ready' | 'missing' | 'failed';

/**
 * How the settlement stands to the expenses shown with it: worked out from them
 * (`current`); behind a change of the reader's, until the trip is read again
 * (`updating`); or left behind, as that read failed (`unread`).
 */
export type SettlementState = 'current' | 'updating' | 'unread';

/** Loads the trips' calls of `backend`, or refuses where it has none. */
export async function tripsOf(backend: Backend): Promise<Trips> {
  if (!backend.trips) throw new BackendError(404, { detail: 'no trips here' });
  return backend.trips();
}

/** Makes a trip in the workspace; the caller shows it in the sidebar and opens it. */
export async function createTrip(
  backend: Backend,
  workspaceId: string,
  draft: TripDraft,
): Promise<Container> {
  return (await tripsOf(backend)).createTrip(workspaceId, draft);
}

/** A trip on the page; the shell knows it as `ActiveTrip` (`Workspace.activateContainer`). */
export class TripStore implements ActiveTrip {
  readonly kind = 'trip' as const;
  readonly workspaceId: string;
  readonly tripId: string;
  readonly #backend: Backend;
  snapshot = $state.raw<TripSnapshot | undefined>(undefined);
  status = $state<TripStatus>('loading');
  permissions = $state.raw<MyContainerPermissions | undefined>(undefined);
  /** The last refusal of a change, for the screen to say; cleared by the next change. */
  problem = $state.raw<unknown>(undefined);
  /** Writes on the way. */
  pending = $state(0);
  settlementState = $state<SettlementState>('current');
  /** Who is on the trip, for the notes' mentions. */
  members = $state.raw<ContainerMember[]>([]);
  /** The note on the screen (`TripNoteStore`), which may be a copy though the trip is not. */
  openNoteId = $state<string | undefined>(undefined);
  /** Bumped when a workbook was written over the trip: its notes' rooms are made anew. */
  replaced = $state(0);
  readonly canEdit = $derived(this.permissions?.canEdit ?? false);
  readonly canShare = $derived(this.permissions?.canShare ?? false);
  readonly canDelete = $derived(this.permissions?.canDelete ?? false);
  /**
   * Never, here: a trip is joined by being added to it, and its screen has no
   * way to join. What the reader may do (`permissions`) does not tell one who
   * reads an open trip without being on it from a member who only reads it.
   */
  readonly joinable = false;

  #trips: Promise<Trips> | undefined;
  #loaded: Trips | undefined;
  #generation = 0;
  #reading: AbortController | undefined;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #stop: (() => void) | undefined;
  #closed = false;
  /** Deleted, as heard: no later read shows it again. */
  #gone = false;
  /** The trip as last read, with the writes the server has taken since. */
  #confirmed: TripSnapshot | undefined;
  /** Whether that is a copy kept on this browser, which may lack what was saved since. */
  #copied = false;
  /** Changes shown before the server has taken them, in the order they were made. */
  readonly #shown: ((snapshot: TripSnapshot) => TripSnapshot)[] = [];
  /** Reads of the permissions asked; an answer to an older one than the last is dropped. */
  #askedPermissions = 0;
  #askedMembers = 0;
  /** The last save of a rate on its way: the next waits for it (`setRate`). */
  #rates: Promise<unknown> = Promise.resolve();
  /** Told of each read, for the open note to read itself again when it changed. */
  #onNotes: ((notes: readonly TripNote[]) => void) | undefined;

  constructor(backend: Backend, workspaceId: string, tripId: string) {
    this.#backend = backend;
    this.workspaceId = workspaceId;
    this.tripId = tripId;
  }

  #api(): Promise<Trips> {
    // A chunk that failed to load is asked for again by the next call (Try again).
    return (this.#trips ??= tripsOf(this.#backend).then(
      (trips) => (this.#loaded = trips),
      (error: unknown) => {
        this.#trips = undefined;
        throw error;
      },
    ));
  }

  /** The trips' calls once loaded (after the first read): what needs them at once. */
  get loaded(): Trips | undefined {
    return this.#loaded;
  }

  /** Starts: the first read, the permissions, and listening to changes. */
  open(): void {
    this.#stop = this.#backend.watchContainer(this.tripId, (change) => {
      if (
        change.kind === 'trip' ||
        change.kind === 'resync' ||
        change.kind === 'container' ||
        // A note is a page of the trip: its room's writes come as the page, without the
        // places and days read from its body.
        change.kind === 'pages' ||
        change.kind === 'blocks' ||
        change.kind === 'blocksDeleted'
      ) {
        this.#soon();
        // The trip's sharing may have changed with it: who may edit is asked again.
        if (change.kind === 'resync' || change.kind === 'container') this.#readPermissions();
      } else if (change.kind === 'members' || change.kind === 'workspaceRole') {
        // A role given or taken, on the trip or in its workspace: who may edit is asked again.
        this.#readPermissions();
        this.#readMembers();
      } else if (change.kind === 'containerDeleted' && change.containerId === this.tripId) {
        // Gone: a read already on its way is not to bring it back.
        this.#gone = true;
        this.#generation += 1;
        this.#reading?.abort();
        clearTimeout(this.#timer);
        this.#markMissing();
      }
    });
    void this.load();
    this.#readMembers();
  }

  #readMembers(): void {
    this.#askedMembers += 1;
    const asked = this.#askedMembers;
    void this.#backend.members(this.tripId).then(
      (members) => {
        if (!this.#closed && asked === this.#askedMembers) this.members = members;
      },
      () => undefined,
    );
  }

  /** Tells `listen` the notes of each read; one listener, the open note's. */
  listenNotes(listen: ((notes: readonly TripNote[]) => void) | undefined): void {
    this.#onNotes = listen;
  }

  /**
   * Not there: deleted, or no longer to be read. Nothing of it is kept to be shown (the
   * bar's title, icon and star, the page's name), nor who may delete it, and an answer
   * about that already on its way is dropped.
   */
  #markMissing(): void {
    this.#askedPermissions += 1;
    this.snapshot = undefined;
    this.#confirmed = undefined;
    this.#copied = false;
    this.permissions = undefined;
    this.status = 'missing';
  }

  #readPermissions(): void {
    this.#askedPermissions += 1;
    const asked = this.#askedPermissions;
    void this.#backend.myPermissions(this.tripId).then(
      (permissions) => {
        if (!this.#closed && asked === this.#askedPermissions) this.permissions = permissions;
      },
      () => undefined,
    );
  }

  /** The trip as last read; none before the first read. */
  get trip(): Container | undefined {
    return this.snapshot?.container;
  }

  /** Stops; again, as when the workspace closes it before its page does, changes nothing. */
  close(): void {
    this.#closed = true;
    this.#stop?.();
    this.#stop = undefined;
    this.#reading?.abort();
    clearTimeout(this.#timer);
  }

  get closed(): boolean {
    return this.#closed;
  }

  #soon(): void {
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => {
      if (this.pending === 0) void this.load();
    }, 120);
  }

  /** Reads the trip; a read overtaken by a write is dropped and asked again. */
  async load(): Promise<void> {
    if (this.#closed || this.#gone) return;
    this.#reading?.abort();
    const reading = new AbortController();
    this.#reading = reading;
    if (this.settlementState === 'unread') this.settlementState = 'updating';
    const generation = this.#generation;
    const permSeq = this.#askedPermissions;
    try {
      const api = await this.#api();
      const held = this.snapshot !== undefined;
      const read = await api.snapshot(this.workspaceId, this.tripId, reading.signal, held);
      const copied = this.#backend.offline?.copies.has(this.tripId) ?? false;
      // Closing gives the reading up, too.
      if (reading.signal.aborted) return;
      if (generation !== this.#generation) {
        if (this.pending === 0) this.#soon();
        return;
      }
      this.#confirmed = read;
      this.#copied = copied;
      this.snapshot = read;
      // With a write still on its way, the read after that one tells.
      if (this.pending === 0) this.settlementState = 'current';
      if (permSeq === this.#askedPermissions) this.permissions = accessOf(read);
      this.status = 'ready';
      this.#onNotes?.(read.notes);
    } catch (error) {
      if (reading.signal.aborted) return;
      if (isBackendError(error) && (error.status === 404 || error.status === 403)) {
        this.#markMissing();
      } else if (!this.snapshot) {
        this.status = 'failed';
      } else if (this.pending === 0 && this.settlementState === 'updating') {
        this.settlementState = 'unread';
      }
    }
  }

  /** A write of what the settlement is worked out from: it is behind until the read after it. */
  #writeMoney<T>(
    run: (api: Trips) => Promise<T>,
    local?: (snapshot: TripSnapshot) => TripSnapshot,
  ): Promise<T> {
    this.settlementState = 'updating';
    return this.#write(run, local);
  }

  /** Runs a write, then reads the trip again; a refusal is kept in `problem` and thrown. */
  async #write<T>(
    run: (api: Trips) => Promise<T>,
    local?: (snapshot: TripSnapshot) => TripSnapshot,
  ): Promise<T> {
    this.#generation += 1;
    this.pending += 1;
    this.problem = undefined;
    if (local && this.snapshot) {
      this.#shown.push(local);
      this.snapshot = local(this.snapshot);
    }
    try {
      const done = await run(await this.#api());
      if (local && this.#unshow(local) && this.#confirmed) {
        this.#confirmed = local(this.#confirmed);
      }
      return done;
    } catch (error) {
      this.problem = error;
      // Refused: the change leaves what is shown now, not only once a read succeeds; the
      // changes still on their way stay shown over what the server has taken.
      if (local && this.#unshow(local) && this.#confirmed) {
        this.snapshot = this.#shown.reduce((shown, change) => change(shown), this.#confirmed);
      }
      throw error;
    } finally {
      this.#generation += 1;
      this.pending -= 1;
      if (this.pending === 0) void this.load();
    }
  }

  /** Takes a change off the list of those shown; whether it was there. */
  #unshow(change: (snapshot: TripSnapshot) => TripSnapshot): boolean {
    const at = this.#shown.indexOf(change);
    if (at >= 0) this.#shown.splice(at, 1);
    return at >= 0;
  }

  add<L extends TripListName>(list: L, draft: TripLists[L]['draft']): Promise<TripLists[L]['row']> {
    return this.#writeMoney((api) => api.add(this.workspaceId, this.tripId, list, draft));
  }

  patch<L extends TripListName>(
    list: L,
    id: string,
    patch: TripLists[L]['patch'],
  ): Promise<TripLists[L]['row']> {
    const change = (snapshot: TripSnapshot): TripSnapshot =>
      withRow(snapshot, list, id, (row) => ({ ...row, ...defined(patch) }));
    return this.#writeMoney(
      (api) => api.patch(this.workspaceId, this.tripId, list, id, patch),
      change,
    );
  }

  remove(list: TripListName, id: string): Promise<void> {
    const change = (snapshot: TripSnapshot): TripSnapshot =>
      withRow(snapshot, list, id, () => undefined);
    return this.#writeMoney((api) => api.remove(this.workspaceId, this.tripId, list, id), change);
  }

  /** Adds a note where `draft.after` says (last when it says nothing). */
  async addNote(draft: NewTripNote): Promise<TripNote> {
    const made = await this.#write((api) => api.addNote(this.workspaceId, this.tripId, draft));
    if (
      !this.#closed &&
      this.snapshot &&
      !this.snapshot.notes.some((note) => note.id === made.id)
    ) {
      this.snapshot = {
        ...this.snapshot,
        notes: insertNote(this.snapshot.notes, made, draft.after),
      };
      if (this.#confirmed && !this.#confirmed.notes.some((note) => note.id === made.id)) {
        this.#confirmed = {
          ...this.#confirmed,
          notes: insertNote(this.#confirmed.notes, made, draft.after),
        };
      }
    }
    return made;
  }

  /** Changes a note's title, section or day, shown at once; or moves it (`after`). */
  patchNote(noteId: string, patch: TripNotePatch): Promise<TripNote> {
    const { title, sectionKind, dayDate } = patch;
    const change = (snapshot: TripSnapshot): TripSnapshot => ({
      ...snapshot,
      notes: snapshot.notes.map((note) =>
        note.id === noteId
          ? {
              ...note,
              ...(title ? { title } : {}),
              ...(sectionKind ? { sectionKind } : {}),
              ...(dayDate === undefined ? {} : { dayDate }),
            }
          : note,
      ),
    });
    return this.#write(
      (api) => api.patchNote(this.workspaceId, this.tripId, noteId, patch),
      patch.after === undefined ? change : undefined,
    );
  }

  /** Moves a note to the trash; it is gone from the list at once. */
  removeNote(noteId: string): Promise<void> {
    const change = (snapshot: TripSnapshot): TripSnapshot => ({
      ...snapshot,
      notes: snapshot.notes.filter((note) => note.id !== noteId),
    });
    return this.#write((api) => api.removeNote(this.workspaceId, this.tripId, noteId), change);
  }

  /** Writes a workbook over the trip; the open note reads itself anew (`replaced`). */
  async replaceXlsx(file: File): Promise<TripImport> {
    const done = await this.#writeMoney((api) =>
      api.replaceXlsx(this.workspaceId, this.tripId, file),
    );
    this.replaced += 1;
    return done;
  }

  /**
   * Saves settings; the rates of an update as one map, in place of all there are. Worked out
   * over a copy, that map would delete those saved since: it is refused, and the trip read again.
   */
  async putSettings(update: TripSettingsUpdate) {
    if (update.exchangeRates !== undefined && this.#copied) {
      await this.load();
      throw new BackendError(0, { detail: 'the rates saved since are not known' });
    }
    return this.#writeMoney(
      (api) => api.putSettings(this.workspaceId, this.tripId, update),
      (snapshot) => ({ ...snapshot, settings: settingsAfter(snapshot.settings, update) }),
    );
  }

  /**
   * Saves the rate of one currency to the home one. Rates are saved as one map,
   * so each save waits for the one before it and is made over the rates as they
   * are then: two saves never undo each other's currency. Those of a copy are
   * read again first (`putSettings` refuses them).
   */
  setRate(currency: string, rate: number): Promise<void> {
    const saving = this.#rates
      // dropped: a rate save that failed was told to its own caller; this one goes on
      .catch(() => undefined)
      .then(async () => {
        if (this.#copied) await this.load();
        const rates = this.snapshot?.settings.exchangeRates ?? {};
        await this.putSettings({ exchangeRates: { ...rates, [currency]: rate } });
      });
    this.#rates = saving;
    return saving;
  }

  /** The trips' calls, for what reads without changing (geo, exports). */
  api(): Promise<Trips> {
    return this.#api();
  }
}

/** Inserts `made` into `notes` right after `after` (or first if `""`, else last). */
function insertNote(
  notes: readonly TripNote[],
  made: TripNote,
  after: string | null | undefined,
): TripNote[] {
  if (after === '') return [made, ...notes];
  if (after) {
    const at = notes.findIndex((note) => note.id === after);
    if (at >= 0) return [...notes.slice(0, at + 1), made, ...notes.slice(at + 1)];
  }
  return [...notes, made];
}

/** The settings once `update` is saved: clearable fields (`startDate`, `endDate`, `budgetHomeMinor`) clear on `null`/`""`. */
function settingsAfter(settings: TripSettings, update: TripSettingsUpdate): TripSettings {
  const next: Record<string, unknown> = { ...settings };
  for (const [key, value] of Object.entries(update)) {
    if (value === undefined) continue;
    if (value === null) {
      if (key === 'startDate' || key === 'endDate' || key === 'budgetHomeMinor') {
        next[key] = null;
      }
      continue;
    }
    if ((key === 'startDate' || key === 'endDate') && value === '') {
      next[key] = null;
      continue;
    }
    next[key] = value;
  }
  return next as unknown as TripSettings;
}

/** The fields of a patch that it sets (absent ones and `null`s of fields kept are left out). */
function defined<T extends object>(patch: T): Partial<T> {
  return Object.fromEntries(Object.entries(patch).filter(([, v]) => v !== undefined)) as Partial<T>;
}

const SNAPSHOT_LISTS = {
  travelers: 'travelers',
  expenses: 'expenses',
} as const satisfies Record<TripListName, keyof TripSnapshot>;

/** The snapshot with the row `id` of `list` changed (or gone, for `undefined`). */
function withRow<L extends TripListName>(
  snapshot: TripSnapshot,
  list: L,
  id: string,
  change: (row: TripLists[L]['row']) => TripLists[L]['row'] | undefined,
): TripSnapshot {
  const key = SNAPSHOT_LISTS[list];
  const rows = snapshot[key] as TripLists[L]['row'][];
  const next = rows.flatMap((row) => (row.id === id ? (change(row) ?? []) : [row]));
  return { ...snapshot, [key]: next };
}
