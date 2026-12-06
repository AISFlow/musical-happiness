/**
 * Saving bytes the page has under a name: an attached file, an archive.
 *
 * The card store reads a file's bytes (`getFile` in `contracts/openapi.json`,
 * which offers them under the name every system takes), and they are saved
 * from the page under that name too (`saveBlob`).
 *
 * The name of a file is the server's (`CleanFilename` in `crates/model`): the name a file
 * sent is kept under (`cleanFilename`), the name of a file written from a title
 * (`fromTitle`), and either as every system takes it (`windowsSafe`). The shared vectors
 * (`contracts/filename-vectors.json`) hold the server's verdicts, which these give too.
 */

/** The most bytes of UTF-8 a name keeps, and the most a sent name may have. */
const NAME_BYTES = 255;
const SENT_NAME_BYTES = 4096;
/** The most bytes of an extension a cut keeps, its dot with it. */
const EXTENSION_BYTES = 17;
/**
 * The code points, beside the control characters, that a name refuses as the server's
 * `is_invisible_or_control` does: those that show nothing, break a line or turn the text
 * around, and the tag characters.
 */
const HIDDEN: readonly (readonly [number, number])[] = [
  [0xad, 0xad],
  [0x34f, 0x34f],
  [0x61c, 0x61c],
  [0x115f, 0x1160],
  [0x180e, 0x180e],
  [0x2800, 0x2800],
  [0x3164, 0x3164],
  [0xffa0, 0xffa0],
  [0x200b, 0x200f],
  [0x2028, 0x202e],
  [0x2060, 0x206f],
  [0xfeff, 0xfeff],
  [0xfff0, 0xfffb],
  [0x1bca0, 0x1bca3],
  [0x1d173, 0x1d17a],
  [0xe0000, 0xe00ff],
  [0xe01f0, 0xe0fff],
];
/** What Windows takes in no name; each is `_` in a projection. */
const NOT_ON_WINDOWS = new Set(['<', '>', ':', '"', '/', '\\', '|', '?', '*']);
/** The stems Windows keeps for its devices, in capitals. */
const DEVICES = new Set([
  ...['CON', 'PRN', 'AUX', 'NUL'],
  ...Array.from('0123456789¹²³', (digit) => [`COM${digit}`, `LPT${digit}`]).flat(),
]);

/** Why a sent name is no file's, as the server's `UnfitFilename` says it. */
export type UnfitFilename = 'too_long' | 'control' | 'hidden' | 'blank' | 'dots';

const utf8 = new TextEncoder();
const bytesOf = (text: string): number => utf8.encode(text).length;

const isControl = (point: number): boolean => point < 0x20 || (point >= 0x7f && point <= 0x9f);

/** Whether `character` is a control character (`Cc`) or one of {@link HIDDEN}. */
function isHidden(character: string): boolean {
  const point = character.codePointAt(0) ?? 0;
  return isControl(point) || HIDDEN.some(([from, to]) => point >= from && point <= to);
}

const isPlainLetter = (character: string): boolean =>
  (character >= '0' && character <= '9') ||
  (character >= 'A' && character <= 'Z') ||
  (character >= 'a' && character <= 'z');

/** Where the extension a cut keeps begins: a last `.` after something, then 1 to 16 letters or digits. */
function extensionAt(name: string): number | undefined {
  const dot = name.lastIndexOf('.');
  const letters = name.slice(dot + 1);
  const plain =
    dot > 0 &&
    letters !== '' &&
    name.length - dot <= EXTENSION_BYTES &&
    Array.from(letters).every(isPlainLetter);
  return plain ? dot : undefined;
}

/**
 * The most of `text` that is at most `room` bytes, cut between its characters as they show;
 * between code points where not even the first of those fits.
 */
function within(text: string, room: number): string {
  let kept = '';
  const graphemes = new Intl.Segmenter(undefined, { granularity: 'grapheme' }).segment(text);
  for (const { segment } of graphemes) {
    if (bytesOf(kept + segment) > room) break;
    kept += segment;
  }
  if (kept === '') {
    for (const character of text) {
      if (bytesOf(kept + character) > room) break;
      kept += character;
    }
  }
  return kept;
}

/** `name` cut to {@link NAME_BYTES} between its characters as they show, before its extension. */
function cut(name: string): string {
  if (bytesOf(name) <= NAME_BYTES) return name;
  const dot = extensionAt(name);
  const stem = dot === undefined ? name : name.slice(0, dot);
  const extension = dot === undefined ? '' : name.slice(dot);
  return within(stem, NAME_BYTES - bytesOf(extension)) + extension;
}

/**
 * The name of a file made from the file `name` (an edit kept as a file of its own:
 * `회의록.hwpx` → `회의록 (편집본).hwpx`): its stem marked by `mark`, and cut between its
 * characters as they show so that the whole is a name the server keeps as it is, mark and
 * all. What follows its last `.`, wherever that is, stays at the end where it is short (as
 * long as an extension a cut keeps): a version is told by it, so the edit can still be one.
 */
