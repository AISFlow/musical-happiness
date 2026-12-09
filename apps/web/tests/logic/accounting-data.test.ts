/**
 * The accounting data workbench's reading of what the service answered (kept where it is
 * as the protocol says, dropped where it is not), and its specification: the draft's
 * checks, the spec and its TOML, and a preview's rows as CSV for the academic studio. The
 * documents are synthetic: no dataset of the service is known here.
 */
import { describe, expect, it } from 'vitest';

import {
  dictionaryOf,
  lineageOf,
  previewOf,
  provenanceTable,
  statusOf,
} from '../../src/lib/features/accounting-data/documents.ts';
import {
  corpCodesOf,
  csvOf,
  draftProblem,
  emptyDraft,
  isValidPeriod,
  MAX_VARIABLES,
  specOf,
  tomlOf,
} from '../../src/lib/features/accounting-data/spec.ts';

const DICTIONARY = {
  dictionaryVersion: 'dict-synthetic-1',
  dictionarySha256: 'a'.repeat(64),
  variables: [
    {
      name: 'v_alpha',
      labelKo: '알파',
      category: 'synthetic',
      sourceTable: 'obs_alpha',
      column: 'alpha',
      filter: {},
      unit: 'KRW',
      licenseClass: 'public_demo',
      definitionKo: '합성 변수',
      provenanceColumns: ['alpha_obs_id'],
    },
    { labelKo: 'no name' },
    'not an object',
  ],
  curatedViews: [
    {
      name: 'panel_a',
      labelKo: '기업-연도 패널',
      descriptionKo: '합성 패널',
      grain: ['entity', 'period'],
      defaultVariables: ['v_alpha'],
      variables: ['v_alpha', 7],
    },
  ],
  sources: {},
};

describe('the documents of the accounting data service', () => {
  it('reads the dictionary, dropping what is not as the protocol says', () => {
    const read = dictionaryOf(DICTIONARY);
    expect(read.version).toBe('dict-synthetic-1');
    expect(read.variables.map((one) => [one.name, one.label, one.sourceTable])).toEqual([
      ['v_alpha', '알파', 'obs_alpha'],
    ]);
    expect(read.views).toEqual([
      {
        name: 'panel_a',
        label: '기업-연도 패널',
        description: '합성 패널',
        grain: ['entity', 'period'],
        defaultVariables: ['v_alpha'],
        variables: ['v_alpha'],
      },
    ]);
    expect(dictionaryOf({})).toEqual({ version: '', variables: [], views: [] });
  });

  it('reads the status: configured, health and the release', () => {
    const status = statusOf({
      configured: true,
      health: { status: 'ok', latestReleaseId: 'rel-1' },
      release: {
        releaseId: 'rel-1',
        licenseClass: 'public_demo',
        tables: [{}, {}],
        createdAt: '2026-01-01T00:00:00Z',
        note: null,
      },
    });
    expect(status).toEqual({
      configured: true,
      health: 'ok',
      release: {
        releaseId: 'rel-1',
        createdAt: '2026-01-01T00:00:00Z',
        licenseClass: 'public_demo',
        note: '',
        tableCount: 2,
        dictionaryVersion: '',
      },
    });
    expect(statusOf({ configured: false })).toEqual({
      configured: false,
      health: 'unknown',
      release: undefined,
    });
  });

  it('reads a preview in the order of its columns, a big number kept as a string', () => {
    const preview = previewOf({
      releaseId: 'rel-1',
      licenseClass: 'public_demo',
      licenseClasses: { obs_alpha: 'public_demo', other: 3 },
      tables: { obs_alpha: 'build-1' },
      specSha256: 'b'.repeat(64),
      canonicalSpecToml: 'variables = ["v_alpha"]\n',
      columns: ['entity', 'v_alpha', 'alpha_obs_id'],
      columnInfo: [
        { name: 'v_alpha', role: 'variable', variable: 'v_alpha', labelKo: '알파', unit: 'KRW' },
        { name: 'entity', role: 'spine' },
        { name: 'alpha_obs_id', role: 'odd' },
      ],
      provenanceColumns: ['alpha_obs_id'],
      totalMatchedRows: 2,
      rows: [
        { entity: 'E1', v_alpha: '9007199254740993', alpha_obs_id: 'obs-1', extra: 1 },
        { entity: 'E2', v_alpha: { nested: true } },
      ],
    });
    expect(preview.columns.map((one) => [one.name, one.role, one.label])).toEqual([
      ['entity', 'spine', undefined],
      ['v_alpha', 'variable', '알파'],
      ['alpha_obs_id', 'provenance', undefined],
    ]);
    expect(preview.licenseClasses).toEqual([['obs_alpha', 'public_demo']]);
    expect(preview.tables).toEqual(['obs_alpha']);
    expect(preview.rows).toEqual([
      { entity: 'E1', v_alpha: '9007199254740993', alpha_obs_id: 'obs-1' },
      { entity: 'E2', v_alpha: null, alpha_obs_id: null },
    ]);
    const provenance = preview.columns[2];
    if (!provenance) throw new Error('three columns');
    expect(provenanceTable(provenance, undefined, preview)).toBe('obs_alpha');
    expect(
      provenanceTable({ ...provenance, variable: 'v_alpha' }, dictionaryOf(DICTIONARY), {
        ...preview,
        tables: [],
      }),
    ).toBe('obs_alpha');
    expect(provenanceTable(provenance, undefined, { ...preview, tables: ['a', 'b'] })).toBe(
      undefined,
    );
  });

  it('reads a column the service names twice once', () => {
    const preview = previewOf({
      columns: ['entity', 'v_alpha', 'entity'],
      rows: [{ entity: 'E1', v_alpha: 1 }],
    });
    expect(preview.columns.map((one) => one.name)).toEqual(['entity', 'v_alpha']);
    expect(preview.rows).toEqual([{ entity: 'E1', v_alpha: 1 }]);
  });

  it('reads a lineage', () => {
    expect(
      lineageOf({
        table: 'obs_alpha',
        obsId: 'obs-1',
        rawId: 'raw:demo/1',
        locator: 'p1',
        resolver: 'demo',
        licenseClass: 'public_demo',
        snippet: '합성 발췌',
        snippetBytes: 13,
        truncated: true,
        maxSnippetBytes: 8192,
      }),
    ).toEqual({
      table: 'obs_alpha',
      obsId: 'obs-1',
      rawId: 'raw:demo/1',
      locator: 'p1',
      resolver: 'demo',
      licenseClass: 'public_demo',
      snippet: '합성 발췌',
      truncated: true,
      maxSnippetBytes: 8192,
    });
  });
});

