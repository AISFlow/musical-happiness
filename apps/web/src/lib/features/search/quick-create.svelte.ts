/**
 * One thing being made in the palette: the container it goes in, what is typed
 * of it, and making it through the backend's own calls. What is typed stays
 * until it is made: a refusal is said beside it, to try again, and going back to
 * the commands and in again finds it as it was.
 *
 * The container a page may have open hears of what is made as it hears of
 * anyone's (its watch); nothing is written into its store from here.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  cardValues,
  draftProblem,
  EMPTY_DRAFT,
  expenseDay,
  expenseOf,
  noteLines,
  type CreateDraft,
  type CreateKind,
  type DraftProblem,
} from '$lib/logic/command-palette-create.ts';
import { dateOfInstant } from '$lib/logic/dates.ts';
import { duePropertyOf } from '$lib/logic/recurrence.ts';
import type { Container } from '$lib/logic/wire.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import { problemLine } from '$lib/state/problem-line.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import type { Made } from './palette-host.ts';
import type { Access, WriteAccess } from './write-access.svelte.ts';

const PROBLEMS: Record<DraftProblem, () => string> = {
  title: m.command_problem_title,
  entry: m.command_problem_entry,
  note: m.command_problem_note,
  date: m.command_problem_date,
  amount: m.command_problem_amount,
  currency: m.command_problem_currency,
};

/** What was typed as a body: a paragraph a line, the empty ones left out. */
function bodyOf(note: string): DocNode | undefined {
  const content = noteLines(note).map((text): DocNode => ({
    type: 'paragraph',
    content: [{ type: 'text', text }],
  }));
  return content.length > 0 ? { type: 'doc', content } : undefined;
}

/** Makes it in `target`, sent as soon as it is called; what was made and where. */
type Write = (target: Container, draft: CreateDraft) => Promise<Made>;

/**
 * The call that makes a kind, once those of the kind are fetched: a journal's
 * and a trip's come with their own code, and the workspace may be left while
 * they do, which who asks looks at before calling it.
 */
async function writeOf({ backend }: Workspace, kind: CreateKind): Promise<Write> {
  if (kind === 'card') {
    return async (target, draft) => {
      const properties = cardValues(target, draft);
      const { id } = await backend.createCard(target.id, { title: draft.title.trim(), properties });
      return { kind, id, containerId: target.id };
    };
  }
  if (kind === 'page') {
    const { wiki } = backend;
    if (!wiki) throw new Error('a wiki without the calls of one');
    return async (target, draft) => {
      const { id } = await wiki.createPage(target.id, { title: draft.title.trim() });
      return { kind, id, containerId: target.id };
    };
  }
  if (kind === 'journal_entry') {
    const journals = await backend.journals?.();
    if (!journals) throw new Error('a journal without the calls of one');
    return async (target, { title, note }) => {
      const entry = { title: title.trim(), body: bodyOf(note) };
      const { id } = await journals.createEntry(target.id, entry);
      return { kind, id, containerId: target.id };
    };
  }
  const trips = await backend.trips?.();
  if (!trips) throw new Error('a trip without the calls of one');
  return async (target, draft) => {
    const expense = expenseOf(draft);
    if (!expense) throw new Error('a draft that was not checked');
    await trips.add(target.workspaceId, target.id, 'expenses', expense);
    return { kind: 'trip', id: target.id, containerId: target.id };
  };
}

/** What a trip says an expense of it starts with. */
type Defaults = Pick<CreateDraft, 'currency' | 'date'>;
const NO_DEFAULTS: Defaults = { currency: '', date: '' };
const NOT_TYPED = { currency: false, date: false };

export class QuickCreate {
  readonly kind: CreateKind;
  targetId = $state('');
  draft = $state<CreateDraft>({ ...EMPTY_DRAFT });
  busy = $state(false);
  #said = $state<string | undefined>(undefined);
  /** What was made last, and its title: said, with the way to it. */
  made = $state.raw<{ made: Made; title: string; place: Container } | undefined>(undefined);

