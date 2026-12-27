/** The tables in the browser's database (IndexedDB), by `idb`. */
import { openDB, type DBSchema, type IDBPDatabase } from 'idb';

import { OFFLINE_DATABASE, type CopyKind } from '../state/offline.svelte.ts';

import {
  COPY_KINDS,
  type CopyKey,
  type CopyRow,
  type QueueRow,
  type Tables,
  type Transaction,
} from './tables.ts';

type CopyStores = Record<
  CopyKind,
  { key: CopyKey; value: CopyRow; indexes: { byUse: [ownerId: string, usedAt: number] } }
>;
interface Schema extends DBSchema, CopyStores {
  pendingOps: { key: number; value: QueueRow };
}

const STORES = [...COPY_KINDS, 'pendingOps'] as const;

/**
 * Opens the database. `closed` is called when it was closed from outside: another tab
 * deletes it (somebody signed out there), or the browser let go of it. Rejects where the
 * browser has no such storage or refuses it.
 */
export async function openIdbTables(closed: () => void): Promise<Tables> {
  const database: IDBPDatabase<Schema> = await openDB<Schema>(OFFLINE_DATABASE, 1, {
    upgrade(made) {
      for (const kind of COPY_KINDS) {
        made.createObjectStore(kind).createIndex('byUse', ['ownerId', 'usedAt']);
      }
      made.createObjectStore('pendingOps', { keyPath: 'id', autoIncrement: true });
    },
    blocking() {
      database.close();
      closed();
    },
    terminated: closed,
  });

  return {
    lasting: true,
    async run(act) {
      const opened = database.transaction(STORES, 'readwrite');
      const tx: Transaction = {
        copy: (kind, key) => opened.objectStore(kind).get(key),
        async putCopy(kind, key, row) {
          await opened.objectStore(kind).put(row, key);
        },
        deleteCopy: (kind, key) => opened.objectStore(kind).delete(key),
        copyKeys: (kind) => opened.objectStore(kind).getAllKeys(),
        copyKeysByUse: (kind, ownerId) =>
          opened
            .objectStore(kind)
            .index('byUse')
            .getAllKeys(IDBKeyRange.bound([ownerId, -Infinity], [ownerId, Infinity])),
        queue: () => opened.objectStore('pendingOps').getAll(),
        async addToQueue(row) {
          // The browser gives the number.
          await opened.objectStore('pendingOps').add(row as QueueRow);
        },
        async putInQueue(row) {
          await opened.objectStore('pendingOps').put(row);
        },
        deleteFromQueue: (id) => opened.objectStore('pendingOps').delete(id),
      };
      // Together: a transaction that fails is told by both, and neither is left unheard.
      const [result] = await Promise.all([act(tx), opened.done]);
      return result;
    },
    close() {
      database.close();
    },
  };
}
