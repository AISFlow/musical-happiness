/**
 * Lazy server client for PG18 wiki revision line diffing, immutable SHA-256 ELN revision
 * sealing, reviewer/PI counter-sign, verification, and HTML receipt export.
 */
import type {
  DownloadedReceipt,
  SealVerification,
  WikiRevisionDiff,
  WikiRevisions,
  WikiRevisionSeal,
} from '../state/wiki-revisions-types.ts';

import type { Schemas } from './convert.ts';
import type { RequestOptions } from './http.ts';
import type { WorkspacePath } from './requests.ts';

type Ask = <T>(
  path: WorkspacePath,
  params: Record<string, string>,
  options?: RequestOptions,
) => Promise<T>;

type AskBytes = (
  path: WorkspacePath,
  params: Record<string, string>,
  signal?: AbortSignal,
) => Promise<Blob>;

export class ServerWikiRevisions implements WikiRevisions {
  readonly #ask: Ask;
  readonly #askBytes: AskBytes;

  constructor(ask: Ask, askBytes: AskBytes) {
    this.#ask = ask;
    this.#askBytes = askBytes;
  }

  diff(
    wikiId: string,
    pageId: string,
    fromVersion: number,
    toVersion: number,
  ): Promise<WikiRevisionDiff> {
    return this.#ask<Schemas['WikiRevisionDiff']>(
      '/wikis/{wikiId}/pages/{pageId}/body-versions/{fromVersion}/diff/{toVersion}',
      {
        wikiId,
        pageId,
        fromVersion: String(fromVersion),
        toVersion: String(toVersion),
      },
    );
  }

  listSeals(wikiId: string, pageId: string): Promise<WikiRevisionSeal[]> {
    return this.#ask<Schemas['WikiRevisionSeal'][]>('/wikis/{wikiId}/pages/{pageId}/seals', {
      wikiId,
      pageId,
    });
  }

  seal(wikiId: string, pageId: string, version: number, note: string): Promise<WikiRevisionSeal> {
    const body: Schemas['CreateRevisionSealRequest'] = { note };
    return this.#ask<Schemas['WikiRevisionSeal']>(
      '/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal',
      { wikiId, pageId, version: String(version) },
      { method: 'POST', json: body },
    );
  }

  verifySeal(wikiId: string, pageId: string, version: number): Promise<SealVerification> {
    return this.#ask<Schemas['SealVerification']>(
      '/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal/verify',
      { wikiId, pageId, version: String(version) },
    );
  }

  counterSign(
    wikiId: string,
    pageId: string,
    version: number,
    note: string,
  ): Promise<WikiRevisionSeal> {
    const body: Schemas['CounterSignSealRequest'] = { note };
    return this.#ask<Schemas['WikiRevisionSeal']>(
      '/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal/sign-off',
      { wikiId, pageId, version: String(version) },
      { method: 'POST', json: body },
    );
  }

  async downloadReceipt(
    wikiId: string,
    pageId: string,
    version: number,
  ): Promise<DownloadedReceipt> {
    const bytes = await this.#askBytes(
      '/wikis/{wikiId}/pages/{pageId}/body-versions/{version}/seal/receipt',
      { wikiId, pageId, version: String(version) },
    );
    return { bytes, name: `eln-seal-v${version}.html` };
  }
}