  /** Where it can go, the one shown first, each as the workspace has it now. */
  readonly targets = $derived.by(() => this.#places());
  readonly target = $derived.by(() => this.targets.find((one) => one.id === this.targetId));
  /** Said beside the fields: what is missing, or why it was not made. */
  readonly problem = $derived.by(() => (this.target ? this.#said : m.command_problem_gone()));
  /** A card is due only on a board that has a date to say it by. */
  readonly hasDue = $derived(this.target !== undefined && duePropertyOf(this.target) !== undefined);

  readonly #places: () => readonly Container[];
  readonly #workspace: Workspace;
  readonly #access: WriteAccess;
  /** Whether the palette this is in is over: closed, or its workspace left or locked. */
  readonly #over: () => boolean;
  /** What the trip chosen says an expense starts with; nothing until it has. */
  #defaults = NO_DEFAULTS;
  /** Which of the two the reader typed: theirs, whatever trip is chosen. */
  #typed = NOT_TYPED;
  /** The reading of a trip's settings that counts: the last one asked for. */
  #filling = 0;

  constructor(options: {
    kind: CreateKind;
    targets: () => readonly Container[];
    first: Container;
    workspace: Workspace;
    access: WriteAccess;
    over: () => boolean;
  }) {
    this.kind = options.kind;
    this.#places = options.targets;
    this.#workspace = options.workspace;
    this.#access = options.access;
    this.#over = options.over;
    this.choose(options.first.id);
  }

  /** Puts it in another container; one the reader may only read is said at once. */
  choose(id: string): void {
    this.targetId = id;
    this.#said = undefined;
    const target = this.target;
    if (!target) return;
    void this.#accessTo(target);
    if (this.kind === 'expense') void this.#fill(target);
  }

  /** The currency or the day of an expense, as the reader types it. */
  type(field: keyof Defaults, value: string): void {
    this.draft[field] = value;
    this.#typed = { ...this.#typed, [field]: true };
  }

  /** What the reader may do there, a place only read said beside the fields. */
  async #accessTo(target: Container): Promise<Access | undefined> {
    // dropped: unanswered, the write itself is refused where the reader may not, and says so
    const access = await this.#access.of(target).catch(() => undefined);
    if (access === 'read' && this.targetId === target.id) {
      this.#said = m.command_problem_read_only();
    }
    return access;
  }

  /**
   * The trip's own currency, and the day an expense of it starts on. Until it
   * has answered there are none: those of the trip chosen before would be
   * written to this one, a sum of yen in dollars.
   */
  async #fill(trip: Container): Promise<void> {
    const turn = (this.#filling += 1);
    // Emptied by the reader, a field is this trip's to fill.
    const { currency, date } = this.draft;
    this.#typed = {
      currency: this.#typed.currency && currency !== '',
      date: this.#typed.date && date !== '',
    };
    this.#start(NO_DEFAULTS);
    const { backend, regional } = this.#workspace;
    const today = dateOfInstant(Date.now(), regional.timeZone);
    const settings = await backend
      .trips?.()
      .then((trips) => trips.snapshot(trip.workspaceId, trip.id))
      .then((snapshot) => snapshot.settings)
      // dropped: the fields only start empty, to be typed in all the same
      .catch(() => undefined);
    if (this.#over() || turn !== this.#filling) return;
    const missing = draftProblem(this.kind, this.draft);
    this.#start({
      currency: settings?.defaultTripCurrency ?? '',
      date: settings ? expenseDay(settings, today) : today,
    });
    // Said to be missing by a try that came before it: it is here now.
    const filled = missing !== draftProblem(this.kind, this.draft);
    if (missing && filled && this.#said === PROBLEMS[missing]()) this.#said = undefined;
  }

  /** Starts the fields the reader has not typed in with what the trip says. */
  #start(defaults: Defaults): void {
    this.#defaults = defaults;
    if (!this.#typed.currency) this.draft.currency = defaults.currency;
    if (!this.#typed.date) this.draft.date = defaults.date;
  }

  /** Whether the workspace it is for was left or locked: nothing more is written to it. */
  #left(target: Container): boolean {
    const { entered, info } = this.#workspace;
    return entered !== 'ready' || info?.id !== target.workspaceId;
  }

  /**
   * Makes it, once at a time; what was made, unless it was not or the palette
   * is over. Asked for, it is made though the palette is closed meanwhile.
   */
  async submit(): Promise<Made | undefined> {
    const target = this.target;
    if (this.busy || !target) return undefined;
    const wrong = draftProblem(this.kind, this.draft);
    this.#said = wrong && PROBLEMS[wrong]();
    if (wrong) return undefined;
    const draft = { ...this.draft };
    this.busy = true;
    try {
      const write = await writeOf(this.#workspace, this.kind);
      const access = await this.#accessTo(target);
      if (access === 'read' || this.#left(target)) return undefined;
      if (access === 'join') {
        await this.#workspace.backend.joinContainer(target.id);
        if (this.#left(target)) return undefined;
      }
      // The place as it is by now: a card has the properties its board has.
      const now = this.targets.find((one) => one.id === target.id) ?? target;
      const made = await write(now, draft);
      if (this.#over()) return undefined;
      this.made = { made, title: draft.title.trim() || draft.note.trim(), place: target };
      this.draft = { ...EMPTY_DRAFT, ...this.#defaults };
      this.#typed = NOT_TYPED;
      return made;
    } catch (error) {
      this.#refused(error, target);
      return undefined;
    } finally {
      this.busy = false;
    }
  }

  /** Said in the form while it is there; else as any write refused, in the workspace it was for. */
  #refused(error: unknown, target: Container): void {
    if (this.#over()) {
      if (!this.#left(target)) this.#workspace.report('save', error);
    } else if (!this.#workspace.ends(error)) {
      this.#said = problemLine(error, () => m.command_failed());
    }
  }

  /** Another of the same, in the same place. */
  again(): void {
    this.made = undefined;
  }
}
