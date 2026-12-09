/**
 * What the server computes of a board's formulas and rollups: the operations
 * `getBoardComputed` and `previewBoardFormula` of the contract. Fetched as its
 * own chunk the first time a board that computes something is open
 * (`ServerRequests.computed`).
 */
import type { ComputedCards } from '../logic/computed.svelte.ts';
import type { Computed, FormulaPreview } from '../state/computed-types.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';

export class ServerComputed implements Computed {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  async values(workspaceId: string, boardId: string): Promise<ComputedCards> {
    const computed = await this.#http.request<Schemas['BoardComputed']>(
      underWorkspace('/boards/{boardId}/computed'),
      { workspaceId, boardId },
    );
    return computed.cards;
  }

  async preview(
    workspaceId: string,
    boardId: string,
    formula: string,
    propertyId?: string,
  ): Promise<FormulaPreview> {
    const json: Schemas['FormulaPreviewRequest'] =
      propertyId === undefined ? { formula } : { formula, propertyId };
    return this.#http.request<Schemas['FormulaPreview']>(
      underWorkspace('/boards/{boardId}/formula-preview'),
      { workspaceId, boardId },
      { method: 'POST', json },
    );
  }
}
