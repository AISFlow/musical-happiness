/**
 * No line a reader sees tells them the server's state as the reason something failed:
 * its load, its room, what it runs at once or keeps waiting, its own caps, the names of
 * its configuration, or someone else's work. Those are ours to handle, not theirs to
 * act on; a line says what happened to the reader's content and what they can do.
 *
 * Read: every message of the web app (`messages/<locale>.json`) and of the Zotero
 * plugin (`tools/zotero-plugin/locale/<locale>/fvoci.ftl`). The server operator's own
 * screens (keys beginning `operator_`) keep the technical reason, and are the only keys
 * skipped. A line someone else's change to the reader's content explains (a newer
 * version, a deleted page, an editor) is about the content, and no pattern names it.
 */
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

const WEB_ROOT = path.resolve(import.meta.dirname, '../..');
const PLUGIN_LOCALES = path.resolve(WEB_ROOT, '../../tools/zotero-plugin/locale');

/** The keys of the server operator's own screens. */
const OPERATOR_PREFIX = 'operator_';

/** What tells the server's state, and what it tells. */
const SERVER_STATE: readonly (readonly [pattern: RegExp, tells: string])[] = [
  // The names of the server's settings: the operator's to set, in the operator's docs.
  [/FVOCI_|not configured|설정되어 있지 않/i, 'a setting of the server'],
  // The server's own keys and caps, as the reason content was refused or cut.
  [/서버의 키|server's key/i, "the server's key"],
  [/서버 ?상한|안전 한도|server size limit|safe(?:ty)? (?:import )?limits/i, "the server's cap"],
  // Its queues.
  [/대기열|\bqueued?\b/i, 'a queue'],
  // Its load, room, slots and workers.
  [/server is busy|as many \w+ as it can|on the server/i, "the server's load"],
  [/받을 자리|\bno room\b|\bworkers?\b|일꾼/i, "the server's room"],
  // Other work in progress, someone else's or the server's, as the reason.
  [/진행 중이라|다른 (?:\S+ )?(?:올리기|저장|가져오기)(?:가|이) /, 'other work in progress'],
  [/\bother (?:large )?(?:saves|uploads|imports)\b/i, 'other work in progress'],
  // The server as the one that did not take or did not answer: the reader is told
  // what happened to their content instead.
  [/서버가 [^.]*?(?:받지|받는|받을 수 없|응답하지)/, 'the server refusing'],
  [/\bthe server (?:did not|does not|takes|runs|has no|is running)\b/i, 'the server refusing'],
];

interface Line {
  file: string;
  key: string;
  text: string;
}

/** The texts of a message: the message itself, or every text among its variants. */
function textsOf(message: unknown): string[] {
  if (typeof message === 'string') return [message];
  if (typeof message === 'object' && message !== null) {
    return Object.values(message).flatMap(textsOf);
  }
  return [];
}

function messageLines(file: string): Line[] {
  const messages = JSON.parse(readFileSync(file, 'utf8')) as Record<string, unknown>;
  return Object.entries(messages)
    .filter(([key]) => key !== '$schema')
    .flatMap(([key, message]) => textsOf(message).map((text) => ({ file, key, text })));
}

/** The values of a Fluent file, an attribute's (`.label = …`) under its message's key. */
function fluentLines(file: string): Line[] {
  const lines: Line[] = [];
  let key = '';
  for (const line of readFileSync(file, 'utf8').split(/\r?\n/)) {
    const message = /^([a-z0-9-]+)\s*=\s*(.*)$/.exec(line);
    const more = /^\s+(?:\.[a-z-]+\s*=\s*)?(\S.*)$/.exec(line);
    if (message?.[1] !== undefined) {
      key = message[1];
      if (message[2]) lines.push({ file, key, text: message[2] });
    } else if (more?.[1] !== undefined && key) {
      lines.push({ file, key, text: more[1] });
    }
  }
  return lines;
}

/** Every line a reader sees, by file and key. */
function readerLines(): Line[] {
  const messages = path.join(WEB_ROOT, 'messages');
  return [
    ...readdirSync(messages)
      .filter((name) => name.endsWith('.json'))
      .flatMap((name) => messageLines(path.join(messages, name))),
    ...readdirSync(PLUGIN_LOCALES).flatMap((locale) =>
      fluentLines(path.join(PLUGIN_LOCALES, locale, 'fvoci.ftl')),
    ),
  ];
}

/** The lines that tell the server's state, each with what it tells. */
function serverState(lines: readonly Line[]): string[] {
  return lines.flatMap(({ file, key, text }) => {
    if (key.startsWith(OPERATOR_PREFIX)) return [];
    const told = SERVER_STATE.find(([pattern]) => pattern.test(text));
    if (!told) return [];
    return [`${path.relative(WEB_ROOT, file)} ${key}: ${told[1]}: ${text}`];
  });
}

describe('the server’s state in a line a reader sees', () => {
  it('is found in the line that told a reader of other saves, and not on the operator’s screens', () => {
    const lines: Line[] = [
      {
        file: 'ko.json',
        key: 'app_problem_large_bodies_busy',
        text: '서버에서 다른 큰 저장이 진행 중이라 변경을 저장하지 못해 되돌렸습니다.',
      },
      {
        file: 'en.json',
        key: 'org_ai_refused_secret_key',
        text: 'The server has no FVOCI_SECRET_KEY.',
      },
      {
        file: 'en.json',
        key: 'operator_mail_err_no_key',
        text: 'The server has no FVOCI_SECRET_KEY.',
      },
      { file: 'en.json', key: 'file_version_stale', text: 'Somebody else uploaded a new version.' },
    ];
    expect(serverState(lines).map((found) => found.split(':')[0])).toEqual([
      'ko.json app_problem_large_bodies_busy',
      'en.json org_ai_refused_secret_key',
    ]);
  });

  it('is in none of the messages of the web app and the Zotero plugin', () => {
    const lines = readerLines();
    expect(lines.length).toBeGreaterThan(10_000);
    expect(serverState(lines)).toEqual([]);
  });
});
