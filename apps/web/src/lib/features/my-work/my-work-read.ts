/**
 * The boards of one workspace, read for a look at the work on them.
 *
 * `boardsOf` is the only way in, and lets through no diary, wiki or any other kind, nor
 * anything of another workspace. A few boards are asked for at a time and no more than
 * `WORK_LIMITS` in all: of a board, no more cards than there is room for. What that leaves
 * out, and which boards could not be read, is told. Once `signal` aborts, the cards on their
 * way are given up and nothing more is asked for.
 */
import { workBoard, type WorkBoard } from '$lib/logic/my-work.ts';
import { isCardTemplate, type Card, type Container } from '$lib/logic/wire.ts';
import { containerOnly } from '$lib/state/authority-types.ts';
import type { Backend } from '$lib/state/backend.ts';
import { isBackendError } from '$lib/state/problems.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

export type WorkBackend = Pick<Backend, 'cards' | 'container' | 'patchCard'>;

export const WORK_LIMITS = { boards: 40, cards: 10_000 } as const;
/** Boards on their way at once: each may hold thousands of cards. */
const AT_ONCE = 3;

export interface BoardRead {
  readonly on: WorkBoard;
  readonly cards: readonly Card[];
  /** The board has more cards, for which there was no room. */
  readonly cut: boolean;
}

/** What came of asking for a board, the `turn`th asking (`Askings`). */
export type BoardAnswer = { readonly board: Container; readonly turn: number } & (
  | { readonly outcome: 'read'; readonly read: BoardRead }
  /** The reader may not read it, or it is gone: none of their work. */
  | { readonly outcome: 'refused' }
  | { readonly outcome: 'failed'; readonly error: unknown }
);

/** The boards of a workspace that hold work, those of the reader's sidebar first, as it has them. */
export function boardsOf(workspace: Workspace, workspaceId: string): Container[] {
  const { sidebar, hiddenContainers, containers } = workspace;
  const listed = [...sidebar.flatMap((entry) => entry.containers), ...hiddenContainers];
  const all = new Map([...listed, ...containers].map((container) => [container.id, container]));
  return [...all.values()].filter(
    (one) => one.workspaceId === workspaceId && one.kind === 'board' && !one.isTemplate,
  );
}

/**
 * Which reading of a board counts when several are on their way: the one asked for last,
 * whichever is answered first.
 */
export class Askings {
  #last = 0;
  readonly #counted = new Map<string, { readonly turn: number; readonly refused: boolean }>();

  /** The turn of a reading asked for now. */
  next(): number {
    this.#last += 1;
    return this.#last;
  }

  /** Whether what is known of the board was asked for after `turn`. */
  isSince(boardId: string, turn: number): boolean {
    return (this.#counted.get(boardId)?.turn ?? 0) > turn;
  }

  isRefused(boardId: string): boolean {
    return this.#counted.get(boardId)?.refused === true;
  }

  /** The boards `standing`, with each answer that counts in the place of what it was asked for. */
  settle(
    standing: readonly BoardRead[],
    answers: readonly BoardAnswer[],
  ): ReadonlyMap<string, BoardRead> {
    const kept = new Map(standing.map((one) => [one.on.board.id, one]));
    for (const answer of answers) {
      const { board, turn, outcome } = answer;
      if (outcome === 'failed' || this.isSince(board.id, turn)) continue;
      this.#counted.set(board.id, { turn, refused: outcome === 'refused' });
      if (outcome === 'read') kept.set(board.id, answer.read);
      else kept.delete(board.id);
    }
    return kept;
  }
}

/** Reads a board, and of its cards one more than there is `room` for: enough to know of more. */
export async function askBoard(
  backend: WorkBackend,
  board: Container,
  { turn, room, signal }: { turn: number; room: number; signal: AbortSignal },
): Promise<BoardAnswer> {
  try {
    signal.throwIfAborted();
    const [now, cards] = await Promise.all([
      backend.container(board.id),
      backend.cards(board.id, { limit: room + 1, signal }),
    ]);
    const read = {
      on: workBoard(containerOnly(now), now.permissions.canEdit),
      cards: cards.filter((card) => !isCardTemplate(card)),
      cut: cards.length > room,
    };
    return { board, turn, outcome: 'read', read };
  } catch (error) {
    const refused = isBackendError(error) && (error.status === 403 || error.status === 404);
    return refused
      ? { board, turn, outcome: 'refused' }
      : { board, turn, outcome: 'failed', error };
  }
}

/** Asks for `boards` in their order, until there are cards enough: those left have no answer. */
export async function readBoards(
  backend: WorkBackend,
  boards: readonly Container[],
  asking: {
    /** The cards there are already. */
    readonly had: number;
    readonly askings: Askings;
    readonly signal: AbortSignal;
    readonly onAnswer: (answer: BoardAnswer) => void;
  },
): Promise<BoardAnswer[]> {
  const { askings, signal } = asking;
  const answers: BoardAnswer[] = [];
  let room = WORK_LIMITS.cards - asking.had;
  const waiting = boards.values();
  const worker = async (): Promise<void> => {
    for (const board of waiting) {
      if (signal.aborted || room <= 0) return;
      const answer = await askBoard(backend, board, { turn: askings.next(), room, signal });
      if (answer.outcome === 'read') room -= answer.read.cards.length;
      answers.push(answer);
      asking.onAnswer(answer);
    }
  };
  await Promise.all(Array.from({ length: AT_ONCE }, worker));
  return answers;
}

/** The boards `kept` in the order of `all`, with no more cards than there is room for. */
export function fitting(
  all: readonly Container[],
  kept: ReadonlyMap<string, BoardRead>,
): BoardRead[] {
  let room: number = WORK_LIMITS.cards;
  return all.flatMap(({ id }) => {
    const one = kept.get(id);
    if (!one) return [];
    const cards = one.cards.slice(0, room);
    room -= cards.length;
    return { on: one.on, cards, cut: one.cut || cards.length < one.cards.length };
  });
}
