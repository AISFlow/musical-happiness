/**
 * The style rules and declarations a drawn diagram may keep (`safe-svg.ts`, which says why):
 * those of the lists below, held to the picture they came with. It reads text and gives text
 * back; nothing here makes an element.
 */

const CSS_FUNCTIONS = new Set(
  [
    'rgb rgba hsl hsla var calc min max clamp translate translatex translatey',
    'rotate scale scalex scaley skewx skewy matrix drop-shadow brightness cubic-bezier steps url',
  ]
    .join(' ')
    .split(' '),
);

/**
 * Presentation, typography, sizing, and animation CSS properties a diagram may set.
 * Layout/overlay properties (`position`, `inset`, `top`, `left`, `z-index`,
 * `pointer-events`, `cursor`, `content`, `background*`, `mask-image`) are excluded.
 */
const CSS_PROPERTIES = new Set(
  [
    'alignment-baseline animation animation-delay animation-direction animation-duration',
    'animation-fill-mode animation-iteration-count animation-name animation-play-state animation-timing-function',
    'baseline-shift clip-path clip-rule color display dominant-baseline fill fill-opacity fill-rule',
    'filter flood-color flood-opacity font font-family font-size font-style font-variant font-weight',
    'height letter-spacing lighting-color line-height marker marker-end marker-mid marker-start mask',
    'max-height max-width min-height min-width opacity overflow paint-order shape-rendering',
    'stop-color stop-opacity stroke stroke-dasharray stroke-dashoffset stroke-linecap stroke-linejoin',
    'stroke-miterlimit stroke-opacity stroke-width text-anchor text-decoration',
    'transform transform-box transform-origin transition vector-effect visibility white-space width word-spacing writing-mode',
  ]
    .join(' ')
    .split(' '),
);
const ANIMATION_KEYWORDS = new Set(
  [
    'alternate alternate-reverse auto backwards both ease ease-in ease-in-out ease-out forwards',
    'infinite inherit initial linear none normal paused reverse revert running step-end step-start unset',
  ]
    .join(' ')
    .split(' '),
);

