/**
 * Static check: a colour is a token of the theme. Raw colour literals (`#fff`,
 * `rgb(…)`, `hsl(…)`, `oklch(…)` and the like) and the classes of Tailwind's own
 * palette (`bg-red-500`, `text-white`) are refused under `src` and in the HTML
 * entry points, but in the files of `COLOR_HOMES`, each with its reason. The list
 * is this constant, not a file of exceptions: a new home is a change of this code.
 *
 * A component and a style sheet are held closer, as they are where a colour is
 * most easily written by hand: outside its comments a `.svelte` file has no `#`
 * before three to eight hex digits, whatever stands around it, and neither it
 * nor a `.css` file gives a colour by its CSS name (`color: red`, `fill="white"`,
 * `bg-[tomato]`). A custom property may be given one (`--paper: white`): that is
 * a token being made.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { viewportFiles } from './viewport.ts';

/** The files where colours are written as values, and why. */
export const COLOR_HOMES: readonly { file: string; reason: string }[] = [
  { file: 'src/styles/app.css', reason: 'the tokens of the theme, light and dark' },
  { file: 'src/styles/print.css', reason: 'paper, ink and border tokens for @media print' },
  {
    file: 'src/lib/logic/display.ts',
    reason: "the browser's bar (`theme-color`), which no style of the page reaches",
  },
  { file: 'index.html', reason: "the same bar, set before the app's script runs" },
];

