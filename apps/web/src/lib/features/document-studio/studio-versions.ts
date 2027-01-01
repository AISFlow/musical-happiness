/**
 * The versions of a file open in the studio (`studio-document.svelte.ts`): one read as what
 * is edited, what was edited as the file of the next, and whether the plan lets a Hangul
 * document have one.
 */
import { VIEW_LIMIT_BYTES } from '$lib/file-viewer/extensions.ts';
import { hangulAllowed } from '$lib/file-viewer/hangul.ts';
import type { StudioKind } from '$lib/file-viewer/studio.ts';
import type { FileVersion, VersionsSource } from '$lib/file-viewer/versions.svelte.ts';

import { openPackage, savePackage, type StudioPackage } from './studio-package.ts';
import type { OpenFailure, ReadVersion } from './studio-status.ts';

/** The largest text file edited here, in bytes. */
export const TEXT_LIMIT_BYTES = 5 * 1024 * 1024;

const encoder = new TextEncoder();
const MIME: Record<string, string> = {
  docx: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
  hwpx: 'application/hwp+zip',
};

const limitOf = (kind: StudioKind | undefined): number =>
  kind === 'text' ? TEXT_LIMIT_BYTES : VIEW_LIMIT_BYTES;

/** What a version holds; why it cannot be edited here, where it cannot. */
export async function readVersion(
  source: VersionsSource | undefined,
  kind: StudioKind | undefined,
  { version, size }: FileVersion,
): Promise<ReadVersion | OpenFailure> {
  try {
    if (size > limitOf(kind)) return 'too-large';
    // dropped: bytes unread are 'unreadable', on the next line
    const blob = await source?.bytes(version).catch(() => undefined);
    if (!blob) return 'unreadable';
    const bytes = new Uint8Array(await blob.arrayBuffer());
    if (kind === 'text') {
      try {
        const text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes);
        return { version, text, document: undefined };
      } catch {
        return 'encoding';
      }
    }
    const document = await openPackage(bytes);
    if (!document) return 'unsupported';
    // Asked by what the bytes are, not by the name, as the viewer asks.
    if (document.format === 'hwpx' && !(await hangulAllowed())) return 'hangul-off';
    return { version, text: '', document };
  } catch {
    return 'unreadable';
  }
}

/** A text file's text, or a document with the paragraphs edited, as bytes; why they cannot be saved, where they cannot. */
export async function bytesToSave(
  kind: StudioKind | undefined,
  text: string,
  document: StudioPackage | undefined,
  edits: ReadonlyMap<number, string>,
): Promise<Uint8Array<ArrayBuffer> | 'export' | 'too-large'> {
  const bytes =
    kind === 'text'
      ? encoder.encode(text)
      : // dropped: a package that cannot be written is the 'export' failure on the next line
        document && (await savePackage(document, edits).catch(() => undefined));
  if (!bytes) return 'export';
  return bytes.byteLength > limitOf(kind) ? 'too-large' : bytes;
}

/** The file those bytes go up as, of the type its name says. */
export function fileToSave(bytes: Uint8Array<ArrayBuffer>, name: string): File {
  const extension = /\.([^.]+)$/.exec(name)?.[1]?.toLowerCase() ?? '';
  return new File([bytes], name, { type: MIME[extension] ?? 'text/plain' });
}

/** Whether the organization's plan lets Hangul documents be edited (`can_edit_hwp_studio`); `unchecked` where it could not be asked. */
export async function hangulPlanOf(
  source: VersionsSource,
): Promise<'edits' | 'limited' | 'unchecked'> {
  try {
    const lease = await source.lease();
    return lease.canEditHwpStudio === false ? 'limited' : 'edits';
  } catch (error) {
    return source.refusalOf(error) === 'plan' ? 'limited' : 'unchecked';
  }
}
