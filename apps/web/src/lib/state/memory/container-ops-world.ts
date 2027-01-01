/**
 * The containers of the world in memory as its operations (`container-ops.ts`) find them,
 * add a block to one, and tell those who watch it.
 */
import type { Container, ContainerKind } from '../../logic/wire.ts';

import { fail } from './refuse.ts';
import { copy, wireOf } from './shapes.ts';
import type { StoredBlock, World } from './world.ts';

export interface MemoryContainerContext {
  readonly world: World;
  readonly userId: string;
}

export function containerInWorld(
  world: World,
  containerId: string,
  kind: ContainerKind | 'any' | 'shared' = 'any',
): Container {
  const board = world.containers.get(containerId);
  const found = board?.kind ?? 'board';
  const ok = kind === 'any' || (kind === 'shared' && found !== 'diary') || found === kind;
  return board && ok ? board : fail(404, 'no board');
}

export function memberIdsOf(world: World, containerId: string): string[] {
  return (world.members.get(containerId) ?? []).map((member) => member.userId);
}

export function tellContainer(world: World, board: Container): void {
  world.tellContainer(board.id, { kind: 'container', container: copy(board) });
  world.tellUsers(memberIdsOf(world, board.id), { kind: 'container', container: copy(board) });
}

export function tellBlocks(world: World, id: string, blocks: readonly StoredBlock[]): void {
  world.tellContainer(id, { kind: 'blocks', containerId: id, blocks: blocks.map(wireOf) });
}

export function newStoredBlock(
  ctx: MemoryContainerContext,
  boardId: string,
  parentId: string,
  type: StoredBlock['type'],
): StoredBlock {
  const now = ctx.world.now();
  return {
    id: ctx.world.newId(),
    containerId: boardId,
    parentId,
    createdBy: ctx.userId,
    modifiedBy: ctx.userId,
    type,
    title: '',
    fields: {},
    createdAt: now,
    updatedAt: now,
  };
}
