/**
 * In-memory appearances and SSRF-safe bookmark unfurl stub for unit tests,
 * Storybook, and standalone mode. Enforces container read/edit permissions,
 * `<= 5 MiB` raster cover validation, and 0% `Diary` / personal-space egress.
 */
import {
  ACCEPTED_COVER_MIMES,
  COVER_PRESETS,
  defaultAppearance,
  MAX_COVER_BYTES,
  type AppearanceTargetKind,
  type CoverMime,
  type CoverPreset,
  type PageAppearance,
  type PutAppearanceInput,
  type UnfurledBookmark,
} from '../../logic/appearance.ts';
import type { PageAppearancesApi } from '../appearance-types.ts';

import { memoryPermissionsOf, reads } from './container-access.ts';
import { fail } from './refuse.ts';
import { copy } from './shapes.ts';
import { checkWorkspace, ownSpaceOf } from './spaces.ts';
import type { World } from './world.ts';

interface StoredAppearance {
  row: PageAppearance;
  blobUrl?: string;
}

const stores = new WeakMap<World, Map<string, StoredAppearance>>();

function storeOf(world: World): Map<string, StoredAppearance> {
  let map = stores.get(world);
  if (!map) {
    map = new Map();
    stores.set(world, map);
  }
  return map;
}

const keyOf = (workspaceId: string, targetKind: AppearanceTargetKind, targetId: string): string =>
  `${workspaceId}:${targetKind}:${targetId}`;

function sniffCoverMime(bytes: Uint8Array): CoverMime | undefined {
  if (
    bytes.length >= 8 &&
    bytes[0] === 0x89 &&
    bytes[1] === 0x50 &&
    bytes[2] === 0x4e &&
    bytes[3] === 0x47
  ) {
    return 'image/png';
  }
  if (bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) {
    return 'image/jpeg';
  }
  if (
    bytes.length >= 6 &&
    bytes[0] === 0x47 &&
    bytes[1] === 0x49 &&
    bytes[2] === 0x46 &&
    bytes[3] === 0x38
  ) {
    return 'image/gif';
  }
  if (
    bytes.length >= 12 &&
    bytes[0] === 0x52 &&
    bytes[1] === 0x49 &&
    bytes[2] === 0x46 &&
    bytes[3] === 0x46 &&
    bytes[8] === 0x57 &&
    bytes[9] === 0x45 &&
    bytes[10] === 0x42 &&
    bytes[11] === 0x50
  ) {
    return 'image/webp';
  }
  if (
    bytes.length >= 12 &&
    bytes[4] === 0x66 &&
    bytes[5] === 0x74 &&
    bytes[6] === 0x79 &&
    bytes[7] === 0x70 &&
    bytes[8] === 0x61 &&
    bytes[9] === 0x76 &&
    bytes[10] === 0x69 &&
    (bytes[11] === 0x66 || bytes[11] === 0x73)
  ) {
    return 'image/avif';
  }
  return undefined;
}

function resolveContainerId(
  world: World,
  workspaceId: string,
  targetKind: AppearanceTargetKind,
  targetId: string,
): string {
  if (targetKind === 'container') {
    const container = world.containers.get(targetId);
    if (container?.workspaceId !== workspaceId) fail(404, 'no such appearance target');
    return container.id;
  }
  const block = world.blocks.get(targetId);
  if (!block) fail(404, 'no such appearance target');
  const container = world.containers.get(block.containerId);
  if (container?.workspaceId !== workspaceId) fail(404, 'no such appearance target');
  return container.id;
}

export class MemoryPageAppearances implements PageAppearancesApi {
  readonly #world: World;
  readonly #userId: string;
  readonly #gate: () => Promise<void>;

  constructor(world: World, userId: string, gate: () => Promise<void>) {
    this.#world = world;
    this.#userId = userId;
    this.#gate = gate;
  }

