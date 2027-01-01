/**
 * Turns the markup of a drawn diagram into a picture that is safe to show.
 *
 * The diagram library takes text that one user wrote and gives back an SVG
 * picture as a string, which is then shown to other users. The library
 * cleans its own output, but what it lets through is decided there and may
 * change with a version. So the string is not trusted: it is read into a
 * document of its own, where nothing runs and nothing is fetched, and the
 * picture that goes into the page is built anew, element by element, from
 * the lists in this file, and its styles from those of `safe-svg-style.ts`.
 * What is not on a list is not copied.
 *
 * What cannot get through, whatever the library does:
 *
 * - scripts, and any attribute that holds a script (`on…`);
 * - links (`<a>` is dropped; what it holds is kept);
 * - anything that names an address outside the picture: `<image>`,
 *   `<feImage>`, `href` and `xlink:href` other than `#name` defined in the
 *   picture itself, `url(…)` other than `url(#name)` defined in the picture
 *   itself, `@import`, `@font-face`;
 * - `<foreignObject>` and with it every HTML element;
 * - style rules, animations, IDs, or utility classes that reach outside the
 *   picture (every selector starts with `#rootId` without sibling combinators,
 *   every inner `id` carries `rootId` as prefix or suffix, `@keyframes` and
 *   inline/sheet `animation` names are prefixed with `rootId-`, and layout
 *   escape properties are excluded while `.doc-diagram` enforces CSS containment).
 *
 * THIS IS THE ONE FILE of the read-only view that turns a string into
 * elements (the parser below). tests/editor/render-imports.test.ts names it
 * as the exception and keeps every other file free of such calls.
 */

import {
  hasUncopiedUrlTarget,
  isSafeCssValue,
  MAX_VALUE_LENGTH,
  safeDeclarations,
  safeStyleSheet,
  scopeAnimationValue,
} from './safe-svg-style.ts';

export { isSafeCssValue, safeDeclarations, safeStyleSheet } from './safe-svg-style.ts';

const SVG_NAMESPACE = 'http://www.w3.org/2000/svg';

/** What a picture may be made of. Everything else (`feImage`, `foreignObject`, `script`) is dropped. */
const ELEMENTS = new Set(
  [
    // Structure and reusable definitions
    'svg g defs symbol marker clipPath mask pattern linearGradient radialGradient stop',
    // Shapes, text, accessibility labels, and local `<use>` / `<style>`
    'path rect circle ellipse line polyline polygon text tspan textPath title desc switch use style',
    // Filters operating strictly on the picture itself (`feImage` fetches and is excluded)
    'filter feDropShadow feGaussianBlur feOffset feMerge feMergeNode feFlood feComposite feColorMatrix feBlend',
  ]
    .join(' ')
    .split(' '),
);

/** Parser fallback map for newer mixed-case SVG elements (`fedropshadow` -> `feDropShadow`). */
const ELEMENT_NAMES = new Map(Array.from(ELEMENTS, (name) => [name.toLowerCase(), name]));
/** Dropped, keeping its children in place: a link around a label. */
const UNWRAPPED = new Set(['a']);
/** Elements permitted to reference another element inside the same picture via `#name`. */
const REFERENCING = new Set(['use', 'textPath', 'linearGradient', 'radialGradient', 'pattern']);

const ATTRIBUTES = new Set(
  [
    'class id role style xml:space data-look viewBox preserveAspectRatio width height',
    // Geometry
    'x y x1 y1 x2 y2 cx cy r rx ry dx dy d points transform transform-origin pathLength rotate',
    'textLength lengthAdjust startOffset markerWidth markerHeight markerUnits refX refY orient',
    // Gradients, patterns, clips, masks, and filter primitives
    'gradientUnits gradientTransform spreadMethod fx fy offset patternUnits patternContentUnits patternTransform',
    'clipPathUnits maskUnits maskContentUnits filterUnits primitiveUnits stdDeviation flood-color flood-opacity',
    'in in2 result mode operator k1 k2 k3 k4 type values fill fill-opacity fill-rule',
    // Stroke, visibility, and typography
    'stroke stroke-width stroke-opacity stroke-dasharray stroke-dashoffset stroke-linecap stroke-linejoin stroke-miterlimit',
    'opacity color stop-color stop-opacity clip-path clip-rule mask filter marker-start marker-mid marker-end',
    'overflow visibility display vector-effect shape-rendering paint-order',
    'font-family font-size font-style font-weight font-variant text-anchor text-decoration',
    'dominant-baseline alignment-baseline baseline-shift letter-spacing word-spacing writing-mode',
  ]
    .join(' ')
    .split(' '),
);

