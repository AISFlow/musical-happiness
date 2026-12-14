/**
 * Pure types, closed gradient whitelist, and defaults for page/container icons,
 * cover banners (`page_appearances`), and sanitized web bookmark unfurls.
 */

export type AppearanceTargetKind = 'container' | 'block';
export type CoverKind = 'none' | 'gradient' | 'blob';
export type CoverMime = 'image/png' | 'image/jpeg' | 'image/webp' | 'image/gif' | 'image/avif';

export const COVER_PRESETS = [
  'slate',
  'sand',
  'sunset',
  'amber',
  'sage',
  'forest',
  'ocean',
  'indigo',
  'plum',
  'rose',
] as const;

export type CoverPreset = (typeof COVER_PRESETS)[number];

export const ACCEPTED_COVER_MIMES: readonly CoverMime[] = [
  'image/png',
  'image/jpeg',
  'image/webp',
  'image/gif',
  'image/avif',
];

/** Maximum uploaded cover image byte size (`5 MiB`, matching `MAX_COVER_BYTES` on the server). */
export const MAX_COVER_BYTES = 5 * 1024 * 1024;

export interface PageAppearance {
  workspaceId: string;
  targetKind: AppearanceTargetKind;
  targetId: string;
  icon: string | null;
  coverKind: CoverKind;
  coverPreset: CoverPreset | null;
  coverMime: CoverMime | null;
  coverPosition: number;
  updatedAt: number;
}

export interface PutAppearanceInput {
  icon?: string | null;
  coverKind?: CoverKind | null;
  coverPreset?: CoverPreset | null;
  coverPosition?: number | null;
}

export interface UnfurledBookmark {
  url: string;
  domain: string;
  title: string;
  description: string;
  siteName: string;
}

/** Default unset appearance state for a target (`coverKind: 'none'`, `coverPosition: 50`). */
export function defaultAppearance(
  workspaceId: string,
  targetKind: AppearanceTargetKind,
  targetId: string,
): PageAppearance {
  return {
    workspaceId,
    targetKind,
    targetId,
    icon: null,
    coverKind: 'none',
    coverPreset: null,
    coverMime: null,
    coverPosition: 50,
    updatedAt: 0,
  };
}

/** Host callbacks passed to `PageBannerHeader.svelte` so `lib/components` stays pure of `lib/state`. */
export interface PageBannerHost {
  load(signal?: AbortSignal): Promise<PageAppearance>;
  save(input: PutAppearanceInput): Promise<PageAppearance>;
  clear(): Promise<void>;
  uploadCover(file: File): Promise<PageAppearance>;
  coverUrl(appearance: PageAppearance): string | undefined;
  /** Maps a rejected write/upload error to a localized reader-actionable line, if known. */
  reasonOf?: ((error: unknown) => string | undefined) | undefined;
}
