/**
 * Container and archive operations for `MemoryBackend` (`state/memory/backend.ts`), extracted
 * to keep `MemoryBackend` within 500 lines without splitting or replacing the `MemoryBackend`
 * class. Who is in a container, and its public link, are in `container-ops-members.ts`.
 */
import {
  createBoard,
  type BoardView,
  type Container,
  type ContainerKind,
  type ContainerPatch,
} from '../../logic/wire.ts';
import type {
  BoardDraft,
  CopiedContainerOutput,
  CopyToWorkspaceInput,
  DownloadedFile,
  DownloadOptions,
  ImportOptions,
  ImportSummary,
  ViewDraft,
} from '../backend.ts';
import { applyContainerPatch } from '../patches.ts';

import { settingsOf } from './account.ts';
import { archiveOf, exportableContainers, readImportFile, summarizeImport } from './archive.ts';
import { checkArchiveCards } from './card-hierarchy.ts';
import { fileAsNew } from './categories.ts';
import {
  applyInitialMemoryMembers,
  checkInitialMemoryMembers,
  memberRole,
  reads,
} from './container-access.ts';
import {
  containerInWorld,
  memberIdsOf,
  newStoredBlock,
  tellBlocks,
  tellContainer,
  type MemoryContainerContext,
} from './container-ops-world.ts';
import { copiedBlocks, copyTitle, insertCopy } from './copies.ts';
import { checkDiariesComing } from './diary-places.ts';
import { fail } from './refuse.ts';
import { copiedTrip } from './trip-rows.ts';
import { welcomeTemplate } from './seed-templates.ts';
import { copy, inPropertyOrder, scramble, viewOf } from './shapes.ts';
import * as spaces from './spaces.ts';
import { deletion, placesOf, takeContainerBack } from './trash.ts';
import type { StoredBlock, World } from './world.ts';

export {
  addMemoryMember,
  joinMemoryContainer,
  memoryMembers,
  memoryPublicLink,
  removeMemoryMember,
  setMemoryMemberRole,
  setMemoryPublicLink,
} from './container-ops-members.ts';
export { containerInWorld, memberIdsOf, newStoredBlock, tellBlocks, tellContainer };
export type { MemoryContainerContext };

/** The boards (or the containers of another `kind`) of the workspace the reader reads, templates aside. */
export function boardsOfMemoryWorkspace(
  ctx: MemoryContainerContext,
  workspaceId: string,
  kind: ContainerKind = 'board',
): Container[] {
  const mine = [...ctx.world.containers.values()].filter(
    (b) =>
      b.workspaceId === workspaceId &&
      !b.isTemplate &&
      b.kind === kind &&
      reads(ctx.world, ctx.userId, b.id),
  );
  return scramble(mine).map(copy);
}

export function createMemoryBoard(
  ctx: MemoryContainerContext,
  workspaceId: string,
  draft: BoardDraft,
  firstView: ViewDraft,
): { board: Container; view: BoardView } {
  const now = ctx.world.now();
  const board: Container = {
    ...createBoard(),
    id: ctx.world.newId(),
    workspaceId,
    createdBy: ctx.userId,
    modifiedBy: ctx.userId,
    visibility: draft.visibility ?? 'private',
    minimumRole: 'editor',
    title: draft.title,
    description: draft.description ?? '',
    icon: draft.icon ?? '',
    createdAt: now,
    updatedAt: now,
  };
  if (draft.scaffold && !draft.cardProperties) {
    const statusId = ctx.world.newId();
    const assigneeId = ctx.world.newId();
    const dueId = ctx.world.newId();
    const todoOpt = ctx.world.newId();
    const doingOpt = ctx.world.newId();
    const doneOpt = ctx.world.newId();
    board.cardProperties = [
      {
        id: statusId,
        name: 'Status',
        type: 'select',
        options: [
          { id: todoOpt, label: 'To do', color: 'gray' },
          { id: doingOpt, label: 'In progress', color: 'blue' },
          { id: doneOpt, label: 'Done', color: 'green' },
        ],
      },
      { id: assigneeId, name: 'Assignee', type: 'person', options: [] },
      { id: dueId, name: 'Due Date', type: 'date', options: [] },
    ];
    board.dueDatePropertyId = dueId;
    board.doneWhen = { kind: 'option', propertyId: statusId, optionIds: [doneOpt] };
  } else if (draft.cardProperties) {
    board.cardProperties = copy(draft.cardProperties);
  }
  const initial = checkInitialMemoryMembers(ctx.world, workspaceId, ctx.userId, draft.members);
  ctx.world.containers.set(board.id, board);
  applyInitialMemoryMembers(ctx.world, board, ctx.userId, initial);
  fileAsNew(ctx.world, ctx.userId, board);
  const view = newStoredBlock(ctx, board.id, '', 'view');
  view.title = firstView.title;
  const statusProp = board.cardProperties.find((prop) => prop.type === 'select');
  view.fields =
    draft.scaffold && statusProp
      ? {
          ...copy(firstView.fields),
          viewType: 'board',
          groupBy: statusProp.id,
          visibleGroups: [...statusProp.options.map((opt) => opt.id), ''],
          shownProperties: board.cardProperties
            .filter((prop) => prop.id !== statusProp.id)
            .map((prop) => prop.id),
          order: 'a0',
        }
      : copy(firstView.fields);
  ctx.world.blocks.set(view.id, view);
  tellContainer(ctx.world, board);
  tellBlocks(ctx.world, board.id, [view]);
  return { board: copy(board), view: viewOf(view) };
}

