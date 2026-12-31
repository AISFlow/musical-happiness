/**
 * The document the viewer has on screen: by which of the file's versions it is opened, whether
 * it is a Hangul one, and what of it the editor is opened on.
 */
import type { EditedFile } from '$lib/file-viewer/editing.svelte.ts';
import { isHangulName } from '$lib/file-viewer/hangul.ts';
import type { Status, ViewedFile, ViewerSession } from '$lib/file-viewer/session.svelte.ts';
import type {
  FileVersion,
  VersionsList,
  VersionsSource,
} from '$lib/file-viewer/versions.svelte.ts';

/**
 * The file read as the newest of its versions by that version's number, which `onRead` is told
 * with the bytes: the version on screen is known and not guessed. Where the list could not be
 * read the file is read as it is, its version unknown.
 */
export function asNewest(
  { name, size, read }: ViewedFile,
  source: VersionsSource,
  list: VersionsList,
  onRead: (version: number) => void,
): ViewedFile {
  let opened: FileVersion | undefined;
  return {
    name,
    size,
    read: async (signal) => {
      await list.first;
      // The same version however often it is read: the download is of what is on screen.
      opened ??= list.current;
      if (!opened) return read(signal);
      const blob = await source.bytes(opened.version, signal);
      if (blob) onRead(opened.version);
      return blob;
    },
  };
}

/** A Hangul document by its name, or by its bytes once they are read (one named `.docx` or `.bin`). */
export function isHangul(name: string, status: Status): boolean {
  if (isHangulName(name)) return true;
  if (status.name !== 'opening' && status.name !== 'shown') return false;
  return status.format === 'hwp' || status.format === 'hwpx';
}

/** What the editor is opened on: `version` as its bytes were read. */
export type EditedVersion = Pick<EditedFile, 'format' | 'version'> & { blob: Blob };

/** The Hangul document shown, once its version is known: a new version is written from it. */
export function editedFrom(
  { status, blob }: ViewerSession,
  version: number | undefined,
): EditedVersion | undefined {
  if (status.name !== 'shown' || !blob || version === undefined) return undefined;
  const { format } = status;
  return format === 'hwp' || format === 'hwpx' ? { format, blob, version } : undefined;
}