/** The longest value of an attribute or a declaration that is kept. */
export const MAX_VALUE_LENGTH = 200_000;
const LOCAL_URL = /url\(\s*(["']?)#[\p{L}\p{N}_][\p{L}\p{N}_.:-]{0,199}\1\s*\)/giu;
const URL_TARGET = /url\(\s*["']?#([\p{L}\p{N}_][\p{L}\p{N}_.:-]{0,199})["']?\s*\)/giu;

export function isSafeCssValue(value: string): boolean {
  if (value.length > MAX_VALUE_LENGTH) return false;
  if (/[\\<>@{}]/.test(value) || value.includes('/*')) return false;
  if (/javascript\s*:|expression/i.test(value)) return false;
  for (let at = value.indexOf('('); at !== -1; at = value.indexOf('(', at + 1)) {
    const name = /([\w-]+)\s*$/.exec(value.slice(0, at))?.[1];
    if (name === undefined || !CSS_FUNCTIONS.has(name.toLowerCase())) return false;
  }
  return !/url\s*\(/i.test(value.replace(LOCAL_URL, ''));
}

export function hasUncopiedUrlTarget(value: string, copiedIds: ReadonlySet<string>): boolean {
  for (const match of value.matchAll(URL_TARGET)) {
    if (!match[1] || !copiedIds.has(match[1])) return true;
  }
  return false;
}

/** Splits at a separator that is not inside quotes, brackets or parentheses. */
function splitTopLevel(text: string, separator: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let quote = '';
  let start = 0;
  for (let at = 0; at < text.length; at += 1) {
    const character = text.charAt(at);
    if (quote !== '') {
      if (character === quote) quote = '';
    } else if (character === '"' || character === "'") {
      quote = character;
    } else if (character === '(' || character === '[') {
      depth += 1;
    } else if (character === ')' || character === ']') {
      depth -= 1;
    } else if (character === separator && depth === 0) {
      parts.push(text.slice(start, at));
      start = at + 1;
    }
  }
  parts.push(text.slice(start));
  return parts;
}

/** The declarations of a block that can be used, as `[property, value]`. */
export function safeDeclarations(
  block: string,
  allowedIds?: ReadonlySet<string>,
): [string, string][] {
  const kept: [string, string][] = [];
  for (const declaration of splitTopLevel(block, ';')) {
    const colon = declaration.indexOf(':');
    if (colon === -1) continue;
    const property = declaration.slice(0, colon).trim();
    const value = declaration.slice(colon + 1).trim();
    if (!/^-{0,2}[A-Za-z][\w-]*$/.test(property) || value === '') continue;
    const allowed = property.startsWith('--') || CSS_PROPERTIES.has(property.toLowerCase());
    if (
      allowed &&
      isSafeCssValue(value) &&
      (!allowedIds || !hasUncopiedUrlTarget(value, allowedIds))
    ) {
      kept.push([property, value]);
    }
  }
  return kept;
}

export function scopeAnimationValue(property: string, value: string, prefix: string): string {
  const lower = property.toLowerCase();
  if (lower !== 'animation' && lower !== 'animation-name') return value;
  return splitTopLevel(value, ',')
    .map((part) =>
      part.replace(/(^|\s)([A-Za-z_][\w-]*)(?=$|\s|!)/g, (whole, lead: string, token: string) => {
        if (ANIMATION_KEYWORDS.has(token.toLowerCase()) || token.startsWith(`${prefix}-`)) {
          return whole;
        }
        return `${lead}${prefix}-${token}`;
      }),
    )
    .join(',');
}

const serialise = (declarations: [string, string][], prefix?: string): string =>
  declarations
    .map(([property, value]) => {
      const scoped = prefix ? scopeAnimationValue(property, value, prefix) : value;
      return `${property}:${scoped}`;
    })
    .join(';');

/**
 * Whether a selector stays strictly inside `scope`: no braces/at-rules/semicolons,
 * and no sibling combinators (`+`, `~`) that could reach outside the `<svg>`.
 */
function isScoped(selector: string, scope: string): boolean {
  if (!selector.startsWith(scope)) return false;
  let depth = 0;
  let quote = '';
  for (let i = scope.length; i < selector.length; i += 1) {
    const ch = selector.charAt(i);
    if (quote !== '') {
      if (ch === quote) quote = '';
    } else if (ch === '"' || ch === "'") quote = ch;
    else if (ch === '(' || ch === '[') depth += 1;
    else if (ch === ')' || ch === ']') {
      depth -= 1;
      if (depth < 0) return false;
    } else if (depth === 0 && (ch === '+' || ch === '~')) {
      return false;
    }
    if (ch === '{' || ch === '}' || ch === ';' || ch === '@') return false;
  }
  if (depth !== 0 || quote !== '') return false;
  // What may follow the picture's id: the id alone, a descendant or a child, or more of
  // the same element (a class, a pseudo-class, an attribute). Not a longer id that starts
  // the same (`#picture`), a sibling (`+`, `~`), or a second id (`#a#b` names no element).
  const next = selector.charAt(scope.length);
  return next === '' || /[\s.>:[]/.test(next);
}

function scopedKeyframes(
  prelude: string,
  body: string,
  prefix: string,
  allowedIds?: ReadonlySet<string>,
): string | undefined {
  const keyframes = /^@(?:-webkit-)?keyframes\s+([A-Za-z_][\w-]*)$/.exec(prelude);
  if (!keyframes?.[1]) return undefined;
  const rawName = keyframes[1];
  const scopedName = rawName.startsWith(`${prefix}-`) ? rawName : `${prefix}-${rawName}`;
  const steps: string[] = [];
  let inner = 0;
  while (inner < body.length) {
    const stepOpen = body.indexOf('{', inner);
    const stepClose = body.indexOf('}', stepOpen);
    if (stepOpen === -1 || stepClose === -1) break;
    const step = body.slice(inner, stepOpen).trim();
    const declarations = safeDeclarations(body.slice(stepOpen + 1, stepClose), allowedIds);
    if (/^(from|to|\d{1,3}(\.\d+)?%)(\s*,\s*(from|to|\d{1,3}(\.\d+)?%))*$/.test(step)) {
      steps.push(`${step}{${serialise(declarations, prefix)}}`);
    }
    inner = stepClose + 1;
  }
  return `@keyframes ${scopedName}{${steps.join('')}}`;
}

function blockAt(text: string, open: number): { body: string; end: number } | undefined {
  let depth = 0;
  let quote = '';
  for (let index = open; index < text.length; index += 1) {
    const character = text.charAt(index);
    if (quote !== '') {
      if (character === quote) quote = '';
    } else if (character === '"' || character === "'") quote = character;
    else if (character === '{') depth += 1;
    else if (character === '}') {
      depth -= 1;
      if (depth === 0) return { body: text.slice(open + 1, index), end: index + 1 };
    }
  }
  return undefined;
}

export function safeStyleSheet(
  css: string,
  scope: string,
  allowedIds?: ReadonlySet<string>,
): string {
  if (css.includes('\\') || css.includes('<') || !scope.startsWith('#')) return '';
  const prefix = scope.slice(1);
  const text = css.replace(/\/\*[\s\S]*?\*\//g, '');
  const rules: string[] = [];
  let at = 0;
  while (at < text.length) {
    const open = text.indexOf('{', at);
    const semicolon = text.indexOf(';', at);
    if (open === -1) break;
    if (semicolon !== -1 && semicolon < open) {
      at = semicolon + 1;
      continue;
    }
    const prelude = text.slice(at, open).trim();
    const block = blockAt(text, open);
    if (!block) break;
    at = block.end;
    if (prelude.startsWith('@')) {
      const rule = scopedKeyframes(prelude, block.body, prefix, allowedIds);
      if (rule) rules.push(rule);
      continue;
    }
    if (block.body.includes('{') || block.body.includes('@')) continue;
    const selectors = splitTopLevel(prelude, ',').map((selector) => selector.trim());
    if (selectors.some((selector) => !isScoped(selector, scope))) continue;
    const declarations = safeDeclarations(block.body, allowedIds);
    if (declarations.length > 0) {
      rules.push(`${selectors.join(',')}{${serialise(declarations, prefix)}}`);
    }
  }
  return rules.join('\n');
}