/** A hex colour where a value stands: in quotes, brackets, a list, or after a colon. */
const HEX = /(?<=['"`[(,]|:\s*)#(?:[0-9a-f]{8}|[0-9a-f]{6}|[0-9a-f]{3,4})(?![\w-])/gi;
/**
 * A hex colour among the other values of a declaration (`1px solid #ccc`, `0 0 0 1px #000`,
 * `linear-gradient(90deg, #fff, #000)`): after a space that follows another value, past the
 * colon of a property (one right after the colon is `HEX`'s). Not in a comment, where `#123`
 * is a card's number.
 */
const SPACED_HEX =
  /(?<=[\w-]\s*:[^;{}\n]*[^\s;{}:]\s+)#(?:[0-9a-f]{8}|[0-9a-f]{6}|[0-9a-f]{3,4})(?![\w-])/gi;
/**
 * Any hex colour of a component: no lookbehind for where a value stands, so an
 * unquoted attribute and text are held too. A character entity (`&#160;`), a
 * private member where it is read (`this.#fed`) or declared (`#fed = 1`,
 * `#fed: Map`, `#fed()`), and the fragment of an address written whole
 * (`page#add`) are not colours.
 */
const ANY_HEX = /(?<![\w.&])#[0-9a-f]{3,8}(?![\w-])(?!\s*(?:[:=(]|[?!]:))/gi;
/** A line that is a comment, or goes on one. */
const COMMENT = /^\s*(?:\/\/|\/?\*|<!--)/;
/** A colour written as a function of CSS. */
const FUNCTION = /\b(?:rgba?|hsla?|hwb|oklch|oklab|lab|lch)\(/gi;
const HUES =
  'red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose|slate|gray|zinc|neutral|stone';
const UTILITIES =
  'bg|text|border|ring|fill|stroke|outline|decoration|from|via|to|divide|shadow|accent|caret|placeholder';
/** A class of Tailwind's palette, in place of a token. */
const PALETTE = new RegExp(
  `(?<![\\w-])(?:${UTILITIES})-(?:(?:${HUES})-\\d{2,3}|black|white)(?![\\w-])`,
  'g',
);

/** The colours CSS has names for. */
const NAMED =
  'aliceblue|antiquewhite|aqua|aquamarine|azure|beige|bisque|black|blanchedalmond|blue|blueviolet|brown|burlywood|cadetblue|chartreuse|chocolate|coral|cornflowerblue|cornsilk|crimson|cyan|darkblue|darkcyan|darkgoldenrod|darkgray|darkgreen|darkgrey|darkkhaki|darkmagenta|darkolivegreen|darkorange|darkorchid|darkred|darksalmon|darkseagreen|darkslateblue|darkslategray|darkslategrey|darkturquoise|darkviolet|deeppink|deepskyblue|dimgray|dimgrey|dodgerblue|firebrick|floralwhite|forestgreen|fuchsia|gainsboro|ghostwhite|gold|goldenrod|gray|green|greenyellow|grey|honeydew|hotpink|indianred|indigo|ivory|khaki|lavender|lavenderblush|lawngreen|lemonchiffon|lightblue|lightcoral|lightcyan|lightgoldenrodyellow|lightgray|lightgreen|lightgrey|lightpink|lightsalmon|lightseagreen|lightskyblue|lightslategray|lightslategrey|lightsteelblue|lightyellow|lime|limegreen|linen|magenta|maroon|mediumaquamarine|mediumblue|mediumorchid|mediumpurple|mediumseagreen|mediumslateblue|mediumspringgreen|mediumturquoise|mediumvioletred|midnightblue|mintcream|mistyrose|moccasin|navajowhite|navy|oldlace|olive|olivedrab|orange|orangered|orchid|palegoldenrod|palegreen|paleturquoise|palevioletred|papayawhip|peachpuff|peru|pink|plum|powderblue|purple|rebeccapurple|red|rosybrown|royalblue|saddlebrown|salmon|sandybrown|seagreen|seashell|sienna|silver|skyblue|slateblue|slategray|slategrey|snow|springgreen|steelblue|tan|teal|thistle|tomato|turquoise|violet|wheat|white|whitesmoke|yellow|yellowgreen';
/** The properties, and the attributes of a drawing, that take a colour. */
const COLOURED =
  '(?:background(?:-color)?|(?:border|outline|column-rule|text-decoration)(?:-[a-z-]+)?|(?:caret-|accent-|stop-|flood-|lighting-)?color|fill|stroke|(?:box|text)-shadow)';
/** A named colour in the value of a declaration, once for it: not the name of a file or of a token. */
const NAMED_VALUE = new RegExp(
  `(?<![\\w[-])${COLOURED}\\s*:[^;{}\\n]*?(?<![\\w./#-])(?:${NAMED})(?![\\w(-])`,
  'gi',
);
/** One given to an attribute or to a style directive (`fill="white"`, `style:color={'red'}`). */
const NAMED_ATTRIBUTE = new RegExp(
  `(?<![\\w-])(?:style:)?${COLOURED}=(?:["'{\`]|\\{['"\`])*\\s*(?:${NAMED})(?![\\w(-])`,
  'gi',
);
/** One in a class of Tailwind with a value of its own (`bg-[tomato]`). */
const NAMED_CLASS = new RegExp(`(?:${UTILITIES})-\\[(?:color:)?(?:${NAMED})\\]`, 'gi');
/**
 * An address in CSS (`url("white.png")`, `url(#fade)`): what it names is a file or an
 * element, no colour. A `data:` one is a drawing written in place, searched as the rest.
 */
const ADDRESS = /\burl\(\s*(?!["']?\s*data:)(?:"[^"\n]*"|'[^'\n]*'|[^)"'\n]*)\s*\)/gi;

/**
 * What a line of `file` is searched for. A comment keeps the looser rule in
 * every file: `#123` there is a card's number, and its prose names colours.
 */
function patternsFor(file: string, line: string): RegExp[] {
  if (COMMENT.test(line)) return [HEX, FUNCTION, PALETTE];
  const named = [NAMED_VALUE, NAMED_ATTRIBUTE, NAMED_CLASS];
  if (file.endsWith('.svelte')) return [ANY_HEX, FUNCTION, PALETTE, ...named];
  const everywhere = [HEX, SPACED_HEX, FUNCTION, PALETTE];
  return file.endsWith('.css') ? [...everywhere, ...named] : everywhere;
}

/** The raw colours of `source`, one line each: `file:line: what`. */
export function findRawColors(file: string, source: string): string[] {
  if (COLOR_HOMES.some((home) => home.file === file)) return [];
  const found: string[] = [];
  source.split(/\r\n|\r|\n/).forEach((line, index) => {
    const read = line.replace(ADDRESS, 'url()');
    for (const pattern of patternsFor(file, line)) {
      for (const match of read.matchAll(pattern)) {
        found.push(
          `${file}:${index + 1}: \`${match[0]}\` is a raw colour; use a token of the theme`,
        );
      }
    }
  });
  return found;
}

/** Every checked file under `root`, and the raw colours found in them. */
export function checkColors(root: string): { files: string[]; problems: string[] } {
  const files = viewportFiles(root);
  const problems = files.flatMap((file) =>
    findRawColors(file, readFileSync(path.join(root, file), 'utf8')),
  );
  return { files, problems };
}
