/**
 * No line a reader sees tells them the server's state as the reason something failed:
 * its load, its room, what it runs at once or keeps waiting, its own caps, the names of
 * its configuration, or someone else's work. Those are ours to handle, not theirs to
 * act on; a line says what happened to the reader's content and what they can do.
 *
 * Read: every message of the web app (`messages/<locale>.json`) and of the Zotero
 * plugin (`tools/zotero-plugin/locale/<locale>/fvoci.ftl`, each value whole with its
 * continuation lines, and the English it falls back to in `modules/l10n.mjs`). What a
 * screen makes of a refusal at run time is tested where the screen is (for one,
 * `tests/ui/problem-line-sites.test.ts`). The server operator's own
 * screens (keys beginning `operator_`) keep the technical reason, and are the only keys
 * skipped. A line someone else's change to the reader's content explains (a newer
 * version, a deleted page, an editor) is about the content, and no pattern names it.
 */
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

const WEB_ROOT = path.resolve(import.meta.dirname, '../..');
const PLUGIN = path.resolve(WEB_ROOT, '../../tools/zotero-plugin');
const PLUGIN_LOCALES = path.join(PLUGIN, 'locale');
const PLUGIN_FALLBACKS = path.join(PLUGIN, 'modules/l10n.mjs');

/** The keys of the server operator's own screens. */
const OPERATOR_PREFIX = 'operator_';

/** What tells the server's state, and what it tells. */
const SERVER_STATE: readonly (readonly [pattern: RegExp, tells: string])[] = [
  // The names of the server's settings, or what its operator has or has not set up:
  // the operator's to set, in the operator's docs.
  [
    /FVOCI_|not configured|must (?:be )?configured?|설정되어 있지 않|설정해야/i,
    'a setting of the server',
  ],
  [/connected to (?:this|the) server|이 서버에는 [^.]*연결되지 않/i, 'a setting of the server'],
  // The server's own keys and caps, as the reason content was refused or cut.
  [/서버의 키|server's key/i, "the server's key"],
  [/서버 ?상한|안전 한도|server size limit|safe(?:ty)? (?:import )?limits/i, "the server's cap"],
  // Its queues.
  [/대기열|\bqueued?\b/i, 'a queue'],
  // Its load, room, slots and workers.
  [
    /server is busy|as many \w+ as it can|on the server|\bat (?:full )?capacity\b/i,
    "the server's load",
  ],
  [/받을 자리|\bno room\b|\bworkers?\b|일꾼/i, "the server's room"],
  // Other work in progress, someone else's or the server's, as the reason.
  [/진행 중이라|다른 (?:\S+ )?(?:올리기|저장|가져오기)(?:가|이) /, 'other work in progress'],
  [/\bother (?:large )?(?:saves|uploads|imports)\b/i, 'other work in progress'],
  // Files going up, no one's in particular: a line about the reader's own says "you".
  [/too many (?:files|uploads) (?:are|is)\b|올리는 파일이 너무 많/i, 'other work in progress'],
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

/**
 * The values of a Fluent file, each whole: a message's own with its continuation lines,
 * and an attribute's (`.label = …`) under its message's key.
 */
function fluentLines(file: string, source = readFileSync(file, 'utf8')): Line[] {
  const lines: Line[] = [];
  let key = '';
  let current: Line | undefined;
  for (const line of source.split(/\r?\n/)) {
    const message = /^([A-Za-z][\w-]*)\s*=\s*(.*)$/.exec(line);
    const attribute = /^\s+\.[\w-]+\s*=\s*(.*)$/.exec(line);
    const more = /^\s+(\S.*)$/.exec(line);
    if (message?.[1] !== undefined) {
      key = message[1];
      current = { file, key, text: message[2] ?? '' };
      lines.push(current);
    } else if (attribute && key) {
      current = { file, key, text: attribute[1] ?? '' };
      lines.push(current);
    } else if (more?.[1] !== undefined && current) {
      current.text = `${current.text} ${more[1]}`.trim();
    } else {
      current = undefined;
    }
  }
  return lines.filter((one) => one.text !== '');
}

/** The English the plugin says where Fluent is not there (`FALLBACK_MESSAGES`). */
function fallbackLines(file: string, source = readFileSync(file, 'utf8')): Line[] {
  const start = source.indexOf('FALLBACK_MESSAGES');
  const table = source.slice(start, source.indexOf('});', start));
  return [...table.matchAll(/^\s*"([\w-]+)":\s*("(?:[^"\\]|\\.)*"),?\s*$/gm)].map((entry) => ({
    file,
    key: entry[1] ?? '',
    text: JSON.parse(entry[2] ?? '""') as string,
  }));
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
    ...fallbackLines(PLUGIN_FALLBACKS),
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

  it('is found in what a setting lacks, in a server at capacity, and in files going up', () => {
    const lines: Line[] = [
      { file: 'en.json', key: 'one', text: 'The server operator must configure a key first.' },
      { file: 'ko.json', key: 'one', text: '서버 운영자가 키를 먼저 설정해야 합니다.' },
      { file: 'en.json', key: 'two', text: 'No mail service is connected to this server.' },
      { file: 'ko.json', key: 'two', text: '이 서버에는 메일 서비스가 연결되지 않았습니다.' },
      { file: 'en.json', key: 'three', text: 'The service is at capacity. Try again later.' },
      { file: 'en.json', key: 'four', text: 'Too many files are being uploaded. Try again.' },
      {
        file: 'ko.json',
        key: 'four',
        text: '올리는 파일이 너무 많습니다. 끝난 뒤에 다시 해 보세요.',
      },
      { file: 'en.json', key: 'kept', text: 'You have many uploads in progress. Try again soon.' },
      { file: 'en.json', key: 'kept', text: 'Public links are turned off on this server.' },
    ];
    expect(serverState(lines).map((found) => found.split(':')[0])).toEqual([
      'en.json one',
      'ko.json one',
      'en.json two',
      'ko.json two',
      'en.json three',
      'en.json four',
      'ko.json four',
    ]);
  });

  it('reads a Fluent value whole across its lines, and the plugin’s English fallbacks', () => {
    const fluent = fluentLines(
      'x.ftl',
      'Fvoci-Busy = It failed because\n    the server is busy.\n    .label = Workers\n        are all taken\n',
    );
    expect(fluent.map((line) => line.text)).toEqual([
      'It failed because the server is busy.',
      'Workers are all taken',
    ]);
    expect(serverState(fluent)).toHaveLength(2);
    const fallbacks = fallbackLines(
      'l10n.mjs',
      'const FALLBACK_MESSAGES = Object.freeze({\n  "fvoci-x": "The server is busy.",\n});\n',
    );
    expect(serverState(fallbacks).map((found) => found.split(':')[0])).toEqual([
      'l10n.mjs fvoci-x',
    ]);
  });

  it('is in none of the messages of the web app and the Zotero plugin', () => {
    const lines = readerLines();
    expect(lines.length).toBeGreaterThan(10_000);
    expect(serverState(lines)).toEqual([]);
  });
});
