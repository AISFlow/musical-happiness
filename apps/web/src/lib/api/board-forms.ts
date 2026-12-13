/**
 * The intake forms of boards on the server: the operations under
 * `/w/{workspaceId}/boards/{boardId}/forms` of the contract (`listBoardForms`,
 * `createBoardForm`, `updateBoardForm`, `rotateBoardFormToken`,
 * `deleteBoardForm`). Fetched as its own chunk the first time a board's
 * forms are read (`ServerRequests.boardForms`).
 */
import type {
  BoardForm,
  BoardFormPatch,
  BoardForms,
  BoardFormSettings,
  FormConsentRecord,
} from '../state/board-form-types.ts';

import { boardFormOf, type Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';

/** The settings of a form as a request sends them: an assignment left out where there is none. */
function settingsJson(settings: BoardFormSettings): Schemas['NewBoardForm'] {
  const { randomAssignment, ...rest } = settings;
  return randomAssignment ? { ...rest, randomAssignment } : rest;
}

export class ServerBoardForms implements BoardForms {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  async list(workspaceId: string, boardId: string): Promise<BoardForm[]> {
    const forms = await this.#http.request<Schemas['BoardForm'][]>(
      underWorkspace('/boards/{boardId}/forms'),
      { workspaceId, boardId },
    );
    return forms.map(boardFormOf);
  }

  async create(workspaceId: string, boardId: string, settings: BoardFormSettings) {
    const made = await this.#http.request<Schemas['BoardForm']>(
      underWorkspace('/boards/{boardId}/forms'),
      { workspaceId, boardId },
      { method: 'POST', json: settingsJson(settings) },
    );
    return boardFormOf(made);
  }

  async update(workspaceId: string, boardId: string, formId: string, patch: BoardFormPatch) {
    const json: Schemas['BoardFormPatch'] = patch;
    const changed = await this.#http.request<Schemas['BoardForm']>(
      underWorkspace('/boards/{boardId}/forms/{formId}'),
      { workspaceId, boardId, formId },
      { method: 'PATCH', json },
    );
    return boardFormOf(changed);
  }

  async rotate(workspaceId: string, boardId: string, formId: string) {
    const rotated = await this.#http.request<Schemas['BoardForm']>(
      underWorkspace('/boards/{boardId}/forms/{formId}/rotate-token'),
      { workspaceId, boardId, formId },
      { method: 'POST' },
    );
    return boardFormOf(rotated);
  }

  async remove(workspaceId: string, boardId: string, formId: string): Promise<void> {
    await this.#http.request(
      underWorkspace('/boards/{boardId}/forms/{formId}'),
      { workspaceId, boardId, formId },
      { method: 'DELETE' },
    );
  }

  consent(
    workspaceId: string,
    boardId: string,
    cardId: string,
    signal?: AbortSignal,
  ): Promise<FormConsentRecord> {
    return this.#http.request<Schemas['FormConsentRecord']>(
      underWorkspace('/boards/{boardId}/cards/{cardId}/form-consent'),
      { workspaceId, boardId, cardId },
      signal ? { signal } : {},
    );
  }
}
