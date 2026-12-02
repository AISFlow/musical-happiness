/**
 * `previewSpreadsheet`, `importSpreadsheetBoard` and `importSpreadsheetCards`
 * of the memory backend, as the server answers them: a preview writes
 * nothing; a new board is private to its maker, with a table and, by its
 * first select, a kanban; rows added to a board go after its last card, with
 * what properties and options they name, all or none.
 */
import { createBoardView, type Container } from '../../logic/wire.ts';
import type {
  SpreadsheetBoardImported,
  SpreadsheetCardsImported,
  SpreadsheetImportOptions,
  SpreadsheetImports,
  SpreadsheetPreview,
} from '../spreadsheet-import-types.ts';

import { settingsOf } from './account.ts';
import { noteCardMade } from './card-activity.ts';
import { storeNewCard } from './card-hierarchy.ts';
import {
  containerInWorld,
  createMemoryBoard,
  newStoredBlock,
  tellBlocks,
  tellContainer,
  type MemoryContainerContext,
} from './container-ops.ts';
import { checkWorkspace } from './spaces.ts';
import { layoutOf, planCards, previewOf, type CardsPlan } from './spreadsheet-plan.ts';
import { fileStem, readGrid } from './spreadsheet-read.ts';
import { mayManageCards } from './trash.ts';
import type { StoredBlock } from './world.ts';

async function bytesOf(file: File): Promise<Uint8Array> {
  return new Uint8Array(await file.arrayBuffer());
}

/** Whether the reader reads Korean: as the server, by their language, else by the browser's. */
function readsKorean(ctx: MemoryContainerContext): boolean {
  const { language } = settingsOf(ctx.world, ctx.userId);
  if (language !== 'auto') return language === 'ko';
  const browser = globalThis.navigator as Navigator | undefined;
  return browser?.language.toLowerCase().startsWith('ko') ?? false;
}

export class MemorySpreadsheetImports implements SpreadsheetImports {
  readonly #ctx: MemoryContainerContext;
  readonly #gate: () => Promise<void>;

  constructor(ctx: MemoryContainerContext, gate: () => Promise<void>) {
    this.#ctx = ctx;
    this.#gate = gate;
  }

  async previewSpreadsheet(
    workspaceId: string,
    file: File,
    request: { readonly sheet?: string; readonly boardId?: string } = {},
  ): Promise<SpreadsheetPreview> {
    await this.#gate();
    if (request.boardId)
      mayManageCards(
        this.#ctx.world,
        this.#ctx.userId,
        request.boardId,
        'access denied to import cards',
      );
    else checkWorkspace(this.#ctx.world, this.#ctx.userId, workspaceId);
    const grid = await readGrid(file.name, await bytesOf(file), request.sheet);
    return previewOf(grid, file.name);
  }

  async importSpreadsheetBoard(
    workspaceId: string,
    file: File,
    options: SpreadsheetImportOptions = {},
  ): Promise<SpreadsheetBoardImported> {
    await this.#gate();
    const { world } = this.#ctx;
    checkWorkspace(world, this.#ctx.userId, workspaceId);
    const grid = await readGrid(file.name, await bytesOf(file), options.sheet);
    const plan = planCards(
      grid,
      layoutOf(grid, options.columns, undefined),
      [],
      () => world.newId(),
      true,
    );
    const title = options.boardTitle?.trim() || fileStem(file.name) || grid.selectedSheet;
    const shown = plan.cardProperties.map((property) => property.id);
    const korean = readsKorean(this.#ctx);
    const table = createBoardView().fields;
    Object.assign(table, { viewType: 'table', shownProperties: shown, order: 'a0' });
    const { board, view } = createMemoryBoard(
      this.#ctx,
      workspaceId,
      { title, visibility: 'private', cardProperties: plan.cardProperties },
      { title: korean ? '표' : 'Table', fields: table },
    );
    const group = plan.cardProperties.find((property) => property.type === 'select');
    if (group) {
      const kanban = newStoredBlock(this.#ctx, board.id, '', 'view');
      kanban.title = korean ? '보드' : 'Board';
      kanban.fields = {
        ...createBoardView().fields,
        viewType: 'board',
        groupBy: group.id,
        visibleGroups: group.options.map((option) => option.id),
        hiddenGroups: [''],
        shownProperties: shown.filter((id) => id !== group.id),
        order: 'a1',
      };
      world.blocks.set(kanban.id, kanban);
      tellBlocks(world, board.id, [kanban]);
    }
    const made = this.#addCards(containerInWorld(world, board.id, 'board'), plan);
    return { ...this.#answer(board.id, plan, made), viewId: view.id };
  }

  async importSpreadsheetCards(
    boardId: string,
    file: File,
    options: SpreadsheetImportOptions = {},
  ): Promise<SpreadsheetCardsImported> {
    await this.#gate();
    const { world, userId } = this.#ctx;
    mayManageCards(world, userId, boardId, 'access denied to import cards');
    const board = containerInWorld(world, boardId, 'board');
    const grid = await readGrid(file.name, await bytesOf(file), options.sheet);
    const plan = planCards(
      grid,
      layoutOf(grid, options.columns, board.cardProperties),
      board.cardProperties,
      () => world.newId(),
      true,
    );
    const changed = JSON.stringify(plan.cardProperties) !== JSON.stringify(board.cardProperties);
    if (changed) {
      board.cardProperties = plan.cardProperties;
      board.updatedAt = world.now();
      tellContainer(world, board);
    }
    const made = this.#addCards(board, plan);
    return { ...this.#answer(boardId, plan, made), addedPropertyIds: plan.addedPropertyIds };
  }

  #addCards(board: Container, plan: CardsPlan): StoredBlock[] {
    const made = plan.cards.map((card) => {
      const block = newStoredBlock(this.#ctx, board.id, '', 'card');
      const stored = storeNewCard(this.#ctx.world, board, block, {
        title: card.title,
        properties: card.properties as never,
        body: card.body,
        quiet: true,
      });
      noteCardMade(this.#ctx.world, stored, this.#ctx.userId);
      return stored;
    });
    if (made.length > 0) tellBlocks(this.#ctx.world, board.id, made);
    return made;
  }

  #answer(boardId: string, plan: CardsPlan, made: readonly StoredBlock[]) {
    const board = containerInWorld(this.#ctx.world, boardId, 'board');
    return {
      board: structuredClone(board),
      boardId,
      createdCardIds: made.map((card) => card.id),
      importedCount: made.length,
      skippedEmptyRows: plan.skippedEmptyRows,
      warnings: plan.warnings,
    };
  }
}
