/**
 * Deterministic CommonMark `attachments/` naming and lookup for the body
 * editor's Markdown source view, matching the server's `Folder::take`
 * disambiguation over a container's oldest-first file list.
 */
import type { DocNode } from './schema.ts';

/** Minimal file metadata needed to build an attachment lookup table. */
export interface AttachmentInput {
  readonly id: string;
  readonly name: string;
}

/** Resolved display and original filenames for one container file. */
export interface AttachmentEntry {
  readonly id: string;
  readonly originalName: string;
  readonly displayName: string;
}

/** Bidirectional lookup between `fileId`s and CommonMark `attachments/` filenames. */
export interface AttachmentLookup {
  readonly byId: ReadonlyMap<string, AttachmentEntry>;
  readonly byDisplayName: ReadonlyMap<string, string>;
  readonly byOriginalName: ReadonlyMap<string, string>;
}

// eslint-disable-next-line no-control-regex -- CommonMark link destination whitespace/control check
const NEEDS_ANGLE_BRACKETS = /[\s\u0000-\u001f\u007f<>()]/;
const URI_SCHEME = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;
const PLAIN_EXTENSION = /^[A-Za-z0-9]{1,16}$/;
const ATTACHMENTS_PATH = /^(?:(?:\.\.\/)+|\.\/)?attachments\/([^/]+)$/;
const BARE_FILENAME = /^(?:\.\/)?([^/]+)$/;

/** Splits a filename into stem and plain extension (`.ext`, 1–16 ASCII alphanumerics), mirroring server `file_name_of`. */
function splitFilename(name: string): readonly [stem: string, extension: string] {
  const dot = name.lastIndexOf('.');
  if (dot <= 0 || dot >= name.length - 1) return [name, ''];
  const extension = name.slice(dot + 1);
  if (!PLAIN_EXTENSION.test(extension)) return [name, ''];
  return [name.slice(0, dot), name.slice(dot)];
}

function takeDisplayName(originalName: string, taken: Set<string>): string {
  const [stem, extension] = splitFilename(originalName);
  for (let count = 1; ; count += 1) {
    const candidate = count === 1 ? originalName : `${stem} (${count})${extension}`;
    const key = candidate.toLowerCase();
    if (!taken.has(key)) {
      taken.add(key);
      return candidate;
    }
  }
}

/**
 * Builds deterministic `attachments/` display names from an oldest-first file list.
 * Duplicate names (case-insensitively, as in server `Folder::take`) receive ` (2)`,
 * ` (3)`, ... before their extension while skipping any name already taken.
 */
export function buildAttachmentLookup(files: readonly AttachmentInput[]): AttachmentLookup {
  const byId = new Map<string, AttachmentEntry>();
  const byDisplayName = new Map<string, string>();
  const byOriginalName = new Map<string, string>();
  const taken = new Set<string>();

  for (const file of files) {
    if (file.id === '' || byId.has(file.id)) continue;
    const originalName = file.name.normalize('NFC');
    if (originalName === '') continue;

    const displayName = takeDisplayName(originalName, taken);
    byId.set(file.id, { id: file.id, originalName, displayName });
    byDisplayName.set(displayName, file.id);
    if (!byOriginalName.has(originalName)) {
      byOriginalName.set(originalName, file.id);
    }
  }

  return { byId, byDisplayName, byOriginalName };
}

const ANGLE_WRAPPED = /^\s*<([^>\r\n]*)>\s*$/;
const TARGET_ESCAPES: Readonly<Record<string, string>> = {
  '\\': '%5C',
  '&': '%26',
  '<': '%3C',
  '>': '%3E',
  '\r': '%0D',
  '\n': '%0A',
};

function isHexDigit(code: number): boolean {
  return (
    (code >= 0x30 && code <= 0x39) ||
    (code >= 0x41 && code <= 0x46) ||
    (code >= 0x61 && code <= 0x66)
  );
}

/**
 * Formats a `displayName` as a CommonMark link destination under `attachments/`,
 * wrapping in `<...>` whenever whitespace, control characters, or `<`, `>`, `(`, `)` appear.
 * Encodes literal `%XX`, `\`, `&`, `<`, `>`, `\r`, `\n`, and leading/trailing spaces so
 * `marked` and `withReferencesRead` preserve exact server filenames without colliding.
 */
export function formatAttachmentTarget(displayName: string): string {
  let start = 0;
  while (start < displayName.length && displayName.charCodeAt(start) === 0x20) start += 1;
  let end = displayName.length;
  while (end > start && displayName.charCodeAt(end - 1) === 0x20) end -= 1;

  let encoded = '%20'.repeat(start);
  for (let i = start; i < end; i += 1) {
    const ch = displayName[i] ?? '';
    if (
      ch === '%' &&
      i + 2 < displayName.length &&
      isHexDigit(displayName.charCodeAt(i + 1)) &&
      isHexDigit(displayName.charCodeAt(i + 2))
    ) {
      encoded += '%25';
    } else {
      encoded += TARGET_ESCAPES[ch] ?? ch;
    }
  }
  encoded += '%20'.repeat(displayName.length - end);
  const path = `attachments/${encoded}`;
  return NEEDS_ANGLE_BRACKETS.test(displayName) ? `<${path}>` : path;
}

