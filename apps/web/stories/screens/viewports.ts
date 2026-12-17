/**
 * Single source of truth for the 6 FVOCI layout viewports shared by
 * `.storybook/preview.ts`, `ViewportOverview.svelte`, and Playwright checks.
 *
 * Matches `apps/web/src/styles/app.css` boundaries:
 * - `--container-medium`: 37.5rem (600px)
 * - `--container-expanded`: 52.5rem (840px)
 * - `--container-wide`: 90rem (1440px)
 * - `--stage-min-height`: 31.25rem (500px)
 * - Pane boundaries: 544px (`columns`), 704px (`view-row`), 992px (`header`)
 */
import type { PageWidthTier } from '$lib/layout/presentation.ts';

export type StoryViewportType = 'mobile' | 'tablet' | 'desktop';

export interface StoryViewport {
  readonly id: string;
  readonly name: string;
  readonly width: number;
  readonly height: number;
  readonly type: StoryViewportType;
  readonly tier: PageWidthTier;
  readonly boundary: string;
}

export const STORY_VIEWPORTS: readonly StoryViewport[] = [
  {
    id: 'v390x844',
    name: '390×844 Phone (compact)',
    width: 390,
    height: 844,
    type: 'mobile',
    tier: 'compact',
    boundary: 'compact (< 600px)',
  },
  {
    id: 'v844x390',
    name: '844×390 Phone landscape (low height)',
    width: 844,
    height: 390,
    type: 'mobile',
    tier: 'compact',
    boundary: 'compact · low height (< 500px)',
  },
  {
    id: 'v768x1024',
    name: '768×1024 Tablet (medium)',
    width: 768,
    height: 1024,
    type: 'tablet',
    tier: 'medium',
    boundary: 'medium (600–839px)',
  },
  {
    id: 'v1024x768',
    name: '1024×768 Desktop (expanded)',
    width: 1024,
    height: 768,
    type: 'desktop',
    tier: 'expanded',
    boundary: 'expanded (840–1439px)',
  },
  {
    id: 'v1440x900',
    name: '1440×900 Wide boundary (2-col Today)',
    width: 1440,
    height: 900,
    type: 'desktop',
    tier: 'wide',
    boundary: 'wide boundary · 90rem (2-col Today)',
  },
  {
    id: 'v1920x1080',
    name: '1920×1080 Wide',
    width: 1920,
    height: 1080,
    type: 'desktop',
    tier: 'wide',
    boundary: 'wide desktop (≥ 1440px)',
  },
] as const;

export interface StorybookViewportOption {
  readonly name: string;
  readonly styles: { readonly width: string; readonly height: string };
  readonly type: StoryViewportType;
}

export const STORYBOOK_VIEWPORT_OPTIONS: Record<string, StorybookViewportOption> =
  Object.fromEntries(
    STORY_VIEWPORTS.map((viewport) => [
      viewport.id,
      {
        name: viewport.name,
        styles: { width: `${viewport.width}px`, height: `${viewport.height}px` },
        type: viewport.type,
      },
    ]),
  );
