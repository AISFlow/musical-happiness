/**
 * Lazy server client for wiki revision line diffing, immutable SHA-256 ELN revision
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

/** The most seals the server lists at once (`limit` of `listPageRevisionSeals`). */
const SEALS_PER_REQUEST = 100;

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

  async listSeals(wikiId: string, pageId: string): Promise<WikiRevisionSeal[]> {
    const seals: WikiRevisionSeal[] = [];
    let before: number | undefined;
    for (;;) {
      const page = await this.#ask<Schemas['WikiRevisionSeal'][]>(
        '/wikis/{wikiId}/pages/{pageId}/seals',
        { wikiId, pageId },
        { query: { before, limit: SEALS_PER_REQUEST } },
      );
      seals.push(...page);
      const last = page.at(-1);
      // A short page is the last; the versions only go down, so this ends.
      if (page.length < SEALS_PER_REQUEST || last === undefined) return seals;
      before = last.version;
    }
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