export function patchMemoryContainer(
  ctx: MemoryContainerContext,
  id: string,
  patch: ContainerPatch,
): Container {
  const board = applyContainerPatch(containerInWorld(ctx.world, id), patch);
  ctx.world.containers.set(id, board);
  board.updatedAt = ctx.world.now();
  board.modifiedBy = ctx.userId;
  tellContainer(ctx.world, board);
  return copy(board);
}

export function reorderMemoryCardProperties(
  ctx: MemoryContainerContext,
  boardId: string,
  propertyIds: string[],
): string[] {
  const current = containerInWorld(ctx.world, boardId, 'board');
  if (!['admin', 'editor'].includes(memberRole(ctx.world, ctx.userId, boardId))) {
    fail(403, 'access denied to modifying board properties');
  }
  const board = inPropertyOrder(current, propertyIds);
  board.updatedAt = ctx.world.now();
  board.modifiedBy = ctx.userId;
  ctx.world.containers.set(boardId, board);
  tellContainer(ctx.world, board);
  return [...propertyIds];
}

export function deleteMemoryContainer(ctx: MemoryContainerContext, id: string): void {
  const container = containerInWorld(ctx.world, id);
  const members = ctx.world.members.get(id) ?? [];
  const blocks = ctx.world.blocksOf(id);
  const places = placesOf(ctx.world, id);
  // Its site and its link go with it, and their addresses are free while it is in the trash.
  const site = ctx.world.publicSites.get(id);
  const link = ctx.world.publicLinks.get(id);
  ctx.world.publicSites.delete(id);
  ctx.world.publicLinks.delete(id);
  ctx.world.deletedContainers.set(id, {
    container,
    members,
    blocks,
    places,
    site,
    link,
    ...deletion(ctx),
  });
  for (const block of blocks) ctx.world.blocks.delete(block.id);
  ctx.world.containers.delete(id);
  ctx.world.members.delete(id);
  for (const categories of ctx.world.categories.values()) {
    for (const category of categories) {
      category.containerIds = category.containerIds.filter((other) => other !== id);
      category.hiddenContainerIds = category.hiddenContainerIds.filter((other) => other !== id);
    }
  }
  const userIds = members.map((member) => member.userId);
  ctx.world.tellContainer(id, { kind: 'containerDeleted', containerId: id });
  ctx.world.tellUsers(userIds, { kind: 'containerDeleted', containerId: id });
}

export function restoreMemoryContainer(ctx: MemoryContainerContext, id: string): Container {
  const board = takeContainerBack(ctx.world, ctx.userId, id);
  tellContainer(ctx.world, board);
  return copy(board);
}

function insertMemoryContainer(
  ctx: MemoryContainerContext,
  source: Container,
  blocks: readonly StoredBlock[],
  workspaceId: string,
  schedule?: { startDate: string; targetDate: string; studyDays: number },
): Container {
  const board = insertCopy(ctx.world, ctx.userId, { source, blocks, workspaceId, schedule });
  tellContainer(ctx.world, board);
  return copy(board);
}

