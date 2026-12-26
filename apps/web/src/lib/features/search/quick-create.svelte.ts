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
  date: m.command_problem_date,
  amount: m.command_problem_amount,
  currency: m.command_problem_currency,
};

/** What was typed as a body: a paragraph a line, the empty ones left out. */
function bodyOf(note: string): DocNode | undefined {
  const lines = note.split(/\r?\n/).filter((line) => line.trim() !== '');
  if (lines.length === 0) return undefined;
  const content = lines.map((text): DocNode => ({
    type: 'paragraph',
    content: [{ type: 'text', text: text.trimEnd() }],
  }));
  return { type: 'doc', content };
}

/** Makes it, and says what was made and where. */
async function make(
  workspace: Workspace,
  kind: CreateKind,
  target: Container,
  draft: CreateDraft,
): Promise<Made> {
  const { backend } = workspace;
  const title = draft.title.trim();
  const containerId = target.id;
  if (kind === 'card') {
    const properties = cardValues(target, draft);
    const { id } = await backend.createCard(containerId, { title, properties });
    return { kind, id, containerId };
  }
  if (kind === 'page') {
    if (!backend.wiki) throw new Error('a wiki without the calls of one');
    const { id } = await backend.wiki.createPage(containerId, { title });
    return { kind, id, containerId };
  }
  if (kind === 'journal_entry') {
    const journals = await backend.journals?.();
    if (!journals) throw new Error('a journal without the calls of one');
    const { id } = await journals.createEntry(containerId, { title, body: bodyOf(draft.note) });
    return { kind, id, containerId };
  }
  const trips = await backend.trips?.();
  const expense = expenseOf(draft);
  if (!trips || !expense) throw new Error('a trip without its calls, or a draft not checked');
  await trips.add(target.workspaceId, containerId, 'expenses', expense);
  return { kind: 'trip', id: containerId, containerId };
}

export class QuickCreate {
  readonly kind: CreateKind;
  /** Where it can go, the one shown first. */
  readonly targets: readonly Container[];
  targetId = $state('');
  draft = $state<CreateDraft>({ ...EMPTY_DRAFT });
  busy = $state(false);
  /** Said beside the fields: what is missing, or why it was not made. */
  problem = $state<string | undefined>(undefined);
  /** What was made last, and its title: said, with the way to it. */
  made = $state.raw<{ made: Made; title: string; place: Container } | undefined>(undefined);

  readonly target = $derived.by(() => this.targets.find((one) => one.id === this.targetId));
  /** A card is due only on a board that has a date to say it by. */
  readonly hasDue = $derived(this.target !== undefined && duePropertyOf(this.target) !== undefined);

  readonly #workspace: Workspace;
  readonly #access: WriteAccess;
  /** Whether the palette this is in is over: closed, or its workspace left or locked. */
  readonly #over: () => boolean;
  /** What the fields of an expense were filled with, by the trip: typed over, they stay. */
  #filled: Pick<CreateDraft, 'currency' | 'date'> = { currency: '', date: '' };

  constructor(options: {
    kind: CreateKind;
    targets: readonly Container[];
    first: Container;
    workspace: Workspace;
    access: WriteAccess;
    over: () => boolean;
  }) {
    this.kind = options.kind;
    this.targets = options.targets;
    this.#workspace = options.workspace;
    this.#access = options.access;
    this.#over = options.over;
    this.choose(options.first.id);
  }

  /** Puts it in another container; one the reader may only read is said at once. */
  choose(id: string): void {
    this.targetId = id;
    this.problem = undefined;
    const target = this.target;
    if (!target) return;
    void this.#accessTo(target);
    if (this.kind === 'expense') void this.#fill(target);
  }

  /** What the reader may do there, a place only read said beside the fields. */
  async #accessTo(target: Container): Promise<Access | undefined> {
    // dropped: unanswered, the write itself is refused where the reader may not, and says so
    const access = await this.#access.of(target).catch(() => undefined);
    if (access === 'read' && this.targetId === target.id) {
      this.problem = m.command_problem_read_only();
    }
    return access;
  }

  /** The trip's own currency, and the day an expense of it starts on. */
  async #fill(trip: Container): Promise<void> {
    const { backend, regional } = this.#workspace;
    const today = dateOfInstant(Date.now(), regional.timeZone);
    const settings = await backend
      .trips?.()
      .then((trips) => trips.snapshot(trip.workspaceId, trip.id))
      .then((snapshot) => snapshot.settings)
      // dropped: the fields only start empty, to be typed in all the same
      .catch(() => undefined);
    if (this.#over() || this.targetId !== trip.id) return;
    const filled = {
      currency: settings?.defaultTripCurrency ?? '',
      date: settings ? expenseDay(settings, today) : today,
    };
    if (this.draft.currency === this.#filled.currency) this.draft.currency = filled.currency;
    if (this.draft.date === this.#filled.date) this.draft.date = filled.date;
    this.#filled = filled;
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
    this.problem = wrong && PROBLEMS[wrong]();
    if (wrong) return undefined;
    const draft = { ...this.draft };
    this.busy = true;
    try {
      const access = await this.#accessTo(target);
      if (access === 'read' || this.#left(target)) return undefined;
      if (access === 'join') {
        await this.#workspace.backend.joinContainer(target.id);
        if (this.#left(target)) return undefined;
      }
      const made = await make(this.#workspace, this.kind, target, draft);
      if (this.#over()) return undefined;
      this.made = { made, title: draft.title.trim() || draft.note.trim(), place: target };
      this.draft = { ...EMPTY_DRAFT, ...this.#filled };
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
      this.problem = problemLine(error, () => m.command_failed());
    }
  }

  /** Another of the same, in the same place. */
  again(): void {
    this.made = undefined;
  }
}
