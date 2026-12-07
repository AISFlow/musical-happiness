/**
 * Server HTTP implementation of `/api/v1/w/{workspaceId}/learning/fsrs/*`.
 * Loaded lazily on demand (`ServerRequests.fsrs`) so pre-auth, board, and wiki
 * chunks carry zero bytes of FSRS client code.
 */
import type { DownloadedFile } from '../state/backend-model.ts';
import type {
  AnkiImportResult,
  CreateFsrsCardRequest,
  ExportAnkiTsvOptions,
  FsrsApi,
  FsrsCardList,
  FsrsCardView,
  FsrsRating,
  FsrsSourceJump,
  ImportAnkiTsvRequest,
  ListFsrsCardsQuery,
  PatchFsrsCardRequest,
  ReviewedFsrsCard,
} from '../state/fsrs-types.ts';

import type { Schemas } from './convert.ts';
import { dispositionName } from './download.ts';
import type { Http, RequestOptions } from './http.ts';
import { underWorkspace } from './requests.ts';

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
type All<T extends readonly true[]> = T;
export type FsrsTypesAgree = All<
  [
    Same<FsrsCardView, Schemas['FsrsCardView']>,
    Same<FsrsCardList, Schemas['FsrsCardList']>,
    Same<ReviewedFsrsCard, Schemas['ReviewedFsrsCard']>,
    Same<FsrsSourceJump, Schemas['FsrsSourceJump']>,
    Same<AnkiImportResult, Schemas['AnkiImportResult']>,
    Same<CreateFsrsCardRequest, Schemas['CreateFsrsCard']>,
    Same<PatchFsrsCardRequest, Schemas['PatchFsrsCard']>,
    Same<ImportAnkiTsvRequest, Schemas['ImportAnkiTsvRequest']>,
  ]
>;

export class ServerFsrs implements FsrsApi {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  #ask<T>(
    path: Parameters<typeof underWorkspace>[0],
    params: Record<string, string>,
    options: RequestOptions = {},
  ): Promise<T> {
    return this.#http.request<T>(underWorkspace(path), params, options);
  }

  listCards(
    workspaceId: string,
    query: ListFsrsCardsQuery = {},
    signal?: AbortSignal,
  ): Promise<FsrsCardList> {
    return this.#ask<Schemas['FsrsCardList']>(
      '/learning/fsrs/cards',
      { workspaceId },
      {
        query: {
          dueOnly: query.dueOnly === undefined ? undefined : String(query.dueOnly),
          deckContainerId: query.deckContainerId,
          sourceKind: query.sourceKind,
          sourceTargetId: query.sourceTargetId,
          tag: query.tag,
          limit: query.limit,
        },
        ...(signal ? { signal } : {}),
      },
    );
  }

  createCard(workspaceId: string, request: CreateFsrsCardRequest): Promise<FsrsCardView> {
    const json: Schemas['CreateFsrsCard'] = request;
    return this.#ask<Schemas['FsrsCardView']>(
      '/learning/fsrs/cards',
      { workspaceId },
      { method: 'POST', json },
    );
  }

  patchCard(
    workspaceId: string,
    cardId: string,
    request: PatchFsrsCardRequest,
  ): Promise<FsrsCardView> {
    const json: Schemas['PatchFsrsCard'] = request;
    return this.#ask<Schemas['FsrsCardView']>(
      '/learning/fsrs/cards/{fsrsCardId}',
      { workspaceId, fsrsCardId: cardId },
      { method: 'PATCH', json },
    );
  }

  async deleteCard(workspaceId: string, cardId: string): Promise<void> {
    await this.#ask(
      '/learning/fsrs/cards/{fsrsCardId}',
      { workspaceId, fsrsCardId: cardId },
      { method: 'DELETE' },
    );
  }

  reviewCard(workspaceId: string, cardId: string, rating: FsrsRating): Promise<ReviewedFsrsCard> {
    const json: Schemas['ReviewFsrsCard'] = { rating };
    return this.#ask<Schemas['ReviewedFsrsCard']>(
      '/learning/fsrs/cards/{fsrsCardId}/review',
      { workspaceId, fsrsCardId: cardId },
      { method: 'POST', json },
    );
  }

  resolveSource(
    workspaceId: string,
    cardId: string,
    signal?: AbortSignal,
  ): Promise<FsrsSourceJump> {
    return this.#ask<Schemas['FsrsSourceJump']>(
      '/learning/fsrs/cards/{fsrsCardId}/source',
      { workspaceId, fsrsCardId: cardId },
      signal ? { signal } : {},
    );
  }

  importTsv(workspaceId: string, request: ImportAnkiTsvRequest): Promise<AnkiImportResult> {
    const json: Schemas['ImportAnkiTsvRequest'] = request;
    return this.#ask<Schemas['AnkiImportResult']>(
      '/learning/fsrs/import/tsv',
      { workspaceId },
      { method: 'POST', json },
    );
  }

  async exportTsv(
    workspaceId: string,
    options: ExportAnkiTsvOptions = {},
  ): Promise<DownloadedFile> {
    const response = await this.#http.respond(
      underWorkspace('/learning/fsrs/export/tsv'),
      { workspaceId },
      {
        query: {
          deckContainerId: options.deckContainerId,
          bom: options.bom === undefined ? undefined : String(options.bom),
        },
      },
    );
    const name = (
      dispositionName(response.headers.get('Content-Disposition')) ?? 'fvoci-flashcards.tsv'
    ).normalize('NFC');
    return { bytes: await response.blob(), name };
  }
}
