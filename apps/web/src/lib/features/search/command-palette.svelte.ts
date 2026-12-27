/**
 * One opening of the palette over the search: whether the field asks for
 * commands (`>`), which are listed, and the form of what is being made. It
 * lives as long as the session of the search it is over: when that is closed
 * (the dialog closed, the workspace locked or left), nothing more comes of it.
 *
 * What is typed for commands is never searched for: the search is told of an
 * empty field instead.
 */
import { initialsOf, lettersOf } from '$lib/editor/letters.ts';
import {
  commandText,
  offeredCommands,
  rankCommands,
  withCommands,
  type Spelling,
} from '$lib/logic/command-palette.ts';
import { CREATE_KINDS, createTargets, type CreateKind } from '$lib/logic/command-palette-create.ts';
import type { Container } from '$lib/logic/wire.ts';

import { createCommand, plainCommands } from './commands.ts';
import { COMMAND_GROUPS, type PaletteCommand, type PaletteHost } from './palette-host.ts';
import { QuickCreate } from './quick-create.svelte.ts';
import type { SearchSession } from './search-session.svelte.ts';
import { WriteAccess } from './write-access.svelte.ts';

const SPELLING: Spelling = { letters: lettersOf, initials: initialsOf };

export class CommandPalette {
  /** The whole field, its `>` with it, while it asks for commands. */
  typed = $state<string | undefined>(undefined);
  form = $state.raw<QuickCreate | undefined>(undefined);

  readonly host: PaletteHost;
  readonly #session: SearchSession;
  readonly #workspaceId: string | undefined;
  readonly #access: WriteAccess;
  /** What was typed of each kind this opening: found again when its form is. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- kept to be shown again, `form` is what is shown
  readonly #forms = new Map<CreateKind, QuickCreate>();

  /** Whether commands alone are listed. */
  readonly on = $derived(this.typed !== undefined);
  /** Whether they are listed whole, by their groups: nothing is typed after the mark yet. */
  readonly whole = $derived(this.typed !== undefined && commandText(this.typed) === '');
  readonly #commands = $derived.by((): PaletteCommand[] => [
    ...CREATE_KINDS.filter((kind) => this.#targets(kind).length > 0).map((kind) =>
      createCommand(kind, this.#access.kind(kind), () => void this.create(kind)),
    ),
    ...plainCommands(this.host),
  ]);
  /** The commands listed, in the order they are drawn. */
  readonly listed = $derived.by((): readonly PaletteCommand[] => {
    if (this.typed !== undefined) {
      return rankCommands(this.#commands, commandText(this.typed) ?? '', SPELLING);
    }
    if (this.#session.chip !== 'all') return [];
    const open = this.#commands.filter((command) => !command.disabled);
    return offeredCommands(open, this.#session.query, SPELLING);
  });
  /** By their groups before anything is typed; then the nearest first, in one. */
  readonly sections = $derived.by(() => {
    if (this.listed.length === 0) return [];
    if (!this.whole) return [{ group: undefined, commands: this.listed }];
    return COMMAND_GROUPS.map((group) => ({
      group,
      commands: this.listed.filter((command) => command.group === group),
    })).filter((section) => section.commands.length > 0);
  });

  constructor(host: PaletteHost, session: SearchSession) {
    this.host = host;
    this.#session = session;
    this.#workspaceId = host.workspace.info?.id;
    this.#access = new WriteAccess(host.workspace, this.#over);
  }

  readonly #over = (): boolean =>
    this.#session.closed ||
    this.host.workspace.entered !== 'ready' ||
    this.host.workspace.info?.id !== this.#workspaceId;

  #targets(kind: CreateKind): Container[] {
    const { workspace, shownId } = this.host;
    const listed = workspace.sidebar.flatMap((entry) => entry.containers);
    return createTargets(kind, [...listed, ...workspace.containers], {
      workspaceId: this.#workspaceId,
      shownId,
    });
  }

  /** What was typed in the field: for commands, or handed on to the search. */
  type(text: string): void {
    if (commandText(text) === undefined) {
      this.typed = undefined;
      this.#session.type(text);
      this.#ask(offeredCommands(this.#commands, text, SPELLING));
      return;
    }
    if (this.typed === undefined) this.#session.type('');
    this.typed = text;
    this.#ask(this.listed);
  }

  /** Lists commands alone, or searches again, for the same words. */
  toggle(): void {
    this.type(withCommands(this.typed ?? this.#session.query, !this.on));
  }

  /** Asks what the reader may write in, once for each kind to make among `commands`. */
  #ask(commands: readonly PaletteCommand[]): void {
    for (const kind of CREATE_KINDS) {
      if (!commands.some(({ id }) => id === `create-${kind}`)) continue;
      void this.#access.first(kind, this.#targets(kind));
    }
  }

  /** Opens the form of a kind, once the reader is known to may; not over words typed meanwhile. */
  async create(kind: CreateKind): Promise<void> {
    const typed = this.typed;
    const targets = (): Container[] => this.#targets(kind);
    const first = await this.#access.first(kind, targets());
    if (!first || this.#over() || this.form || this.typed !== typed) return;
    const { workspace } = this.host;
    const form =
      this.#forms.get(kind) ??
      new QuickCreate({ kind, targets, first, workspace, access: this.#access, over: this.#over });
    this.#forms.set(kind, form);
    this.form = form;
  }

  /**
   * Out of the form, to the commands it was opened from. What it said was made
   * has been read; what is made after this is said when it is opened again.
   */
  back(): void {
    this.form?.again();
    this.form = undefined;
  }
}
