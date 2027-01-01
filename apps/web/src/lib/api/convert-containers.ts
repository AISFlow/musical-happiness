/**
 * The containers of the server (boards, wikis, diaries, courses) and who is in them, as
 * the screens have them, and a new board and a change as the server takes them; the other
 * shapes are in `convert.ts`.
 */
import type { Container, ContainerMember, ContainerPatch } from '../logic/wire.ts';
import {
  BackendError,
  refusedMember,
  type BoardDraft,
  type ContainerRead,
  type InitialContainerMembers,
  type ViewDraft,
} from '../state/backend.ts';

import type { Schemas } from './convert.ts';

function doneWhenOf(raw: Schemas['Container']['doneWhen']): Container['doneWhen'] {
  if (raw === undefined) return undefined;
  if (raw === null) return null;
  if (raw.optionIds && raw.optionIds.length > 0) {
    return { kind: 'option', propertyId: raw.propertyId, optionIds: raw.optionIds };
  }
  return { kind: 'checkbox', propertyId: raw.propertyId };
}

function wireDoneWhen(rule: ContainerPatch['doneWhen']): Schemas['ContainerPatch']['doneWhen'] {
  if (rule === undefined) return undefined;
  if (rule === null) return null;
  if (rule.kind === 'option') {
    return { propertyId: rule.propertyId, optionIds: rule.optionIds };
  }
  return { propertyId: rule.propertyId, optionIds: [] };
}

export function containerOf(board: Schemas['Container']): Container {
  const doneWhen = doneWhenOf(board.doneWhen);
  return {
    id: board.id,
    workspaceId: board.workspaceId,
    createdBy: board.createdBy,
    modifiedBy: board.modifiedBy,
    visibility: board.visibility,
    kind: board.kind,
    minimumRole: board.minimumRole,
    title: board.title,
    description: board.description,
    icon: board.icon,
    showDescription: board.showDescription,
    isTemplate: board.isTemplate,
    isBuiltin: board.isBuiltin,
    templateVersion: board.templateVersion,
    properties: board.properties as Container['properties'],
    cardProperties: board.cardProperties,
    ...(board.dueDatePropertyId === undefined
      ? {}
      : { dueDatePropertyId: board.dueDatePropertyId }),
    ...(doneWhen === undefined ? {} : { doneWhen }),
    ...(board.cardIdPrefix === undefined ? {} : { cardIdPrefix: board.cardIdPrefix }),
    createdAt: board.createdAt,
    updatedAt: board.updatedAt,
    ...(board.deletedAt === undefined ? {} : { deletedAt: board.deletedAt }),
  };
}

export function containerReadOf(raw: Schemas['ContainerRead']): ContainerRead {
  return {
    ...containerOf(raw),
    permissions: raw.permissions,
    ...(raw.joinPermissions ? { joinPermissions: raw.joinPermissions } : {}),
    ...(raw.joinRole ? { joinRole: raw.joinRole } : {}),
  };
}

/** A membership. An inherited role stays separate from the direct `role`. */
export function memberOf(member: Schemas['ContainerMember']): ContainerMember {
  return {
    containerId: member.containerId,
    userId: member.userId,
    role: member.role,
    effectiveRole: member.effectiveRole,
    synthetic: member.synthetic ?? false,
    inheritedRole: member.inheritedRole ?? undefined,
  };
}

/** Serializes optional initial users/teams, omitting empty lists. */
export function wireInitialMembers(
  members?: InitialContainerMembers,
): Schemas['InitialContainerMembers'] | undefined {
  const users = members?.users?.length ? members.users : undefined;
  const teams = members?.teams?.length ? members.teams : undefined;
  return users || teams ? { ...(users ? { users } : {}), ...(teams ? { teams } : {}) } : undefined;
}

/**
 * A new board as `createBoard` takes it: with the default properties and
 * view of a scaffold, or with its properties and its first view, made with
 * it at once.
 */
export function newBoardOf(draft: BoardDraft, firstView: ViewDraft): Schemas['NewBoard'] {
  const members = wireInitialMembers(draft.members);
  const board = {
    visibility: draft.visibility ?? 'private',
    title: draft.title,
    description: draft.description ?? '',
    icon: draft.icon ?? '',
    ...(members ? { members } : {}),
  } as const;
  if (draft.scaffold) return { ...board, scaffold: true };
  return {
    ...board,
    cardProperties: draft.cardProperties ?? [],
    firstView: {
      title: firstView.title,
      viewType: firstView.fields.viewType,
      fields: firstView.fields,
    },
  };
}

/**
 * A change of a board, as `patchContainer` takes it. A minimum role the
 * contract does not have (none, or admin) is refused here as the server
 * would refuse it.
 */
export function containerPatchOf(patch: ContainerPatch): Schemas['ContainerPatch'] {
  const { minimumRole, updatedCardProperties, doneWhen, ...rest } = patch;
  if (minimumRole === '' || minimumRole === 'admin') {
    throw new BackendError(400, {
      detail: 'no such minimum role',
      errors: [refusedMember('minimumRole')],
    });
  }
  const wiredDoneWhen = wireDoneWhen(doneWhen);
  return {
    ...rest,
    ...(minimumRole === undefined ? {} : { minimumRole }),
    ...(updatedCardProperties === undefined ? {} : { updatedCardProperties }),
    ...(wiredDoneWhen === undefined ? {} : { doneWhen: wiredDoneWhen }),
  };
}
