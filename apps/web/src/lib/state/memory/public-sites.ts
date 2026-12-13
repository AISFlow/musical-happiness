/**
 * The sites of boards and wikis in the memory backend, held to the rules the server
 * holds them to: a board or a wiki only, of a shared workspace, never of one's own
 * space; an address of the right shape that no other site has; a title and a
 * description trimmed, no longer than the server keeps and without a control character.
 */
import type { Container } from '../../logic/wire.ts';
import {
  NO_SITE,
  SITE_DESCRIPTION_MAX,
  SITE_TITLE_MAX,
  slugProblem,
  type PublicSite,
} from '../public-site.ts';

import { containerInWorld, type MemoryContainerContext } from './container-ops.ts';
import { fail } from './refuse.ts';
import { copy } from './shapes.ts';

/** Characters as the server counts them: code points (Rust's `chars().count()`). */
function charCount(text: string): number {
  let count = 0;
  for (const _ of text) count += 1;
  return count;
}

function publishable(ctx: MemoryContainerContext, id: string): Container {
  const container = containerInWorld(ctx.world, id, 'shared');
  if (container.kind !== 'board' && container.kind !== 'wiki') fail(404, 'no board');
  return container;
}

/** The site of a board or a wiki: one never published is off, with no address. */
export function memoryPublicSite(ctx: MemoryContainerContext, id: string): PublicSite {
  publishable(ctx, id);
  return copy(ctx.world.publicSites.get(id) ?? NO_SITE);
}

export function setMemoryPublicSite(
  ctx: MemoryContainerContext,
  id: string,
  asked: PublicSite,
): PublicSite {
  const container = publishable(ctx, id);
  if ([...ctx.world.ownSpaces.values()].some((own) => own.id === container.workspaceId)) {
    fail(403, 'the boards and wikis of your own space are not published');
  }
  const problem = slugProblem(asked.slug);
  if (problem !== undefined) fail(400, `the address is ${problem}`, { field: 'slug' });
  // Trimmed, and refused with a control character, as the server's `PublicSite::validate`.
  const siteTitle = asked.siteTitle.trim();
  const site: PublicSite = { ...asked, siteTitle, siteDescription: asked.siteDescription.trim() };
  for (const field of ['siteTitle', 'siteDescription'] as const) {
    if (/\p{Cc}/u.test(site[field])) {
      fail(400, `${field} holds a control character`, { field, reason: 'invalid_characters' });
    }
  }
  if (charCount(site.siteTitle) > SITE_TITLE_MAX) {
    fail(400, 'the title is too long', { field: 'siteTitle', limit: SITE_TITLE_MAX });
  }
  if (charCount(site.siteDescription) > SITE_DESCRIPTION_MAX) {
    const limit = SITE_DESCRIPTION_MAX;
    fail(400, 'the description is too long', { field: 'siteDescription', limit });
  }
  for (const [other, kept] of ctx.world.publicSites) {
    if (other !== id && kept.slug === site.slug) {
      fail(409, 'another site has the address', { reason: 'slug_taken' });
    }
  }
  const kept: PublicSite = { ...NO_SITE, ...site, updatedAt: ctx.world.now() };
  ctx.world.publicSites.set(id, kept);
  return copy(kept);
}

/** Takes the site down and frees its address; a board or wiki without one is left as it is. */
export function deleteMemoryPublicSite(ctx: MemoryContainerContext, id: string): void {
  publishable(ctx, id);
  ctx.world.publicSites.delete(id);
}