describe('the specification of an extraction', () => {
  it('checks the draft before anything is sent', () => {
    const draft = emptyDraft();
    expect(draftProblem(draft)).toBe('variables');
    draft.variables = Array.from({ length: MAX_VARIABLES + 1 }, (_, i) => `v_${String(i)}`);
    expect(draftProblem(draft)).toBe('variables');
    draft.variables = ['v_alpha'];
    expect(draftProblem(draft)).toBeUndefined();

    // Accepts YYYY, YYYY-MM, and YYYY-MM-DD, rejecting non-calendar dates and mismatched order/granularity.
    expect(isValidPeriod('2024')).toBe(true);
    expect(isValidPeriod('2024-06')).toBe(true);
    expect(isValidPeriod('2024-02-29')).toBe(true);
    expect(isValidPeriod('2025-02-29')).toBe(false);
    expect(isValidPeriod('2026-02-31')).toBe(false);
    expect(isValidPeriod('2026-13')).toBe(false);
    expect(isValidPeriod('0000-01')).toBe(false);

    draft.periodFrom = '20';
    expect(draftProblem(draft)).toBe('period');
    draft.periodFrom = '2024-06';
    draft.periodTo = '2024-12';
    expect(draftProblem(draft)).toBeUndefined();
    draft.periodFrom = '2024-12';
    draft.periodTo = '2024-06';
    expect(draftProblem(draft)).toBe('period');
    draft.periodFrom = '2024';
    draft.periodTo = '2024-06';
    expect(draftProblem(draft)).toBe('period');

    draft.periodFrom = '2020-01-31';
    draft.periodTo = '';
    draft.corpCodes = Array.from({ length: 1001 }, (_, index) => `c${String(index)}`).join(',');
    expect(draftProblem(draft)).toBe('corpCodes');
    expect(corpCodesOf(' a, b\nb  c ')).toEqual(['a', 'b', 'c']);
  });

  it('makes the spec and its TOML, leaving out what is the service default', () => {
    const spec = specOf(
      {
        ...emptyDraft(),
        variables: ['v_alpha', 'v_"beta"'],
        curatedView: 'panel_a',
        periodFrom: ' 2020 ',
        corpCodes: 'c1, c2',
        basis: 'consolidated',
        pointInTime: true,
      },
      'dict-synthetic-1',
    );
    expect(spec).toEqual({
      variables: ['v_alpha', 'v_"beta"'],
      curatedView: 'panel_a',
      periodFrom: '2020',
      corpCodes: ['c1', 'c2'],
      basis: 'consolidated',
      pointInTime: true,
      dictionaryVersion: 'dict-synthetic-1',
    });
    expect(tomlOf(spec)).toBe(
      [
        'variables = ["v_alpha", "v_\\"beta\\""]',
        'curated_view = "panel_a"',
        'period_from = "2020"',
        'corp_codes = ["c1", "c2"]',
        'basis = "consolidated"',
        'point_in_time = true',
        'dictionary_version = "dict-synthetic-1"',
        '',
      ].join('\n'),
    );
    expect(tomlOf({ variables: ['a\\b\n\u0001\u007f'] })).toBe(
      'variables = ["a\\\\b\\n\\u0001\\u007f"]\n',
    );
  });

  it('writes the rows of a preview as CSV', () => {
    expect(
      csvOf(
        ['entity', 'note', 'v'],
        [
          { entity: 'E1', note: 'a,b', v: 1.5 },
          { entity: 'E2', note: 'say "x"', v: null },
          { entity: ' E3', note: true, v: '12345678901234567890' },
        ],
      ),
    ).toBe('entity,note,v\nE1,"a,b",1.5\nE2,"say ""x""",\n" E3",true,12345678901234567890\n');
  });
});
