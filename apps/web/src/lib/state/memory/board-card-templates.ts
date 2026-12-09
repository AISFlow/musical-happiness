/**
 * In-memory implementation of `BoardCardTemplates` for tests and standalone mode.
 */
import { formatCardKey } from '../../logic/card-numbers.ts';
import { renderCardTemplateTitle } from '../../logic/card-template-pattern.ts';
import type { CardSummary } from '../backend-model.ts';
import type {
  BoardCardTemplate,
  BoardCardTemplatePatch,
  BoardCardTemplates,
  InstantiateCardTemplateRequest,
  NewBoardCardTemplate,
} from '../board-card-template-types.ts';

import * as blockOps from './block-ops.ts';
import { memberRole, reads } from './container-access.ts';
import { containerInWorld } from './container-ops.ts';
import { fail } from './refuse.ts';
import { copy } from './shapes.ts';
import type { World } from './world.ts';

const MAX_TEMPLATES_PER_BOARD = 30;

export class MemoryBoardCardTemplates implements BoardCardTemplates {
  readonly #world: World;
  readonly #userId: string;
  readonly #gate: () => Promise<void>;

  constructor(world: World, userId: string, gate: () => Promise<void>) {
    this.#world = world;
    this.#userId = userId;
    this.#gate = gate;
  }

  #board(workspaceId: string, boardId: string) {
    const board = containerInWorld(this.#world, boardId, 'board');
    if (board.workspaceId !== workspaceId || board.isTemplate) fail(404, 'no board');
    if (!reads(this.#world, this.#userId, boardId)) fail(404, 'no board');
    return board;
  }

  #requireEdit(boardId: string): void {
    const role = memberRole(this.#world, this.#userId, boardId);
    if (role !== 'admin' && role !== 'editor') fail(403, 'access denied');
  }

  async list(workspaceId: string, boardId: string): Promise<BoardCardTemplate[]> {
    await this.#gate();
    this.#board(workspaceId, boardId);
    const items = [...this.#world.boardCardTemplates.values()]
      .filter((t) => t.boardId === boardId)
      .sort(
        (a, b) =>
          Number(b.isDefault) - Number(a.isDefault) ||
          a.createdAt - b.createdAt ||
          a.id.localeCompare(b.id),
      );
    return copy(items);
  }

  async create(
    workspaceId: string,
    boardId: string,
    draft: NewBoardCardTemplate,
  ): Promise<BoardCardTemplate> {
    await this.#gate();
    this.#board(workspaceId, boardId);
    this.#requireEdit(boardId);
    const existing = [...this.#world.boardCardTemplates.values()].filter(
      (t) => t.boardId === boardId,
    );
    if (existing.length >= MAX_TEMPLATES_PER_BOARD) fail(400, 'too many card templates');
    const name = draft.name.trim();
    if (!name) fail(400, 'name is required');
    if (draft.isDefault) {
      for (const item of existing) item.isDefault = false;
    }
    const now = this.#world.now();
    const made: BoardCardTemplate = {
      id: this.#world.newId(),
      workspaceId,
      boardId,
      name,
      icon: draft.icon ?? '',
      titlePattern: draft.titlePattern ?? '',
      defaultProperties: copy(draft.defaultProperties ?? {}),
      bodyMarkdown: draft.bodyMarkdown ?? '',
      isDefault: draft.isDefault ?? false,
      ...(draft.recurrence ? { recurrence: copy(draft.recurrence), nextRunAt: now + 60_000 } : {}),
      createdBy: this.#userId,
      createdAt: now,
      updatedAt: now,
    };
    this.#world.boardCardTemplates.set(made.id, made);
    return copy(made);
  }

  async update(
    workspaceId: string,
    boardId: string,
    templateId: string,
    patch: BoardCardTemplatePatch,
  ): Promise<BoardCardTemplate> {
    await this.#gate();
    this.#board(workspaceId, boardId);
    this.#requireEdit(boardId);
    const current = this.#world.boardCardTemplates.get(templateId);
    if (current?.boardId !== boardId) fail(404, 'no card template');
    if (patch.isDefault) {
      for (const item of this.#world.boardCardTemplates.values()) {
        if (item.boardId === boardId && item.id !== templateId) item.isDefault = false;
      }
    }
    const now = this.#world.now();
    const updated: BoardCardTemplate = {
      ...current,
      ...(patch.name !== undefined ? { name: patch.name.trim() } : {}),
      ...(patch.icon !== undefined ? { icon: patch.icon } : {}),
      ...(patch.titlePattern !== undefined ? { titlePattern: patch.titlePattern } : {}),
      ...(patch.defaultProperties !== undefined
        ? { defaultProperties: copy(patch.defaultProperties) }
        : {}),
      ...(patch.bodyMarkdown !== undefined ? { bodyMarkdown: patch.bodyMarkdown } : {}),
      ...(patch.isDefault !== undefined ? { isDefault: patch.isDefault } : {}),
      // Whoever saves the template is its author, and its last skipped run is told no more.
      createdBy: this.#userId,
      updatedAt: now,
    };
    delete updated.skipped;
    if (patch.recurrence === null) {
      delete updated.recurrence;
      delete updated.nextRunAt;
    } else if (patch.recurrence !== undefined) {
      updated.recurrence = copy(patch.recurrence);
      updated.nextRunAt = now + 60_000;
    }
    this.#world.boardCardTemplates.set(templateId, updated);
    return copy(updated);
  }

  async remove(workspaceId: string, boardId: string, templateId: string): Promise<void> {
    await this.#gate();
    this.#board(workspaceId, boardId);
    this.#requireEdit(boardId);
    const current = this.#world.boardCardTemplates.get(templateId);
    if (current?.boardId !== boardId) fail(404, 'no card template');
    this.#world.boardCardTemplates.delete(templateId);
  }

  async instantiate(
    workspaceId: string,
    boardId: string,
    templateId: string,
    request?: InstantiateCardTemplateRequest,
  ): Promise<CardSummary> {
    await this.#gate();
    const board = this.#board(workspaceId, boardId);
    this.#requireEdit(boardId);
    const tpl = this.#world.boardCardTemplates.get(templateId);
    if (tpl?.boardId !== boardId) fail(404, 'no card template');
    const title =
      request?.title ??
      renderCardTemplateTitle(
        tpl.titlePattern,
        tpl.name,
        new Date(this.#world.now()),
        request?.timeZone ?? tpl.recurrence?.tz,
      );
    const properties = { ...copy(tpl.defaultProperties), ...copy(request?.properties ?? {}) };
    const body = tpl.bodyMarkdown.trim()
      ? {
          type: 'doc' as const,
          content: tpl.bodyMarkdown.split('\n').map((line) => ({
            type: 'paragraph' as const,
            content: line ? [{ type: 'text' as const, text: line }] : [],
          })),
        }
      : null;
    const card = blockOps.createMemoryCard({ world: this.#world, userId: this.#userId }, boardId, {
      title,
      icon: tpl.icon,
      properties,
      body,
      ...(request?.parentId ? { parentId: request.parentId } : {}),
    });
    const key = formatCardKey(board.cardIdPrefix, card.number);
    return key ? { ...card, cardKey: key } : card;
  }
}