/** Safe non-IDREF ARIA attributes and local-only IDREF ARIA attributes. */
const ARIA_TEXT_ATTRIBUTES = new Set([
  'aria-label',
  'aria-roledescription',
  'aria-description',
  'aria-hidden',
]);
const ARIA_IDREF_ATTRIBUTES = new Set(['aria-labelledby', 'aria-describedby']);
const NAME = /^[\p{L}\p{N}_][\p{L}\p{N}_.:-]{0,199}$/u;
const CLASS_TOKENS = /^[A-Za-z0-9_\s-]+$/;
const LOCAL_REFERENCE = /^#[\p{L}\p{N}_][\p{L}\p{N}_.:-]{0,199}$/u;
const [MAX_DEPTH, MAX_ELEMENTS, MAX_ARIA_LENGTH] = [64, 50_000, 1000];

export interface SafeSvgOptions {
  document?: Document | undefined;
  expectedId?: string | undefined;
}

function isSafeAriaText(value: string): boolean {
  if (value.length > MAX_ARIA_LENGTH) return false;
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 32 || code === 60 || code === 62) return false;
  }
  return true;
}

/** Inner IDs carry `rootId` as prefix (`${rootId}-…`) or suffix (`…-${rootId}` for Mermaid markers). */
function isInnerScopedId(id: string, rootId: string): boolean {
  const ok = id.length > rootId.length + 1 && NAME.test(id);
  const pre = id.startsWith(`${rootId}-`) || id.startsWith(`${rootId}_`);
  const suf = id.endsWith(`-${rootId}`) || id.endsWith(`_${rootId}`);
  return ok && (pre || suf);
}

function applyInlineStyle(
  target: SVGElement,
  rawStyle: string,
  rootId: string,
  allowedIds?: ReadonlySet<string>,
): void {
  target.removeAttribute('style');
  for (const [property, declared] of safeDeclarations(rawStyle, allowedIds)) {
    const important = /\s*!important$/i.test(declared);
    const clean = scopeAnimationValue(property, declared.replace(/\s*!important$/i, ''), rootId);
    target.style.setProperty(property, clean, important ? 'important' : '');
  }
}

function copySvgAttributes(
  source: Element,
  target: Element,
  rootId: string,
  isRoot: boolean,
  copiedIds: Set<string>,
): void {
  for (const { name, value } of Array.from(source.attributes)) {
    if (value.length > MAX_VALUE_LENGTH) continue;
    if (name === 'href' || name === 'xlink:href') {
      if (REFERENCING.has(source.localName) && LOCAL_REFERENCE.test(value)) {
        target.setAttribute('href', value);
      }
    } else if (ARIA_TEXT_ATTRIBUTES.has(name)) {
      if (isSafeAriaText(value)) target.setAttribute(name, value);
    } else if (ARIA_IDREF_ATTRIBUTES.has(name)) {
      if (value.length <= MAX_ARIA_LENGTH) target.setAttribute(name, value);
    } else if (!ATTRIBUTES.has(name)) continue;
    else if (name === 'id') {
      if (isRoot ? value === rootId : isInnerScopedId(value, rootId)) {
        target.setAttribute('id', value);
        copiedIds.add(value);
      }
    } else if (name === 'class') {
      if (CLASS_TOKENS.test(value)) target.setAttribute('class', value);
    } else if (name === 'style') applyInlineStyle(target as SVGElement, value, rootId);
    else if (isSafeCssValue(value)) target.setAttribute(name, value);
  }
}

