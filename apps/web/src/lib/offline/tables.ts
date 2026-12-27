/**
 * The tables what is kept on this browser is in, and what a transaction over them can do:
 * in the browser's database (`idb-tables.ts`), or in the page's memory where the browser
 * gives none (a private window, a blocked or full storage). What is written into them
 * and when it goes is decided over this (`vault.ts`).
 */
import type { ChangeWaiting, CopyKind } from '../state/offline.svelte.ts';

export const COPY_KINDS = [
  'wikiPages',
  'tripSnapshots',
  'tripNotes',
  'readerArticles',
  'fsrsDecks',
] as const satisfies readonly CopyKind[];

/** Whose a copy is and where it is from: the owner, the workspace, and the place's `ids`. */
export type CopyKey = [ownerId: string, workspaceId: string, ...ids: string[]];

export interface CopyRow {
  ownerId: string;
  /** What was read, as JSON: it is measured as such, and nothing of the page is shared with it. */
  json: string;
  savedAt: number;
  usedAt: number;
  /** How far an article was read, 0 to 1. */
  progress?: number;
}

/** A change that waits, numbered in the order they were made. */
export interface QueueRow {
  id: number;
  ownerId: string;
  change: ChangeWaiting;
}

/** What one transaction reads and writes. */
export interface Transaction {
  copy(kind: CopyKind, key: CopyKey): Promise<CopyRow | undefined>;
  putCopy(kind: CopyKind, key: CopyKey, row: CopyRow): Promise<void>;
  deleteCopy(kind: CopyKind, key: CopyKey): Promise<void>;
  copyKeys(kind: CopyKind): Promise<CopyKey[]>;
  /** The owner's copies, the one used longest ago first. */
  copyKeysByUse(kind: CopyKind, ownerId: string): Promise<CopyKey[]>;
  /** The whole queue, in order. */
  queue(): Promise<QueueRow[]>;
  addToQueue(row: Omit<QueueRow, 'id'>): Promise<void>;
  putInQueue(row: QueueRow): Promise<void>;
  deleteFromQueue(id: number): Promise<void>;
}

export interface Tables {
  /** Whether what is written outlives the page. */
  readonly lasting: boolean;
  /**
   * Runs `act` in a transaction over every table, after those before it. Where the storage
   * refuses a write (full, or closed meanwhile), nothing of it is kept, and it rejects.
   */
  run<T>(act: (tx: Transaction) => Promise<T>): Promise<T>;
  close(): void;
}

/** Tables in the page's memory: they go with it. */
export function memoryTables(): Tables {
  const copies = new Map(COPY_KINDS.map((kind) => [kind, new Map<string, CopyRow>()]));
  const queue = new Map<number, QueueRow>();
  let lastId = 0;
  let turn: Promise<unknown> = Promise.resolve();
  const table = (kind: CopyKind): Map<string, CopyRow> =>
    copies.get(kind) ?? new Map<string, CopyRow>();
  const keysOf = (rows: Iterable<string>): CopyKey[] =>
    [...rows].map((key) => JSON.parse(key) as CopyKey);
  const settled = <T>(value: T): Promise<T> => Promise.resolve(value);

  const tx: Transaction = {
    copy: (kind, key) => settled(table(kind).get(JSON.stringify(key))),
    putCopy: (kind, key, row) => settled(void table(kind).set(JSON.stringify(key), row)),
    deleteCopy: (kind, key) => settled(void table(kind).delete(JSON.stringify(key))),
    copyKeys: (kind) => settled(keysOf(table(kind).keys())),
    copyKeysByUse: (kind, ownerId) =>
      settled(
        keysOf(
          [...table(kind)]
            .filter(([, row]) => row.ownerId === ownerId)
            .sort(([, one], [, other]) => one.usedAt - other.usedAt)
            .map(([key]) => key),
        ),
      ),
    queue: () => settled([...queue.values()]),
    addToQueue: (row) => settled(void queue.set(++lastId, { ...row, id: lastId })),
    putInQueue: (row) => settled(void queue.set(row.id, row)),
    deleteFromQueue: (id) => settled(void queue.delete(id)),
  };

  return {
    lasting: false,
    run(act) {
      const ran = turn.then(() => act(tx));
      // The next waits for this one, however it ends; how it ended is told to its caller.
      turn = ran.then(
        () => undefined,
        () => undefined,
      );
      return ran;
    },
    close() {
      for (const rows of copies.values()) rows.clear();
      queue.clear();
    },
  };
}
