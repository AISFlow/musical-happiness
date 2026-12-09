/**
 * What the value of an attribute of a body may be: the rules the list of
 * schema.ts gives each attribute, and the rules of a link's address and of
 * a callout's tone that the editor's own checks use as well.
 */

/** Whether a value is acceptable for an attribute. */
export type AttributeRule = (value: unknown) => boolean;

export const isText =
  (max: number): AttributeRule =>
  (value) =>
    typeof value === 'string' && value.length <= max;
export const isNonEmptyText =
  (max: number): AttributeRule =>
  (value) =>
    typeof value === 'string' && value.length > 0 && value.length <= max;
export const isIntegerBetween =
  (low: number, high: number): AttributeRule =>
  (value) =>
    typeof value === 'number' && Number.isInteger(value) && value >= low && value <= high;
export const isBoolean: AttributeRule = (value) => typeof value === 'boolean';
/** One of a few strings, as they are written. */
export const isOneOf =
  (allowed: readonly string[]): AttributeRule =>
  (value) =>
    typeof value === 'string' && allowed.includes(value);

const NIL_ID = '00000000-0000-0000-0000-000000000000';
/** A user's identifier as the server writes one: a UUID in lower case with hyphens, not the nil one. */
export const isUserId: AttributeRule = (value) =>
  typeof value === 'string' &&
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(value) &&
  value !== NIL_ID;
/** A block's identifier, which has the form of a user's: whether it names anything is not asked. */
export const isBlockId: AttributeRule = isUserId;
/**
 * An uploaded file's identifier (`<secret>.<ext>` or a block id): single path
 * segment of ASCII letters, digits, `.`, `_`, `-`, never `.` or `..` traversal.
 */
export const isFileId: AttributeRule = (value) =>
  typeof value === 'string' &&
  value !== '.' &&
  !value.includes('..') &&
  /^[A-Za-z0-9._-]{1,100}$/.test(value);
