/**
 * Database card templates on the server: operations under
 * `/w/{workspaceId}/boards/{boardId}/card-templates`. Loaded on demand
 * (`AccountRequests.boardCardTemplates`) so pre-auth boot pays +0 B.
 */
import type { CardSummary } from '../state/backend-model.ts';
import type {
  BoardCardTemplate,
  BoardCardTemplatePatch,
  BoardCardTemplates,
  InstantiateCardTemplateRequest,
  NewBoardCardTemplate,
} from '../state/board-card-template-types.ts';

import { cardOf, type Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';

export class ServerBoardCardTemplates implements BoardCardTemplates {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  async list(workspaceId: string, boardId: string): Promise<BoardCardTemplate[]> {
    const rows = await this.#http.request<Schemas['BoardCardTemplate'][]>(
      underWorkspace('/boards/{boardId}/card-templates'),
      { workspaceId, boardId },
    );
    return rows.map(boardCardTemplateOf);
  }

  async create(
    workspaceId: string,
    boardId: string,
    draft: NewBoardCardTemplate,
  ): Promise<BoardCardTemplate> {
    const json: Schemas['NewBoardCardTemplate'] = {
      name: draft.name,
      ...(draft.icon !== undefined ? { icon: draft.icon } : {}),
      ...(draft.titlePattern !== undefined ? { titlePattern: draft.titlePattern } : {}),
      ...(draft.defaultProperties !== undefined
        ? { defaultProperties: draft.defaultProperties }
        : {}),
      ...(draft.bodyMarkdown !== undefined ? { bodyMarkdown: draft.bodyMarkdown } : {}),
      ...(draft.isDefault !== undefined ? { isDefault: draft.isDefault } : {}),
      ...(draft.recurrence !== undefined ? { recurrence: draft.recurrence } : {}),
    };
    const made = await this.#http.request<Schemas['BoardCardTemplate']>(
      underWorkspace('/boards/{boardId}/card-templates'),
      { workspaceId, boardId },
      { method: 'POST', json },
    );
    return boardCardTemplateOf(made);
  }

  async update(
    workspaceId: string,
    boardId: string,
    templateId: string,
    patch: BoardCardTemplatePatch,
  ): Promise<BoardCardTemplate> {
    const json: Schemas['BoardCardTemplatePatch'] = {
      ...(patch.name !== undefined ? { name: patch.name } : {}),
      ...(patch.icon !== undefined ? { icon: patch.icon } : {}),
      ...(patch.titlePattern !== undefined ? { titlePattern: patch.titlePattern } : {}),
      ...(patch.defaultProperties !== undefined
        ? { defaultProperties: patch.defaultProperties }
        : {}),
      ...(patch.bodyMarkdown !== undefined ? { bodyMarkdown: patch.bodyMarkdown } : {}),
      ...(patch.isDefault !== undefined ? { isDefault: patch.isDefault } : {}),
      ...(patch.recurrence !== undefined ? { recurrence: patch.recurrence } : {}),
    };
    const updated = await this.#http.request<Schemas['BoardCardTemplate']>(
      underWorkspace('/boards/{boardId}/card-templates/{templateId}'),
      { workspaceId, boardId, templateId },
      { method: 'PATCH', json },
    );
    return boardCardTemplateOf(updated);
  }

  async remove(workspaceId: string, boardId: string, templateId: string): Promise<void> {
    await this.#http.request(
      underWorkspace('/boards/{boardId}/card-templates/{templateId}'),
      { workspaceId, boardId, templateId },
      { method: 'DELETE' },
    );
  }

  async instantiate(
    workspaceId: string,
    boardId: string,
    templateId: string,
    request?: InstantiateCardTemplateRequest,
  ): Promise<CardSummary> {
    const json: Schemas['InstantiateCardTemplateRequest'] = {
      ...(request?.title !== undefined ? { title: request.title } : {}),
      ...(request?.parentId !== undefined ? { parentId: request.parentId } : {}),
      ...(request?.properties !== undefined ? { properties: request.properties } : {}),
      ...(request?.timeZone !== undefined ? { timeZone: request.timeZone } : {}),
    };
    const card = await this.#http.request<Schemas['Card']>(
      underWorkspace('/boards/{boardId}/card-templates/{templateId}/instantiate'),
      { workspaceId, boardId, templateId },
      { method: 'POST', json },
    );
    return cardOf(card);
  }
}

/** A database card template from the server into the screen model. */
function boardCardTemplateOf(tpl: Schemas['BoardCardTemplate']): BoardCardTemplate {
  return {
    id: tpl.id,
    workspaceId: tpl.workspaceId,
    boardId: tpl.boardId,
    name: tpl.name,
    icon: tpl.icon,
    titlePattern: tpl.titlePattern,
    defaultProperties: tpl.defaultProperties as BoardCardTemplate['defaultProperties'],
    bodyMarkdown: tpl.bodyMarkdown,
    isDefault: tpl.isDefault,
    ...(tpl.recurrence
      ? {
          recurrence: {
            kind: tpl.recurrence.kind,
            ...(tpl.recurrence.day === undefined ? {} : { day: tpl.recurrence.day }),
            time: tpl.recurrence.time,
            tz: tpl.recurrence.tz,
          },
        }
      : {}),
    ...(tpl.nextRunAt === undefined ? {} : { nextRunAt: tpl.nextRunAt }),
    ...(tpl.skipped ? { skipped: { at: tpl.skipped.at, reason: tpl.skipped.reason } } : {}),
    createdBy: tpl.createdBy,
    createdAt: tpl.createdAt,
    updatedAt: tpl.updatedAt,
  };
}