  #requireRead(workspaceId: string, targetKind: AppearanceTargetKind, targetId: string): string {
    checkWorkspace(this.#world, this.#userId, workspaceId);
    const containerId = resolveContainerId(this.#world, workspaceId, targetKind, targetId);
    if (!reads(this.#world, this.#userId, containerId)) fail(404, 'no such appearance target');
    return containerId;
  }

  #requireEdit(workspaceId: string, targetKind: AppearanceTargetKind, targetId: string): string {
    const containerId = this.#requireRead(workspaceId, targetKind, targetId);
    const perms = memoryPermissionsOf(this.#world, this.#userId, containerId);
    if (!perms.canEdit) fail(403, 'cannot edit container');
    return containerId;
  }

  async get(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
  ): Promise<PageAppearance> {
    await this.#gate();
    this.#requireRead(workspaceId, targetKind, targetId);
    const hit = storeOf(this.#world).get(keyOf(workspaceId, targetKind, targetId));
    return copy(hit?.row ?? defaultAppearance(workspaceId, targetKind, targetId));
  }

  async put(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
    input: PutAppearanceInput,
  ): Promise<PageAppearance> {
    await this.#gate();
    this.#requireEdit(workspaceId, targetKind, targetId);
    const map = storeOf(this.#world);
    const key = keyOf(workspaceId, targetKind, targetId);
    const prev = map.get(key);
    const cur = prev?.row ?? defaultAppearance(workspaceId, targetKind, targetId);

    const icon =
      input.icon === undefined
        ? cur.icon
        : input.icon === null || input.icon.trim() === ''
          ? null
          : input.icon.trim();
    if (icon !== null && Array.from(icon).length > 32) {
      fail(400, 'icon exceeds 32 characters');
    }

    const coverPosition = input.coverPosition ?? cur.coverPosition;
    if (!Number.isInteger(coverPosition) || coverPosition < 0 || coverPosition > 100) {
      fail(400, 'coverPosition must be between 0 and 100');
    }

    const coverKind = input.coverKind ?? cur.coverKind;
    let coverPreset: CoverPreset | null = null;
    let coverMime: CoverMime | null = null;
    let blobUrl: string | undefined;

    if (coverKind === 'gradient') {
      const candidate = input.coverPreset ?? cur.coverPreset;
      if (!candidate || !(COVER_PRESETS as readonly string[]).includes(candidate)) {
        fail(400, 'gradient cover requires a valid coverPreset');
      }
      coverPreset = candidate;
    } else if (coverKind === 'blob') {
      if (!prev?.blobUrl || !cur.coverMime) {
        fail(400, 'upload a cover image first');
      }
      coverMime = cur.coverMime;
      blobUrl = prev.blobUrl;
    }

    if (prev?.blobUrl && prev.blobUrl !== blobUrl) {
      URL.revokeObjectURL(prev.blobUrl);
    }

    if (icon === null && coverKind === 'none') {
      map.delete(key);
      return defaultAppearance(workspaceId, targetKind, targetId);
    }

    const row: PageAppearance = {
      workspaceId,
      targetKind,
      targetId,
      icon,
      coverKind,
      coverPreset,
      coverMime,
      coverPosition,
      updatedAt: this.#world.now(),
    };
    map.set(key, { row, blobUrl });
    return copy(row);
  }

  async remove(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
  ): Promise<void> {
    await this.#gate();
    this.#requireEdit(workspaceId, targetKind, targetId);
    const map = storeOf(this.#world);
    const key = keyOf(workspaceId, targetKind, targetId);
    const prev = map.get(key);
    if (prev?.blobUrl) URL.revokeObjectURL(prev.blobUrl);
    map.delete(key);
  }

  async uploadCover(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
    file: File,
  ): Promise<PageAppearance> {
    await this.#gate();
    this.#requireEdit(workspaceId, targetKind, targetId);
    if (file.size === 0 || file.size > MAX_COVER_BYTES) {
      fail(file.size === 0 ? 400 : 413, 'cover image must be between 1 B and 5 MiB');
    }
    const head = new Uint8Array(await file.slice(0, 32).arrayBuffer());
    const mime =
      sniffCoverMime(head) ??
      ((ACCEPTED_COVER_MIMES as readonly string[]).includes(file.type)
        ? (file.type as CoverMime)
        : undefined);
    if (!mime) {
      fail(400, 'unsupported cover image format');
    }
    const map = storeOf(this.#world);
    const key = keyOf(workspaceId, targetKind, targetId);
    const prev = map.get(key);
    if (prev?.blobUrl) URL.revokeObjectURL(prev.blobUrl);
    const blobUrl = URL.createObjectURL(new Blob([file], { type: mime }));
    const row: PageAppearance = {
      workspaceId,
      targetKind,
      targetId,
      icon: prev?.row.icon ?? null,
      coverKind: 'blob',
      coverPreset: null,
      coverMime: mime,
      coverPosition: prev?.row.coverPosition ?? 50,
      updatedAt: this.#world.now(),
    };
    map.set(key, { row, blobUrl });
    return copy(row);
  }

  coverUrl(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
  ): string | undefined {
    checkWorkspace(this.#world, this.#userId, workspaceId);
    const containerId = resolveContainerId(this.#world, workspaceId, targetKind, targetId);
    if (!reads(this.#world, this.#userId, containerId)) return undefined;
    return storeOf(this.#world).get(keyOf(workspaceId, targetKind, targetId))?.blobUrl;
  }

  async unfurlBookmark(
    workspaceId: string,
    url: string,
    containerId?: string,
  ): Promise<UnfurledBookmark> {
    await this.#gate();
    checkWorkspace(this.#world, this.#userId, workspaceId);
    const own = ownSpaceOf(this.#world, this.#userId);
    if (workspaceId === own.id) {
      fail(403, 'outbound bookmark unfurl is disabled in personal spaces', {
        reason: 'bookmark_egress_disabled',
      });
    }
    if (containerId !== undefined) {
      const container = this.#world.containers.get(containerId);
      if (
        container?.workspaceId !== workspaceId ||
        !reads(this.#world, this.#userId, containerId)
      ) {
        fail(404, 'no such container');
      }
      if (container.kind === 'diary') {
        fail(403, 'outbound bookmark unfurl is disabled in diaries', {
          reason: 'bookmark_egress_disabled',
        });
      }
    }
    let parsed: URL;
    try {
      parsed = new URL(url.trim());
    } catch {
      fail(400, 'invalid bookmark url');
    }
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
      fail(400, 'bookmark url must use http or https');
    }
    const domain = parsed.hostname.replace(/^www\./i, '').toLowerCase();
    if (
      !domain ||
      domain === 'localhost' ||
      domain.endsWith('.local') ||
      /^(?:127\.|10\.|169\.254\.|192\.168\.|0\.)/.test(domain)
    ) {
      fail(400, 'private or loopback bookmark target refused', {
        reason: 'bookmark_target_refused',
      });
    }
    const cleanPath = decodeURIComponent(parsed.pathname.replace(/^\/+|\/+$/g, ''));
    const slug = cleanPath.split('/').at(-1)?.replace(/[-_]+/g, ' ').trim();
    return {
      url: parsed.toString(),
      domain,
      title: slug ? `${slug} — ${domain}` : domain,
      description: `Preview of ${parsed.hostname}${parsed.pathname}`,
      siteName: domain,
    };
  }
}
