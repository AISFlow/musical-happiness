/**
 * Regression guard verifying that web logic, state, and feature modules consume
 * generated `$lib/api/contract-bounds.ts` instead of duplicating server limits.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import {
  AI,
  AUTOMATIONS,
  CANVAS,
  CARDS,
  CATALOG,
  DIARY,
  FORMS,
  FSRS,
  GRAPH,
  HANDLE,
  IMPORTS,
  JOURNAL,
  LATEX,
  NAMES,
  PAGINATION,
  PASSWORD,
  PERSON_NAME,
  RELATIONS,
  SEARCH,
  TIME_ENTRY,
  TITLES,
  TRIP,
} from '$lib/api/contract-bounds.ts';
import {
  ACTIONS_MAX,
  AUTOMATIONS_MAX,
  CONDITIONS_MAX,
  DAYS_MAX,
  NAME_MAX,
  NOTIFY_MAX,
  TEXT_MAX,
} from '$lib/features/automations/rule-draft.ts';
import {
  CANVAS_COORDINATE_MAX,
  CANVAS_POSITIONS_MAX,
  storedPositions,
} from '$lib/features/canvas/canvas.ts';
import {
  COVER_MAX_BYTES,
  MAX_TAG_CHARS,
  MAX_TAGS,
  NOTES_MAX,
  ONE_LINER_MAX,
  TITLE_MAX,
} from '$lib/features/catalog/catalog.ts';
import { MAX_FOLDER_FILES } from '$lib/features/shell/folder-zip.ts';
import { MAX_CARD_DEPTH } from '$lib/logic/card-hierarchy.ts';
import {
  CARD_ID_PREFIX_MAX_CHARS,
  CARD_ID_PREFIX_MIN_CHARS,
  CARD_ID_PREFIX_PATTERN,
} from '$lib/logic/card-numbers.ts';
import { CARD_ORDER_MAX_CHARS } from '$lib/logic/card-places.ts';
import { parseClozeSegments } from '$lib/logic/fsrs-cloze.ts';
import { FORM_FIELDS_MAX } from '$lib/logic/intake-form.ts';
import { LANGUAGE_MAX_LENGTH } from '$lib/logic/language.ts';
import { hasMathTokens } from '$lib/logic/math-tokens.ts';
import { PAGE_TITLE_MAX } from '$lib/logic/page-tree.ts';
import {
  deriveHandleBase,
  MAXIMUM_PASSWORD_BYTES,
  MINIMUM_PASSWORD_LENGTH,
  TWO_CLASS_MINIMUM_PASSWORD_LENGTH,
} from '$lib/logic/password-policy.ts';
import { MAX_CREDENTIALS } from '$lib/logic/person-names.ts';
import { RELATION_LAG_MAX, RELATION_LAG_MIN, RELATION_LIMIT } from '$lib/logic/relations.ts';
import { TIME_MAX_TIMESTAMP, TIME_NOTE_MAX_CHARS } from '$lib/logic/time.ts';
import { isValidTripCurrency, parseMoney, toHomeMinor } from '$lib/logic/trip-settle.ts';
import { DISPLAY_NAME_MAX_LENGTH } from '$lib/logic/users.ts';
import {
  AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS,
  AI_AUTOFILL_MAX_CARDS,
  AI_AUTOFILL_OFFERED_OPTIONS_MAX,
  AI_MAX_PROMPT_CHARS,
  AI_WORKSPACE_QUESTION_MAX_CHARS,
  AI_WORKSPACE_SCOPE_CONTAINERS_MAX,
} from '$lib/state/assistant.ts';
import { NOTE_MAX_CHARS } from '$lib/state/diary-types.ts';
import { GRAPH_DEFAULT_LIMIT, GRAPH_LOCAL_MAX_NODES } from '$lib/state/graph-types.ts';
import {
  JOURNAL_MAX_TAGS,
  JOURNAL_TAG_MAX_CHARS,
  JOURNAL_TITLE_MAX_CHARS,
} from '$lib/state/journal-types.ts';
import { MAX_PER_PAGE } from '$lib/state/page-reads.ts';
import { SITE_SEARCH_MAX_CHARS } from '$lib/state/site-reader.ts';

const WEB_ROOT = path.resolve(import.meta.dirname, '../..');

function readSource(relPath: string): string {
  return readFileSync(path.join(WEB_ROOT, relPath), 'utf8');
}

const CONTRACT_BOUNDS_IMPORT = /from\s+['"]\$lib\/api\/contract-bounds\.ts['"]/;

const MIGRATED_LOGIC_AND_STATE_MODULES = [
  'src/lib/features/automations/rule-draft.ts',
  'src/lib/state/assistant.ts',
  'src/lib/logic/person-names.ts',
  'src/lib/logic/password-policy.ts',
  'src/lib/logic/users.ts',
  'src/lib/logic/language.ts',
  'src/lib/features/catalog/catalog.ts',
  'src/lib/logic/page-tree.ts',
  'src/lib/logic/intake-form.ts',
  'src/lib/features/canvas/canvas.ts',
  'src/lib/state/site-reader.ts',
  'src/lib/logic/card-places.ts',
  'src/lib/logic/card-numbers.ts',
  'src/lib/logic/card-hierarchy.ts',
  'src/lib/logic/relations.ts',
  'src/lib/logic/time.ts',
  'src/lib/state/journal-types.ts',
  'src/lib/state/diary-types.ts',
  'src/lib/state/graph-types.ts',
  'src/lib/state/page-reads.ts',
  'src/lib/logic/fsrs-cloze.ts',
  'src/lib/logic/math-tokens.ts',
  'src/lib/logic/trip-settle.ts',
  'src/lib/features/shell/folder-zip.ts',
] as const;

describe('web contract-bounds consumer guards', () => {
  it('imports contract-bounds.ts in every migrated logic, state, and feature TS module', () => {
    for (const relPath of MIGRATED_LOGIC_AND_STATE_MODULES) {
      expect(readSource(relPath), relPath).toMatch(CONTRACT_BOUNDS_IMPORT);
    }
  });

  it('matches exported values and runtime boundaries against contract-bounds.ts', () => {
    expect({
      AUTOMATIONS_MAX,
      NAME_MAX,
      CONDITIONS_MAX,
      ACTIONS_MAX,
      TEXT_MAX,
      DAYS_MAX,
      NOTIFY_MAX,
    }).toEqual({
      AUTOMATIONS_MAX: AUTOMATIONS.perBoard,
      NAME_MAX: AUTOMATIONS.nameMaxChars,
      CONDITIONS_MAX: AUTOMATIONS.conditionsMax,
      ACTIONS_MAX: AUTOMATIONS.actionsMax,
      TEXT_MAX: AUTOMATIONS.textMaxChars,
      DAYS_MAX: AUTOMATIONS.daysMax,
      NOTIFY_MAX: AUTOMATIONS.notifyMax,
    });

    expect({
      AI_MAX_PROMPT_CHARS,
      AI_WORKSPACE_QUESTION_MAX_CHARS,
      AI_WORKSPACE_SCOPE_CONTAINERS_MAX,
      AI_AUTOFILL_MAX_CARDS,
      AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS,
      AI_AUTOFILL_OFFERED_OPTIONS_MAX,
    }).toEqual({
      AI_MAX_PROMPT_CHARS: AI.assistPromptMaxChars,
      AI_WORKSPACE_QUESTION_MAX_CHARS: AI.workspaceQuestionMaxChars,
      AI_WORKSPACE_SCOPE_CONTAINERS_MAX: AI.workspaceScopeContainersMax,
      AI_AUTOFILL_MAX_CARDS: AI.autofillMaxCards,
      AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS: AI.autofillCustomInstructionMaxChars,
      AI_AUTOFILL_OFFERED_OPTIONS_MAX: AI.autofillOfferedOptionsMax,
    });

    expect(MAX_CREDENTIALS).toBe(PERSON_NAME.maxCredentials);
    expect([
      MINIMUM_PASSWORD_LENGTH,
      TWO_CLASS_MINIMUM_PASSWORD_LENGTH,
      MAXIMUM_PASSWORD_BYTES,
    ]).toEqual([PASSWORD.minLength, PASSWORD.twoClassMinLength, PASSWORD.maxBytes]);
    expect(deriveHandleBase('@@@example.com')).toBe(HANDLE.fallback);
    expect(deriveHandleBase(`${'a'.repeat(HANDLE.baseMaxChars + 20)}@example.com`).length).toBe(
      HANDLE.baseMaxChars,
    );

    expect(DISPLAY_NAME_MAX_LENGTH).toBe(NAMES.displayNameMaxChars);
    expect(LANGUAGE_MAX_LENGTH).toBe(NAMES.languageMaxChars);

    expect({
      MAX_TAGS,
      MAX_TAG_CHARS,
      ONE_LINER_MAX,
      NOTES_MAX,
      TITLE_MAX,
      COVER_MAX_BYTES,
    }).toEqual({
      MAX_TAGS: CATALOG.entryMaxTags,
      MAX_TAG_CHARS: CATALOG.entryTagMaxChars,
      ONE_LINER_MAX: CATALOG.entryOneLinerMaxChars,
      NOTES_MAX: CATALOG.entryNotesMaxChars,
      TITLE_MAX: CATALOG.entryTitleMaxChars,
      COVER_MAX_BYTES: CATALOG.coverMaxBytes,
    });

    expect(PAGE_TITLE_MAX).toBe(TITLES.blockTitleMaxChars);
    expect(FORM_FIELDS_MAX).toBe(FORMS.fieldsMax);
    expect([CANVAS_POSITIONS_MAX, CANVAS_COORDINATE_MAX]).toEqual([
      CANVAS.positionsMax,
      CANVAS.coordinateMax,
    ]);
    expect(SITE_SEARCH_MAX_CHARS).toBe(SEARCH.siteQueryMaxChars);
    expect([
      CARD_ORDER_MAX_CHARS,
      CARD_ID_PREFIX_MIN_CHARS,
      CARD_ID_PREFIX_MAX_CHARS,
      CARD_ID_PREFIX_PATTERN.source,
      MAX_CARD_DEPTH,
    ]).toEqual([
      CARDS.orderMaxChars,
      CARDS.idPrefixMinChars,
      CARDS.idPrefixMaxChars,
      CARDS.idPrefixPattern,
      CARDS.maxDepth,
    ]);
    expect([RELATION_LIMIT, RELATION_LAG_MIN, RELATION_LAG_MAX]).toEqual([
      RELATIONS.maxLinks,
      RELATIONS.lagDaysMin,
      RELATIONS.lagDaysMax,
    ]);
    expect([TIME_NOTE_MAX_CHARS, TIME_MAX_TIMESTAMP]).toEqual([
      TIME_ENTRY.noteMaxChars,
      TIME_ENTRY.timestampMaxMillis,
    ]);
    expect([JOURNAL_MAX_TAGS, JOURNAL_TAG_MAX_CHARS, JOURNAL_TITLE_MAX_CHARS]).toEqual([
      JOURNAL.maxTags,
      JOURNAL.tagMaxChars,
      JOURNAL.titleMaxChars,
    ]);
    expect(NOTE_MAX_CHARS).toBe(DIARY.noteMaxChars);
    expect([GRAPH_DEFAULT_LIMIT, GRAPH_LOCAL_MAX_NODES]).toEqual([
      GRAPH.defaultLimit,
      GRAPH.localMaxNodes,
    ]);
    expect(MAX_PER_PAGE).toBe(PAGINATION.perPageMax);
    expect(MAX_FOLDER_FILES).toBe(IMPORTS.maxEntries);

    // Behavioral boundary checks for internal bounds in fsrs-cloze, math-tokens, and trip-settle.
    expect(parseClozeSegments(`{{c${String(FSRS.clozeIndexMax)}::ok}}`)[0]?.kind).toBe('cloze');
    expect(parseClozeSegments(`{{c${String(FSRS.clozeIndexMax + 1)}::no}}`)[0]?.kind).toBe('text');
    expect(hasMathTokens(`$${'a'.repeat(LATEX.maxChars)}$`)).toBe(true);
    expect(hasMathTokens(`$${'a'.repeat(LATEX.maxChars + 1)}$`)).toBe(false);
    expect(toHomeMinor(TRIP.amountMinorMax, 'USD', 'EUR', { USD: 1 })).toBe(TRIP.amountMinorMax);
    expect(toHomeMinor(TRIP.amountMinorMax + 1, 'USD', 'EUR', { USD: 1 })).toBeUndefined();
    expect(parseMoney('10000000000000.00', 'USD')).toBe(TRIP.amountMinorMax);
    expect(parseMoney('10000000000000.01', 'USD')).toBeUndefined();
    expect(isValidTripCurrency('USD')).toBe(true);
    expect(isValidTripCurrency('US1')).toBe(false);
    expect(
      storedPositions({
        minOk: { x: CANVAS.coordinateMin, y: CANVAS.coordinateMax },
        belowMin: { x: CANVAS.coordinateMin - 1, y: 0 },
        aboveMax: { x: 0, y: CANVAS.coordinateMax + 1 },
      }),
    ).toEqual({
      minOk: { x: CANVAS.coordinateMin, y: CANVAS.coordinateMax },
    });
  });

  it('drops duplicated password min/max literals from password-change.ts', () => {
    const source = readSource('src/lib/features/shell/password-change.ts');
    expect(source).not.toMatch(/PASSWORD_MIN_CHARACTERS\s*=\s*\d+/);
    expect(source).not.toMatch(/PASSWORD_MAX_BYTES\s*=\s*\d+/);
    expect(source).toMatch(/from\s+['"]\$lib\/logic\/password-policy\.ts['"]/);
  });

  it('uses PRODUCT_STATS.suppressionThreshold instead of ?? 5 in ProductStatsTab.svelte', () => {
    const source = readSource('src/lib/features/operator-admin/ProductStatsTab.svelte');
    expect(source).not.toMatch(/\?\?\s*5\b/);
    expect(source).toMatch(CONTRACT_BOUNDS_IMPORT);
    expect(source).toMatch(/PRODUCT_STATS\.suppressionThreshold/);
  });

  it('binds maxlength and guards code-point length in RelationPairingConfig.svelte', () => {
    const source = readSource('src/lib/features/card/RelationPairingConfig.svelte');
    expect(source).toMatch(CONTRACT_BOUNDS_IMPORT);
    expect(source).toMatch(/maxlength\s*=\s*\{\s*CONTAINERS\.propertyNameMaxChars\s*\}/);
    expect(source).toMatch(/<=\s*CONTAINERS\.propertyNameMaxChars/);
  });

  it('uses Code-Wins and R1 contract bounds in updated Svelte inputs', () => {
    expect(readSource('src/lib/features/shell/BoardTitle.svelte')).toMatch(
      /maxlength\s*=\s*\{\s*TITLES\.containerTitleMaxChars\s*\}/,
    );
    expect(readSource('src/lib/features/course/ChapterNameDialog.svelte')).toMatch(
      /maxlength\s*=\s*\{\s*TITLES\.blockTitleMaxChars\s*\}/,
    );
    expect(readSource('src/lib/features/fsrs/FsrsSourcePicker.svelte')).toMatch(
      /maxlength\s*=\s*\{\s*FSRS\.sourceSectionAnchorMaxChars\s*\}/,
    );
    expect(readSource('src/lib/features/trip/ExpenseDrawer.svelte')).toMatch(
      /maxlength\s*=\s*\{\s*TRIP\.currencyMaxChars\s*\}/,
    );
    expect(readSource('src/lib/features/trip/TripSettingsDrawer.svelte')).toMatch(
      /maxlength\s*=\s*\{\s*TRIP\.currencyMaxChars\s*\}/,
    );
    expect(readSource('src/lib/features/goals/KeyResultFormDialog.svelte')).toMatch(
      /min\s*=\s*\{\s*GOALS\.keyResultValueMin\s*\}/,
    );
    expect(readSource('src/lib/features/goals/KeyResultFormDialog.svelte')).toMatch(
      /max\s*=\s*\{\s*GOALS\.keyResultValueMax\s*\}/,
    );
    const highlightEdit = readSource('src/lib/features/reader/ReaderHighlightEdit.svelte');
    expect(highlightEdit).toMatch(CONTRACT_BOUNDS_IMPORT);
    expect(highlightEdit).toMatch(/maxlength\s*=\s*\{\s*READER\.highlightNoteMaxChars\s*\}/);
    expect(highlightEdit).not.toMatch(/maxlength\s*=\s*\{\s*2000\s*\}/);
    const feedEdit = readSource('src/lib/features/reader/ReaderFeedEdit.svelte');
    expect(feedEdit).toMatch(CONTRACT_BOUNDS_IMPORT);
    expect(feedEdit).toMatch(/maxlength\s*=\s*\{\s*READER\.feedTitleMaxChars\s*\}/);
    expect(feedEdit).toMatch(/maxlength\s*=\s*\{\s*READER\.folderMaxChars\s*\}/);
    expect(feedEdit).not.toMatch(/maxlength\s*=\s*\{\s*(?:300|60)\s*\}/);
  });
});