export function markedName(name: string, mark: (stem: string) => string): string {
  const dot = name.lastIndexOf('.');
  const short = dot >= 0 && bytesOf(name.slice(dot)) <= EXTENSION_BYTES;
  const [stem, extension] = short ? [name.slice(0, dot), name.slice(dot)] : [name, ''];
  const marking = bytesOf(mark(stem) + extension) - bytesOf(stem);
  return mark(within(stem, NAME_BYTES - marking)) + extension;
}

/** A name, or why a name sent is none. */
export type Fitted = { name: string } | { unfit: UnfitFilename };

/** `name` in NFC, cut, and checked to be a name: blank, `.` and `..` are none. */
function fitted(name: string): Fitted {
  const kept = cut(name.normalize('NFC'));
  if (kept.trim() === '') return { unfit: 'blank' };
  return kept === '.' || kept === '..' ? { unfit: 'dots' } : { name: kept };
}

/**
 * The name the server keeps of a file sent as `sent` (`CleanFilename::parse`): its last
 * segment, parted by `/` or `\`, composed and cut to 255 bytes; or why it is none: more
 * than 4096 bytes, a control or hidden character anywhere, a last segment blank, `.` or `..`.
 */
export function cleanFilename(sent: string): Fitted {
  if (bytesOf(sent) > SENT_NAME_BYTES) return { unfit: 'too_long' };
  const characters = Array.from(sent);
  if (characters.some((character) => isControl(character.codePointAt(0) ?? 0))) {
    return { unfit: 'control' };
  }
  if (characters.some(isHidden)) return { unfit: 'hidden' };
  const parted = Math.max(sent.lastIndexOf('/'), sent.lastIndexOf('\\'));
  return fitted(sent.slice(parted + 1));
}

/**
 * The name of a file written from `title` (`CleanFilename::from_title`): a separator of
 * lines is a space, a control character, `/` and `\` are `_`, what shows nothing goes, and
 * the rest is composed and cut; `undefined` where it is blank, `.` or `..`.
 */
export function fromTitle(title: string): string | undefined {
  let kept = '';
  for (const character of title) {
    if (character === '\u2028' || character === '\u2029') kept += ' ';
    else if (character === '/' || character === '\\') kept += '_';
    else if (isControl(character.codePointAt(0) ?? 0)) kept += '_';
    else if (!isHidden(character)) kept += character;
  }
  const fit = fitted(kept);
  return 'name' in fit ? fit.name : undefined;
}

/** `text` without the spaces and dots Windows drops at the end of a name. */
function withoutDroppedEnd(text: string): string {
  let end = text.length;
  while (end > 0 && (text[end - 1] === ' ' || text[end - 1] === '.')) end -= 1;
  return text.slice(0, end);
}

/** `text` with its ASCII letters in capitals, as Windows compares a device's name. */
const asciiCapitals = (text: string): string =>
  Array.from(text, (character) =>
    character >= 'a' && character <= 'z' ? character.toUpperCase() : character,
  ).join('');

/**
 * A name (one of {@link cleanFilename} or {@link fromTitle}) as Windows takes it, and so
 * every system (`CleanFilename::windows_safe`): `< > : " / \ | ? *` are `_`, the spaces and
 * dots at its end go (`_` where nothing but blanks is left), and a device's stem (`NUL.pdf`)
 * is prefixed with `_`, cut again.
 */
export function windowsSafe(name: string): string {
  const mapped = Array.from(name, (character) =>
    NOT_ON_WINDOWS.has(character) ? '_' : character,
  ).join('');
  const trimmed = withoutDroppedEnd(mapped);
  const kept = trimmed.trim() === '' ? '_' : trimmed;
  let stem = kept.split('.')[0] ?? kept;
  while (stem.endsWith(' ')) stem = stem.slice(0, -1);
  if (!DEVICES.has(asciiCapitals(stem))) return kept;
  return withoutDroppedEnd(cut(`_${kept}`));
}

/**
 * The name of a file with `extension` (`.csv`, say) written from `name`, a title, as the
 * server writes one (`fromTitle`), as every system takes it (`windowsSafe`); `fallback`
 * where nothing of `name` is left.
 */
export function fileName(name: string, extension: string, fallback: string): string {
  const stem = fromTitle(name)?.trim() || fallback;
  return windowsSafe(fromTitle(`${stem}${extension}`) ?? `${fallback}${extension}`);
}

/**
 * Has the browser save `bytes` under `name` as every system takes it, as the server offers
 * a file (`getFile`): the name `name` is (`cleanFilename`), or else the one written from it
 * (`fromTitle`), projected (`windowsSafe`). A stored name (`한글 보고서: 2026?.pdf`) is saved
 * as `한글 보고서_ 2026_.pdf`, `NUL.pdf` as `_NUL.pdf`. Where nothing of `name` is a name
 * (it is blank), the browser names the file, as it does a download of no name.
 */
export function saveBlob(bytes: Blob, name: string): void {
  const local = URL.createObjectURL(bytes);
  const link = document.createElement('a');
  link.href = local;
  const clean = cleanFilename(name);
  const written = 'name' in clean ? clean.name : fromTitle(name);
  link.download = written === undefined ? '' : windowsSafe(written);
  link.click();
  // The browser has begun saving by now; the address is let go a little later.
  setTimeout(() => {
    URL.revokeObjectURL(local);
  }, 60_000);
}
