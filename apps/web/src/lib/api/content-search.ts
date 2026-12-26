/**
 * The server's settings for clients (`getClientConfig`), read once, and the
 * search of the bodies of cards and pages (`searchWorkspaceContent`), which
 * is there where those settings say so.
 */
import type { MapBasemapConfig } from '../state/backend.ts';
import type { ContentSearch, SearchAsk, SearchHit } from '../state/content-search.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';

/** Derives vector basemap config (same-origin prefix or explicit HTTPS origin) from `ClientConfig`. */
export function mapBasemapOf(
  appBasePath: string,
  config: Schemas['ClientConfig'],
  shareAuth?: MapBasemapConfig['shareAuth'],
): MapBasemapConfig {
  const isServerAuthed = config.mapBasePath === '/api/geo';
  const basePath = config.mapBasePath
    ? isServerAuthed
      ? `${appBasePath}${config.mapBasePath}`
      : config.mapBasePath
    : '';
  return {
    basePath,
    available: config.mapBasemapAvailable && basePath.length > 0,
    ...(isServerAuthed && shareAuth ? { shareAuth } : {}),
  };
}

export class ClientConfig {
  readonly #http: Http;
  #config: Promise<Schemas['ClientConfig']> | undefined;

  constructor(http: Http) {
    this.#http = http;
  }

  /**
   * The settings, read once; a failed reading is tried again next time. `fresh` reads them
   * again whatever is kept, and keeps what it reads for whoever asks after it.
   */
  read({ fresh = false }: { fresh?: boolean } = {}): Promise<Schemas['ClientConfig']> {
    if (this.#config && !fresh) return this.#config;
    const reading = this.#http.request<Schemas['ClientConfig']>('/api/v1/client-config');
    this.#config = reading;
    reading.catch(() => {
      // Only its own: a reading that fails late forgets none begun after it.
      if (this.#config === reading) this.#config = undefined;
    });
    return reading;
  }

  /** Drops the cached config so the next `read()` fetches updated policy versions. */
  invalidate(): void {
    this.#config = undefined;
  }
}

export class ServerContentSearch implements ContentSearch {
  readonly #http: Http;
  readonly #config: ClientConfig;

  constructor(http: Http, config: ClientConfig) {
    this.#http = http;
    this.#config = config;
  }

  async enabled(): Promise<boolean> {
    return (await this.#config.read()).searchEnabled;
  }

  async find(workspaceId: string, ask: SearchAsk): Promise<SearchHit[]> {
    const hits = await this.#http.request<Schemas['SearchHit'][]>(
      underWorkspace('/search'),
      { workspaceId },
      { query: { q: ask.query, scope: ask.scope, kind: ask.kind, limit: ask.limit } },
    );
    return hits.map(hitOf);
  }
}

/** A hit as the server sends it, read as the one of the two it is: a paper is in no container. */
function hitOf(hit: Schemas['SearchHit']): SearchHit {
  const snippet = hit.snippet.map((part) => ({ text: part.text, matched: part.matched }));
  if (hit.kind === 'paper') {
    if (!hit.paper) throw new Error(`the paper ${hit.id} found says not where it is`);
    const { ownerId, libraryId, itemKey, davNodeId } = hit.paper;
    return {
      id: hit.id,
      kind: 'paper',
      title: hit.title,
      ...(hit.page === undefined || hit.page === null ? {} : { page: hit.page }),
      paper: {
        ...(ownerId ? { ownerId } : {}),
        ...(libraryId ? { libraryId } : {}),
        ...(itemKey ? { itemKey } : {}),
        ...(davNodeId ? { davNodeId } : {}),
      },
      snippet,
    };
  }
  if (!hit.containerId || !hit.containerKind) {
    throw new Error(`the ${hit.kind} ${hit.id} found says not what it is in`);
  }
  return {
    id: hit.id,
    kind: hit.kind,
    containerId: hit.containerId,
    containerKind: hit.containerKind,
    containerTitle: hit.containerTitle,
    title: hit.title,
    ...(hit.number === undefined || hit.number === null ? {} : { number: hit.number }),
    ...(hit.cardKey ? { cardKey: hit.cardKey } : {}),
    ...(hit.file ? { file: hit.file } : {}),
    ...(hit.tripDay ? { tripDay: hit.tripDay } : {}),
    snippet,
  };
}
