/**
 * The journal calls of the server backend, beside those of `ServerRequests`: the journals
 * and their entries, and the revisions of an entry, each fetched as its own chunk on first
 * use (`journals.ts`), and the journals of a workspace, read with its other lists without
 * that chunk.
 */
import type { Container } from '../logic/wire.ts';
import type { Journals } from '../state/journal-types.ts';
import type { WikiRevisions } from '../state/wiki-revisions-types.ts';

import { containerOf, type Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { lazyClient } from './lazy-client.ts';
import { ServerRequests, underWorkspace } from './requests.ts';

export class JournalRequests extends ServerRequests {
  readonly #http: Http;

  constructor(http: Http) {
    super(http);
    this.#http = http;
  }

  /** Journals CRUD & body versions, fetched on demand (`journals.ts`). */
  readonly journals = lazyClient<Journals>(() =>
    import('./journals.ts').then(
      ({ ServerJournals }) =>
        new ServerJournals(
          this.#http,
          (path, params, options) => this.inWorkspace(path, params, options),
          (made) => {
            this.learnPlaces(made);
          },
        ),
    ),
  );

  /** Journal entry revision diffing & ELN sealing, fetched on demand (`journals.ts`). */
  readonly journalRevisions = lazyClient<WikiRevisions>(() =>
    import('./journals.ts').then(
      ({ ServerJournalRevisions }) =>
        new ServerJournalRevisions(
          (path, params, options) => this.inWorkspace(path, params, options),
          (path, params, signal) => this.inWorkspaceBytes(path, params, signal),
        ),
    ),
  );

  /** The journals of the workspace (`getJournals`), without loading `journals.ts`. */
  async journalList(workspaceId: string): Promise<Container[]> {
    const journals = await this.#http.request<Schemas['Container'][]>(underWorkspace('/journals'), {
      workspaceId,
    });
    this.learnPlaces(journals);
    return journals.map(containerOf);
  }
}