function cleanDanglingReferences(
  svgElement: SVGSVGElement,
  rootId: string,
  scope: string,
  copiedIds: ReadonlySet<string>,
): void {
  for (const referencing of Array.from(svgElement.querySelectorAll('[href]'))) {
    const href = referencing.getAttribute('href') ?? '';
    if (!href.startsWith('#') || !copiedIds.has(href.slice(1))) {
      if (referencing.localName === 'use') referencing.remove();
      else referencing.removeAttribute('href');
    }
  }
  for (const node of [svgElement, ...Array.from(svgElement.querySelectorAll('*'))]) {
    if (node.localName === 'style') {
      const filtered = safeStyleSheet(node.textContent, scope, copiedIds);
      if (filtered === '') node.remove();
      else node.textContent = filtered;
      continue;
    }
    for (const { name, value } of Array.from(node.attributes)) {
      if (ARIA_IDREF_ATTRIBUTES.has(name)) {
        const kept = value.split(/\s+/).filter((id) => id !== '' && copiedIds.has(id));
        if (kept.length === 0) node.removeAttribute(name);
        else node.setAttribute(name, kept.join(' '));
      } else if (name === 'style') {
        if (hasUncopiedUrlTarget(value, copiedIds)) {
          applyInlineStyle(node as SVGElement, value, rootId, copiedIds);
        }
      } else if (name !== 'id' && name !== 'href' && hasUncopiedUrlTarget(value, copiedIds)) {
        node.removeAttribute(name);
      }
    }
  }
}

/**
 * The picture, rebuilt from what is allowed; undefined when the markup is
 * not one SVG picture, or is too large or too deep to be one.
 */
export function safeSvg(markup: string, options: SafeSvgOptions = {}): SVGSVGElement | undefined {
  const page = options.document ?? document;
  const parsed = new DOMParser().parseFromString(markup, 'text/html');
  const root = parsed.body.firstElementChild;
  if (parsed.body.children.length !== 1 || !root) return undefined;
  if (root.localName !== 'svg' || root.namespaceURI !== SVG_NAMESPACE) return undefined;
  if (root.childElementCount >= MAX_ELEMENTS) return undefined;
  const rootId = root.getAttribute('id') ?? '';
  if (!NAME.test(rootId)) return undefined;
  if (options.expectedId !== undefined && rootId !== options.expectedId) return undefined;
  const scope = `#${rootId}`;

  const seen = { count: 0, tooLarge: false };
  const copiedIds = new Set<string>([rootId]);

  function copy(source: Element, depth: number, isRoot = false): Node | undefined {
    if (seen.tooLarge) return undefined;
    seen.count += 1;
    if (seen.count > MAX_ELEMENTS || depth > MAX_DEPTH) {
      seen.tooLarge = true;
      return undefined;
    }
    if (source.namespaceURI !== SVG_NAMESPACE) return undefined;
    if (UNWRAPPED.has(source.localName)) {
      const kept = page.createDocumentFragment();
      copyChildren(source, kept, depth);
      return kept;
    }
    const name = ELEMENT_NAMES.get(source.localName.toLowerCase());
    if (name === undefined) return undefined;

    const target = page.createElementNS(SVG_NAMESPACE, name);
    copySvgAttributes(source, target, rootId, isRoot, copiedIds);
    if (name === 'style') {
      const rules = safeStyleSheet(source.textContent, scope);
      if (rules === '') return undefined;
      target.append(page.createTextNode(rules));
      return target;
    }
    if (name === 'use' && !target.hasAttribute('href')) return undefined;
    copyChildren(source, target, depth);
    return target;
  }

  function copyChildren(source: Element, target: ParentNode, depth: number): void {
    for (const child of Array.from(source.childNodes)) {
      if (child.nodeType === 3) target.append(page.createTextNode(child.nodeValue ?? ''));
      else if (child.nodeType === 1) {
        const copied = copy(child as Element, depth + 1);
        if (copied) target.append(copied);
      }
    }
  }

  const picture = copy(root, 1, true);
  if (seen.tooLarge || !picture) return undefined;
  const svgElement = picture as SVGSVGElement;
  cleanDanglingReferences(svgElement, rootId, scope, copiedIds);
  return svgElement;
}
