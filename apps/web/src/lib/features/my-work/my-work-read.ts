/**
 * The boards of one workspace, read for a look at the work on them.
 *
 * `boardsOf` is the only way in, and lets through no diary, wiki or any other kind, nor
 * anything of another workspace. A few boards are asked for at a time and no more than
 * `WORK_LIMITS` in all; what that leaves out, and which boards could not be read, is told. A
 * request on its way cannot be taken back (the backend takes no signal): once `signal` says
 * nobody waits, no more are begun.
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
}

/** A board the reader may not read, or that is gone: none of their work. */
export const isRefused = (error: unknown): boolean =>
  isBackendError(error) && (error.status === 403 || error.status === 404);

/** The boards of a workspace that hold work, those of the reader's sidebar first, as it has them. */
export function boardsOf(workspace: Workspace, workspaceId: string): Container[] {
  const { sidebar, hiddenContainers, containers } = workspace;
  const listed = [...sidebar.flatMap((entry) => entry.containers), ...hiddenContainers];
  const all = new Map([...listed, ...containers].map((container) => [container.id, container]));
  return [...all.values()].filter(
    (one) => one.workspaceId === workspaceId && one.kind === 'board' && !one.isTemplate,
  );
}

export async function readBoard(backend: WorkBackend, boardId: string): Promise<BoardRead> {
  const [board, cards] = await Promise.all([backend.container(boardId), backend.cards(boardId)]);
  return {
    on: workBoard(containerOnly(board), board.permissions.canEdit),
    cards: cards.filter((card) => !isCardTemplate(card)),
  };
}

export interface BoardsRead {
  readonly read: readonly BoardRead[];
  readonly failed: readonly Container[];
  /** Boards not asked for, there being cards enough. */
  readonly unread: number;
}

export async function readBoards(
  backend: WorkBackend,
  boards: readonly Container[],
  asking: {
    /** The cards there are already. */
    readonly had: number;
    readonly signal: AbortSignal;
    readonly onAnswer: () => void;
    readonly onError: (error: unknown) => void;
  },
): Promise<BoardsRead> {
  const read: BoardRead[] = [];
  const failed: Container[] = [];
  let { had: cards } = asking;
  let unread = 0;
  const ask = async (board: Container): Promise<void> => {
    if (cards >= WORK_LIMITS.cards) {
      unread += 1;
      return;
    }
    try {
      const one = await readBoard(backend, board.id);
      cards += one.cards.length;
      read.push(one);
    } catch (error) {
      if (isRefused(error)) return;
      failed.push(board);
      if (!asking.signal.aborted) asking.onError(error);
    } finally {
      if (!asking.signal.aborted) asking.onAnswer();
    }
  };
  const waiting = boards.values();
  const worker = async (): Promise<void> => {
    for (const board of waiting) {
      if (asking.signal.aborted) return;
      await ask(board);
    }
  };
  await Promise.all(Array.from({ length: AT_ONCE }, worker));
  return { read, failed, unread };
}

/** What was read in the order it was wanted, and whether cards had to be left out of it. */
export function fitting(
  wanted: readonly Container[],
  read: readonly BoardRead[],
): { readonly shown: readonly BoardRead[]; readonly cut: boolean } {
  const byId = new Map(read.map((one) => [one.on.board.id, one]));
  let room: number = WORK_LIMITS.cards;
  let cut = false;
  const shown = wanted.flatMap(({ id }) => {
    const one = byId.get(id);
    if (!one) return [];
    const cards = one.cards.slice(0, room);
    cut ||= cards.length < one.cards.length;
    room -= cards.length;
    return { on: one.on, cards };
  });
  return { shown, cut };
}