/** Percent-decodes valid UTF-8 `%XX` sequences while leaving malformed percent runs literal. */
function safePercentDecode(text: string): string {
  if (!text.includes('%')) return text;
  try {
    return decodeURIComponent(text);
  } catch {
    return text.replace(/(?:%[0-9a-fA-F]{2})+/g, (run) => {
      try {
        return decodeURIComponent(run);
      } catch {
        return run;
      }
    });
  }
}

function matchAttachmentName(path: string): string | undefined {
  const lead = path.trimStart();
  if (lead === '' || URI_SCHEME.test(lead) || lead.startsWith('/') || lead.startsWith('#')) {
    return undefined;
  }
  const matched = ATTACHMENTS_PATH.exec(path)?.[1] ?? BARE_FILENAME.exec(path)?.[1];
  if (matched === undefined || matched === '' || matched === '.' || matched === '..') {
    return undefined;
  }
  return matched;
}

/** Whether an href is a path under `attachments/`, whether or not it names a file there is. */
export function isAttachmentPath(href: string): boolean {
  return ATTACHMENTS_PATH.test(safePercentDecode(href));
}

/**
 * Resolves a CommonMark relative attachment href (`attachments/...`, `./attachments/...`,
 * `../attachments/...`, or bare `filename`) to a container `fileId`.
 */
export function resolveAttachmentTarget(
  rawHref: string,
  lookup: AttachmentLookup,
): string | undefined {
  const wrapped = ANGLE_WRAPPED.exec(rawHref);
  const href = wrapped?.[1] ?? rawHref;
  const lead = href.trimStart();
  if (lead === '' || URI_SCHEME.test(lead) || lead.startsWith('/') || lead.startsWith('#')) {
    return undefined;
  }

  const decoded = safePercentDecode(href).normalize('NFC');
  const decodedName = matchAttachmentName(decoded);
  if (decodedName !== undefined) {
    const found = lookup.byDisplayName.get(decodedName) ?? lookup.byOriginalName.get(decodedName);
    if (found !== undefined) return found;
  }

  // Fallback for filenames that literally contain `%XX` sequences (only when decoded path has no traversal).
  if (href.includes('%') && decodedName !== undefined) {
    const rawName = matchAttachmentName(href.normalize('NFC'));
    if (rawName !== undefined) {
      return lookup.byDisplayName.get(rawName) ?? lookup.byOriginalName.get(rawName);
    }
  }
  return undefined;
}

/** Collects every distinct `fileId` referenced by `image` or `file` nodes in `blocks`, in document order. */
export function collectAttachmentFileIds(blocks: readonly DocNode[]): string[] {
  const seen = new Set<string>();
  const visit = (nodes: readonly DocNode[] | undefined): void => {
    if (!nodes) return;
    for (const node of nodes) {
      if (node.type === 'image' || node.type === 'file') {
        const fileId = node.attrs?.fileId;
        if (typeof fileId === 'string' && fileId !== '') seen.add(fileId);
      }
      if (node.content) visit(node.content);
    }
  };
  visit(blocks);
  return [...seen];
}

/**
 * Loads the container's file list (treating read errors as empty) and fills in any
 * `image` / `file` `fileId` in `blocks` via `readDetails` (e.g. Storybook or memory-backed editors).
 */
export async function resolveAttachmentsForBlocks(
  loadList: (() => Promise<readonly AttachmentInput[]>) | undefined,
  blocks: readonly DocNode[],
  readDetails: (fileId: string) => Promise<{ name: string } | null | undefined>,
): Promise<AttachmentLookup> {
  let listed: readonly AttachmentInput[] = [];
  if (loadList) {
    try {
      listed = await loadList();
    } catch {
      listed = [];
    }
  }
  const known = new Set(listed.map((file) => file.id));
  const missing = collectAttachmentFileIds(blocks).filter((id) => !known.has(id));
  if (missing.length === 0) return buildAttachmentLookup(listed);

  const extras = await Promise.all(
    missing.map(async (id): Promise<AttachmentInput | undefined> => {
      try {
        const details = await readDetails(id);
        return details?.name ? { id, name: details.name } : undefined;
      } catch {
        return undefined;
      }
    }),
  );
  const combined: AttachmentInput[] = [...listed];
  for (const extra of extras) {
    if (extra) combined.push(extra);
  }
  return buildAttachmentLookup(combined);
}
