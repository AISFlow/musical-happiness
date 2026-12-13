/**
 * The members, the public link and the site of a board or wiki, and the reader's
 * sidebar categories, for `MemoryBackend` (`state/memory/backend.ts`).
 */
import type { ContainerMember } from '../../logic/wire.ts';
import type { PublicSite } from '../public-site.ts';
import type {
  Category,
  CategoryDraft,
  CategoryPatch,
  ContainerRole,
  PublicLink,
  PublicLinkChange,
} from '../backend.ts';

import { MemoryBoardBackend } from './backend-board.ts';
import { MemoryCategories } from './categories.ts';
import * as containerOps from './container-ops.ts';
import { deleteMemoryPublicSite, memoryPublicSite, setMemoryPublicSite } from './public-sites.ts';

export class MemoryMemberBackend extends MemoryBoardBackend {
  readonly #categories = new MemoryCategories(this, (method, workspaceId) =>
    this.gateWorkspace(method, workspaceId),
  );

  async joinContainer(id: string): Promise<ContainerMember> {
    await this.gate('joinContainer');
    return containerOps.joinMemoryContainer(this, id);
  }
  /** The reader's own membership ends, as another admin's taking them off would end it. */
  async leaveContainer(id: string): Promise<void> {
    await this.gate('leaveContainer');
    containerOps.removeMemoryMember(this, id, this.userId);
  }
  async members(id: string): Promise<ContainerMember[]> {
    await this.gate('members');
    return containerOps.memoryMembers(this, id);
  }
  async addMember(id: string, userId: string, role: ContainerRole): Promise<ContainerMember> {
    await this.gate('addMember');
    return containerOps.addMemoryMember(this, id, userId, role);
  }
  async setMemberRole(id: string, userId: string, role: ContainerRole): Promise<ContainerMember> {
    await this.gate('setMemberRole');
    return containerOps.setMemoryMemberRole(this, id, userId, role);
  }
  async removeMember(id: string, userId: string): Promise<void> {
    await this.gate('removeMember');
    containerOps.removeMemoryMember(this, id, userId);
  }
  async publicLink(id: string): Promise<PublicLink> {
    await this.gate('publicLink');
    return containerOps.memoryPublicLink(this, id);
  }
  async setPublicLink(id: string, change: PublicLinkChange): Promise<PublicLink> {
    await this.gate('setPublicLink');
    return containerOps.setMemoryPublicLink(this, id, change);
  }
  async publicSite(id: string): Promise<PublicSite> {
    await this.gate('publicSite');
    return memoryPublicSite(this, id);
  }
  async setPublicSite(id: string, site: PublicSite): Promise<PublicSite> {
    await this.gate('setPublicSite');
    return setMemoryPublicSite(this, id, site);
  }
  async deletePublicSite(id: string): Promise<void> {
    await this.gate('deletePublicSite');
    deleteMemoryPublicSite(this, id);
  }

  categories(workspaceId: string): Promise<Category[]> {
    return this.#categories.categories(workspaceId);
  }
  createCategory(workspaceId: string, draft: CategoryDraft): Promise<Category> {
    return this.#categories.createCategory(workspaceId, draft);
  }
  patchCategory(workspaceId: string, categoryId: string, patch: CategoryPatch): Promise<Category> {
    return this.#categories.patchCategory(workspaceId, categoryId, patch);
  }
  deleteCategory(workspaceId: string, categoryId: string): Promise<void> {
    return this.#categories.deleteCategory(workspaceId, categoryId);
  }
  reorderCategories(workspaceId: string, categoryIds: string[]): Promise<void> {
    return this.#categories.reorderCategories(workspaceId, categoryIds);
  }
  reorderCategoryContainers(w: string, categoryId: string, ids: string[]): Promise<string[]> {
    return this.#categories.reorderCategoryContainers(w, categoryId, ids);
  }
  moveContainerToCategory(w: string, id: string, c: string, index: number): Promise<void> {
    return this.#categories.moveContainerToCategory(w, id, c, index);
  }
  setContainerHidden(w: string, c: string, id: string, hidden: boolean): Promise<void> {
    return this.#categories.setContainerHidden(w, c, id, hidden);
  }
}
