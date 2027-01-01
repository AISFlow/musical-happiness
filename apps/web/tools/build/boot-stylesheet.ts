/**
 * The stylesheet every page waits for (`static/index-*.css`), measured at the end of a build:
 * its size, and the rules for filled-in fields it must not repeat. `precompress` (output.ts)
 * fails the build for what is found here.
 */
import { readdir, readFile } from 'node:fs/promises';
import path from 'node:path';

import type { AST } from 'svelte/compiler';

/**
 * The most bytes the stylesheet every page waits for (`static/index-*.css`) may have, before
 * compression. It was 181,966 when this was set; it is only ever lowered.
 */
export const BOOT_CSS_MAX_BYTES = 186_000;

const AUTOFILL = ':-webkit-autofill';

type Parse = (css: string) => Pick<AST.CSS.StyleSheet, 'children'>;

/**
 * Where the sheets have more than one rule for the vendor's autofill name between them, by
 * at-rule and by what a selector has before the field (`.dark`). One rule is written for every
 * field there: a list with a vendor's name in it is built as a rule for each of its selectors,
 * which once was 72.
 */
function repeatedAutofill(sheets: readonly string[], parse: Parse): string[] {
  const rules = new Map<string, number>();
  const read = (css: string, nodes: readonly AST.CSS.Node[], within: string): void => {
    for (const node of nodes) {
      if (node.type === 'Atrule') {
        read(css, node.block?.children ?? [], `${within}@${node.name} ${node.prelude} `);
      } else if (node.type === 'Rule') {
        const places = node.prelude.children
          .filter(({ start, end }) => css.slice(start, end).includes(AUTOFILL))
          .map(({ start, children }) => css.slice(start, children.at(-1)?.start).trim());
        for (const place of new Set(places)) {
          const key = `${within}${place} ${AUTOFILL}`.replace(/\s+/g, ' ').trim();
          rules.set(key, (rules.get(key) ?? 0) + 1);
        }
        read(
          css,
          node.block.children,
          `${within}${css.slice(node.prelude.start, node.prelude.end)} `,
        );
      }
    }
  };
  for (const css of sheets) read(css, parse(css).children, '');
  return [...rules].filter(([, count]) => count > 1).map(([key, count]) => `${count} × ${key}`);
}

/** The size of the boot stylesheet of a build, and what is wrong with it. */
export async function bootStylesheet(
  staticDirectory: string,
): Promise<{ bytes: number; problems: string[] }> {
  const { parseCss } = await import('svelte/compiler');
  const names = (await readdir(staticDirectory)).filter((name) => /^index-.*\.css$/.test(name));
  const sheets = await Promise.all(names.map((name) => readFile(path.join(staticDirectory, name))));
  const bytes = sheets.reduce((sum, sheet) => sum + sheet.length, 0);
  const problems: string[] = [];
  if (names.length === 0) problems.push('no boot stylesheet static/index-*.css to measure');
  if (bytes > BOOT_CSS_MAX_BYTES) {
    problems.push(
      `the boot stylesheet (${names.join(', ')}) has ${bytes} bytes, ${bytes - BOOT_CSS_MAX_BYTES} more than the ${BOOT_CSS_MAX_BYTES} it may have (BOOT_CSS_MAX_BYTES); rules only a lazy feature needs go into a sheet that feature imports`,
    );
  }
  const repeated = repeatedAutofill(sheets.map(String), parseCss);
  if (repeated.length > 0) {
    problems.push(
      `the boot stylesheet repeats rules for ${AUTOFILL}; write one for every field:\n  ${repeated.join('\n  ')}`,
    );
  }
  return { bytes, problems };
}