/** A language tag of a code block: `rust`, `c++`, `objective-c`. */
export const isLanguage: AttributeRule = (value) =>
  typeof value === 'string' && /^[A-Za-z0-9+#._-]{1,40}$/.test(value);

/**
 * The schemes a link may use. Anything without a scheme is a path inside
 * the app. Whitespace and control characters do not hide a scheme: browsers
 * drop them before reading one, so this does too. A leading `//` or a
 * backslash would leave the site and is refused.
 */
const LINK_SCHEMES = ['http', 'https', 'mailto'];

export function isAllowedHref(href: unknown): href is string {
  if (typeof href !== 'string' || href.length === 0 || href.length > 2048) return false;
  // eslint-disable-next-line no-control-regex -- control characters are the point
  const compact = href.replace(/[\u0000- \u007f]+/g, '');
  if (compact.length === 0) return false;
  const scheme = /^([A-Za-z][A-Za-z0-9+.-]*):/.exec(compact)?.[1];
  if (scheme !== undefined) return LINK_SCHEMES.includes(scheme.toLowerCase());
  return !compact.startsWith('//') && !compact.includes('\\');
}

/**
 * The tones of a callout, as stored: what it says of what it holds (a note,
 * a tip, a warning, a danger), drawn each with its own icon and colour.
 */
export const CALLOUT_TONES = ['info', 'tip', 'warn', 'danger'] as const;

export type CalloutTone = (typeof CALLOUT_TONES)[number];

/** The tone a callout has when nothing says another: a plain note. */
export const DEFAULT_TONE: CalloutTone = 'info';

export const isCalloutTone = (value: unknown): value is CalloutTone =>
  isOneOf(CALLOUT_TONES)(value);

/** The blocks as wide as the page that a body shows live. */
export const WIDE_BLOCKS = ['boardView', 'transclusion', 'syncedBlock', 'actionButton'] as const;

/** The most transclusions a body shows: each loads and follows another block's body. */
export const MAX_TRANSCLUSIONS = 20;

/** The most synced blocks a body embeds. */
export const MAX_SYNCED_BLOCKS = 20;

/** The most declarative action buttons a body embeds. */
export const MAX_ACTION_BUTTONS = 20;

/** The longest heading a transclusion shows the part of its page below, as the server counts it. */
export const MAX_TRANSCLUSION_HEADING = 300;

/** The heading of a transclusion: the words of one heading of what it shows. */
export const isTransclusionHeading: AttributeRule = isNonEmptyText(MAX_TRANSCLUSION_HEADING);

/** Maximum UTF-16 code units of a suggestion mark's ISO-8601 `createdAt` timestamp. */
export const MAX_SUGGESTION_CREATED_AT = 40;

/** Parsed suggestion attribution stored in a single deterministic `meta` attribute. */
export interface ParsedSuggestionMeta {
  suggestionId: string;
  authorId: string;
  createdAt: string;
}

/** Encodes suggestion mark attribution as `<suggestionId>|<authorId>|<createdAt>`. */
export function formatSuggestionMeta(meta: ParsedSuggestionMeta): string {
  return `${meta.suggestionId}|${meta.authorId}|${meta.createdAt}`;
}

/** Decodes `<suggestionId>|<authorId>|<createdAt>`, allowing an empty `authorId` when `shown`. */
export function parseSuggestionMeta(
  value: unknown,
  shown = false,
): ParsedSuggestionMeta | undefined {
  if (typeof value !== 'string') return undefined;
  const parts = value.split('|');
  if (parts.length !== 3) return undefined;
  const [suggestionId, authorId, createdAt] = parts;
  if (suggestionId === undefined || authorId === undefined || createdAt === undefined) {
    return undefined;
  }
  if (!isBlockId(suggestionId)) return undefined;
  if (shown ? authorId.length > 100 : !isUserId(authorId)) return undefined;
  if (createdAt.length === 0 || createdAt.length > MAX_SUGGESTION_CREATED_AT) return undefined;
  return { suggestionId, authorId, createdAt };
}

/** Validates a stored suggestion mark's `meta` attribute (`<suggestionId>|<authorId>|<createdAt>`). */
export const isSuggestionMeta: AttributeRule = (value) =>
  parseSuggestionMeta(value, false) !== undefined;

/** Validates a read-only shown suggestion mark's `meta` (allows blank `authorId` on shared links). */
export const isShownSuggestionMeta: AttributeRule = (value) =>
  parseSuggestionMeta(value, true) !== undefined;

export const BOOKMARK_DOMAIN_MAX = 253;
export const BOOKMARK_TITLE_MAX = 240;
export const BOOKMARK_DESCRIPTION_MAX = 400;
export const BOOKMARK_SITE_NAME_MAX = 120;

/**
 * Whether `url` is an absolute `http://` or `https://` web URL without ASCII
 * control characters or whitespace (`1..=2048` UTF-16 code units).
 */
export function isWebUrl(url: unknown): url is string {
  if (typeof url !== 'string' || url.length === 0 || url.length > 2048) return false;
  // eslint-disable-next-line no-control-regex -- matches server allowlist rule
  if (/[\u0000- \u007f]/.test(url)) return false;
  const lower = url.slice(0, 8).toLowerCase();
  const rest = lower.startsWith('https://')
    ? url.slice(8)
    : lower.startsWith('http://')
      ? url.slice(7)
      : '';
  return rest.length > 0 && !rest.startsWith('/') && !rest.startsWith('\\');
}

export interface DocMark {
  type: string;
  attrs?: Record<string, unknown>;
}

export interface DocNode {
  type: string;
  attrs?: Record<string, unknown>;
  content?: DocNode[];
  marks?: DocMark[];
  text?: string;
}

/** Whether any text or member name holds U+0000 (rejected by PostgreSQL `jsonb`). */
export function holdsNul(value: unknown): boolean {
  if (typeof value === 'string') return value.includes('\u0000');
  if (Array.isArray(value)) return value.some(holdsNul);
  if (typeof value === 'object' && value !== null) {
    return Object.entries(value).some(
      ([name, inner]) => name.includes('\u0000') || holdsNul(inner),
    );
  }
  return false;
}

/** The document an empty body stands for. */
export function emptyDoc(): DocNode {
  return { type: 'doc', content: [{ type: 'paragraph' }] };
}

/** Whether a document is the one an empty body is stored as: one empty paragraph. */
export function isEmptyDoc(doc: DocNode): boolean {
  const content: unknown = doc.content;
  if (!Array.isArray(content) || content.length !== 1) return false;
  const only: unknown = content[0];
  if (typeof only !== 'object' || only === null) return false;
  if ((only as DocNode).type !== 'paragraph') return false;
  const inner: unknown = (only as DocNode).content;
  return inner === undefined || (Array.isArray(inner) && inner.length === 0);
}
