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
import { isBackendError } from '$lib/state/problems.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

export class LinkedBoards {
  status = $state<'reading' | 'ready' | 'failed'>('reading');
  /** Those of the last reading that came through, while the next is on its way. */
  boards = $state.raw<readonly LinkedBoard[]>([]);
  readonly #workspace: Workspace;
  #reading: AbortController | undefined;

  constructor(workspace: Workspace) {
    this.#workspace = workspace;
  }

  async read(boardIds: readonly string[], day: ReaderDay): Promise<void> {
    this.stop();
    const { signal } = (this.#reading = new AbortController());
    this.status = 'reading';
    try {
      const boards: LinkedBoard[] = [];
      for (const id of boardIds) {
        const board = await this.#board(id, day, signal);
        if (signal.aborted) return;
        if (board) boards.push(board);
      }
      this.boards = boards;
      this.status = 'ready';
    } catch (error) {
      if (signal.aborted) return;
      this.status = 'failed';
      this.#workspace.ends(error, true);
    }
  }

  async #board(id: string, day: ReaderDay, signal: AbortSignal): Promise<LinkedBoard | undefined> {
    const { backend } = this.#workspace;
    try {
      const [board, cards] = await Promise.all([
        backend.container(id),
        backend.cards(id, { signal }),
      ]);
      return linkedBoard(workBoard(containerOnly(board), board.permissions.canEdit), cards, day);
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
