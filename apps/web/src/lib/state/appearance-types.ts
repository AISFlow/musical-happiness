/**
 * Lazy data-boundary interface for page/container icons, cover banners, and
 * SSRF-safe bookmark metadata unfurling (`Backend.pageAppearances`).
 */
import type {
  AppearanceTargetKind,
  CoverKind,
  CoverMime,
  CoverPreset,
  PageAppearance,
  PageBannerHost,
  PutAppearanceInput,
  UnfurledBookmark,
} from '../logic/appearance.ts';

export type {
  AppearanceTargetKind,
  CoverKind,
  CoverMime,
  CoverPreset,
  PageAppearance,
  PageBannerHost,
  PutAppearanceInput,
  UnfurledBookmark,
};

export interface PageAppearancesApi {
  get(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
    signal?: AbortSignal,
  ): Promise<PageAppearance>;
  put(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
    input: PutAppearanceInput,
  ): Promise<PageAppearance>;
  remove(workspaceId: string, targetKind: AppearanceTargetKind, targetId: string): Promise<void>;
  uploadCover(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
    file: File,
  ): Promise<PageAppearance>;
  coverUrl(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
    updatedAt?: number,
  ): string | undefined;
  unfurlBookmark(workspaceId: string, url: string, containerId?: string): Promise<UnfurledBookmark>;
}

export interface PageAppearancesOfBackend {
  /** Lazily loaded on first banner render or `/북마크` unfurl (`+0 B` pre-auth boot). */
  readonly pageAppearances?: () => Promise<PageAppearancesApi>;
}
