/** What a document open in the studio (`studio-document.svelte.ts`) says of its opening and its saves. */
import type { StudioPackage } from './studio-package.ts';

/** Why a document could not be opened (`hangul-off`: server disables Hangul preview). */
export type OpenFailure =
  'missing' | 'unreadable' | 'unsupported' | 'encoding' | 'too-large' | 'hangul-off';

export type OpenStatus =
  | { readonly name: 'loading' }
  | { readonly name: 'ready' }
  | { readonly name: 'failed'; readonly reason: OpenFailure };

export type SaveStatus =
  | { readonly name: 'idle' }
  | { readonly name: 'saving' }
  | { readonly name: 'saved'; readonly version: number }
  /** A newer version than `base` is there: saving over `base` again is refused before it goes. */
  | { readonly name: 'stale'; readonly base: number }
  | {
      readonly name: 'failed';
      readonly reason: 'export' | 'too-large' | 'upload' | 'plan' | 'refused';
    };

/** What a version holds, read: its text, or its paragraphs. */
export interface ReadVersion {
  readonly version: number;
  readonly text: string;
  readonly document: StudioPackage | undefined;
}
