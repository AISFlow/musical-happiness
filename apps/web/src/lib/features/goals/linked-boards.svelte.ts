/**
 * How far the boards are that the key results of one goal count cards of: read one after
 * another and each forgotten once it is counted. A new reading gives up the one before it, and
 * so does leaving the goal: what is answered after that is dropped. A board the reader may no
 * longer read is left out.
 */
import type { ReaderDay } from '$lib/logic/goal-forecast.ts';
import { linkedBoard, type LinkedBoard } from '$lib/logic/goal-rollup.ts';
import { workBoard } from '$lib/logic/my-work.ts';
import { containerOnly } from '$lib/state/authority-types.ts';
import type { CardSummary, ContainerRead } from '$lib/state/backend.ts';
import { isBackendError } from '$lib/state/problems.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

/** The most cards read for one goal, whatever boards they are on. */
export const LINKED_CARDS = 5000;

export class LinkedBoards {
  status = $state<'reading' | 'ready' | 'failed'>('ready');
  /** Those counted whole. While they are counted anew, what they were, for the eye alone. */
  boards = $state.raw<readonly LinkedBoard[]>([]);
  /** Whether a board had more cards than are read, and it and those after it are not counted. */
  partial = $state(false);
  readonly #workspace: Workspace;
  #reading: AbortController | undefined;

  constructor(workspace: Workspace) {
    this.#workspace = workspace;
  }

  /** What a check-in may be drafted from: nothing that is out of date, or not all there. */
  get settled(): readonly LinkedBoard[] {
    return this.status === 'ready' && !this.partial ? this.boards : [];
  }

  async read(boardIds: readonly string[], day: ReaderDay): Promise<void> {
    this.stop();
    const { signal } = (this.#reading = new AbortController());
    // One that no key result counts any more is gone now, and not once the rest are counted.
    this.boards = this.boards.filter(({ id }) => boardIds.includes(id));
    this.partial = false;
    this.status = boardIds.length > 0 ? 'reading' : 'ready';
    const boards: LinkedBoard[] = [];
    let room = LINKED_CARDS;
    let partial = false;
    try {
      for (const id of boardIds) {
        const found = await this.#ask(id, room, signal);
        if (signal.aborted) return;
        if (!found) continue;
        room -= found.cards.length;
        partial = room < 0;
        if (partial) break;
        const { permissions } = found.board;
        const on = workBoard(containerOnly(found.board), permissions.canEdit);
        boards.push(linkedBoard(on, found.cards, day));
      }
      [this.boards, this.partial, this.status] = [boards, partial, 'ready'];
    } catch (error) {
      if (signal.aborted) return;
      this.status = 'failed';
      this.#workspace.ends(error, true);
    }
  }

  /** A board, and of its cards one more than there is `room` for: enough to know of more. */
  async #ask(
    id: string,
    room: number,
    signal: AbortSignal,
  ): Promise<{ board: ContainerRead; cards: CardSummary[] } | undefined> {
    const { backend } = this.#workspace;
    try {
      const [board, cards] = await Promise.all([
        backend.container(id),
        backend.cards(id, { limit: room + 1, signal }),
      ]);
      return { board, cards };
    } catch (error) {
      if (isBackendError(error) && (error.status === 403 || error.status === 404)) return undefined;
      throw error;
    }
  }

  /** Gives up what is being read. */
  stop(): void {
    this.#reading?.abort();
  }
}