export function duplicateMemoryContainer(
  ctx: MemoryContainerContext,
  id: string,
  asTemplate: boolean,
  to: string,
): Container {
  const source = containerInWorld(ctx.world, id);
  if (source.kind === 'diary') fail(404, 'no board');
  if (source.kind === 'wiki' && asTemplate) fail(400, 'a wiki is no template');
  if (!source.isTemplate && !memberIdsOf(ctx.world, id).includes(ctx.userId)) {
    fail(403, 'access denied to copy board');
  }
  if (source.isBuiltin !== true && source.workspaceId !== to) fail(404, 'no board');
  const title = copyTitle(source, asTemplate, settingsOf(ctx.world, ctx.userId).language);
  const blocks = copiedBlocks(ctx.world, source);
  const made = insertMemoryContainer(ctx, { ...source, isTemplate: asTemplate, title }, blocks, to);
  copyTripPlan(ctx.world, source, made);
  return made;
}

/** A trip's copy takes its plan with it, as the server's does: a copy without one would not open. */
function copyTripPlan(world: World, source: Container, made: Container): void {
  const plan = world.trips.get(source.id);
  if (source.kind !== 'trip' || !plan) return;
  const personal = [...world.ownSpaces.values()].some((space) => space.id === made.workspaceId);
  world.trips.set(made.id, copiedTrip(plan, made.id, personal));
}

export function copyMemoryContainerToWorkspace(
  ctx: MemoryContainerContext,
  id: string,
  request: CopyToWorkspaceInput,
): CopiedContainerOutput {
  const source = containerInWorld(ctx.world, id);
  if (source.kind === 'diary') fail(404, 'no board');
  spaces.checkWorkspace(ctx.world, ctx.userId, request.targetWorkspaceId);
  if (!memberIdsOf(ctx.world, id).includes(ctx.userId)) {
    fail(403, 'access denied to copy board');
  }
  if (source.workspaceId !== request.targetWorkspaceId && !ctx.world.allowCopyOut) {
    fail(403, 'copying out of this organization is disabled', { reason: 'copy_out_disabled' });
  }
  const title =
    request.title?.trim() || copyTitle(source, false, settingsOf(ctx.world, ctx.userId).language);
  const blocks = copiedBlocks(ctx.world, source);
  const container = insertMemoryContainer(
    ctx,
    { ...source, isTemplate: false, visibility: 'private', title },
    blocks,
    request.targetWorkspaceId,
  );
  copyTripPlan(ctx.world, source, container);
  return { container, missingFilesCount: 0 };
}

export function onboardMemoryWorkspace(ctx: MemoryContainerContext, workspaceId: string): string {
  const welcome = welcomeTemplate(ctx.world, ctx.userId) ?? fail(404, 'no welcome board');
  const blocks = copiedBlocks(ctx.world, welcome);
  return insertMemoryContainer(ctx, { ...welcome, isTemplate: false }, blocks, workspaceId).id;
}

export function exportMemoryContainer(
  ctx: MemoryContainerContext,
  id: string,
  options?: DownloadOptions,
): DownloadedFile {
  const board = containerInWorld(ctx.world, id);
  if (!memberIdsOf(ctx.world, id).includes(ctx.userId)) fail(403, 'not a member of the board');
  return archiveOf(ctx.world, [board], options);
}

export function exportMemoryWorkspace(
  ctx: MemoryContainerContext,
  workspaceId: string,
  options?: DownloadOptions,
): DownloadedFile {
  spaces.checkWorkspace(ctx.world, ctx.userId, workspaceId);
  return archiveOf(ctx.world, exportableContainers(ctx.world, workspaceId, ctx.userId), options);
}

export async function importMemoryArchive(
  ctx: MemoryContainerContext,
  workspaceId: string,
  file: File,
  options?: ImportOptions,
): Promise<ImportSummary> {
  spaces.checkWorkspace(ctx.world, ctx.userId, workspaceId);
  const format = options?.format ?? 'fvoci';
  const { containers, blocks, schedules, skipped } = await readImportFile(
    file,
    format,
    workspaceId,
  );
  options?.onProgress?.({ sentBytes: file.size, totalBytes: file.size });
  checkDiariesComing(ctx.world, ctx.userId, workspaceId, { containers, blocks });
  checkArchiveCards(containers, blocks);
  const insertedBlocks: StoredBlock[] = [];
  const created = containers.map((board) => {
    const own = blocks.filter((b) => b.containerId === board.id);
    insertedBlocks.push(...own);
    return insertMemoryContainer(ctx, board, own, workspaceId, schedules.get(board.id));
  });
  return summarizeImport(format, created, insertedBlocks, skipped);
}
