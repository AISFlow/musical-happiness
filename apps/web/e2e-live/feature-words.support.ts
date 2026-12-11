/**
 * The words of a lazy feature, as the chunks a page loads hold them. A chunk of strings
 * is named by its hash, not by the feature, so a spec that a page loads none of a
 * feature's words reads what its scripts hold: the English text of each message that
 * only the feature's own modules name (`messageReferences`, as the key check reads them).
 */
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

import type { APIRequestContext, Page } from '@playwright/test';

import { messageReferences, messagesByKey, messageTexts } from '../tools/i18n/keys.ts';

const WEB_ROOT = path.resolve(import.meta.dirname, '..');
const SOURCE_ROOT = path.join(WEB_ROOT, 'src');
const GENERATED_ROOT = path.join(SOURCE_ROOT, 'lib/i18n/paraglide');
const SOURCE_FILE = /\.(?:ts|svelte|js)$/;

/** A text a script holds as it is written: long enough to be the message's, and nothing escaped or put in. */
const PLAIN_TEXT = /^[\x20-\x7e]{16,}$/;
const ESCAPED_OR_PUT_IN = /["'`\\${}]/;

function sourceFiles(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const file = path.join(directory, entry.name);
    if (entry.isDirectory()) return file === GENERATED_ROOT ? [] : sourceFiles(file);
    return SOURCE_FILE.test(entry.name) ? [file] : [];
  });
}

/**
 * The English texts of the messages that the modules under `folder` (from `src/`) name
 * and no other module does, those a script holds as written.
 */
export function featureOnlyTexts(folder: string): string[] {
  const inside = path.join(SOURCE_ROOT, folder) + path.sep;
  const named = new Map<string, boolean>();
  for (const file of sourceFiles(SOURCE_ROOT)) {
    const own = file.startsWith(inside);
    for (const key of messageReferences(readFileSync(file, 'utf8'))) {
      named.set(key, (named.get(key) ?? true) && own);
    }
  }
  const english = messagesByKey(
    JSON.parse(readFileSync(path.join(WEB_ROOT, 'messages/en.json'), 'utf8')),
  );
  return [...named]
    .filter(([, only]) => only)
    .flatMap(([key]) => messageTexts(english.get(key)))
    .filter((text) => PLAIN_TEXT.test(text) && !ESCAPED_OR_PUT_IN.test(text));
}

/** The scripts `page` asks for from here on, by address. */
export function watchScripts(page: Page): string[] {
  const scripts: string[] = [];
  page.on('request', (request) => {
    if (/\/static\/[^/?]+\.js(?:\?|$)/.test(request.url())) scripts.push(request.url());
  });
  return scripts;
}

/** How many scripts `textsIn` fetches at once: one at a time, a page's 270 took 11 seconds. */
const FETCHES_AT_ONCE = 16;

/**
 * Which of `texts` the scripts at `addresses` hold, each once. A script is fetched again
 * rather than read from its response: its name holds its hash, so it is the same bytes,
 * and a body the browser has let go of cannot be read. Throws when a script is not served.
 */
export async function textsIn(
  request: APIRequestContext,
  addresses: readonly string[],
  texts: readonly string[],
): Promise<string[]> {
  const left = [...new Set(addresses)];
  const found = new Set<string>();
  const readLeft = async (): Promise<void> => {
    for (let address = left.pop(); address !== undefined; address = left.pop()) {
      const response = await request.get(address);
      if (!response.ok()) throw new Error(`${address}: ${response.status()}`);
      const script = await response.text();
      for (const text of texts) if (script.includes(text)) found.add(text);
    }
  };
  await Promise.all(Array.from({ length: FETCHES_AT_ONCE }, readLeft));
  return [...found];
}
