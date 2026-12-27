import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import { describe, expect, it, vi } from 'vitest';

import * as bounds from '$lib/api/contract-bounds.ts';
import {
  generateBoundsSource,
  runGenerateBounds,
  type OpenApiDoc,
} from '../../tools/contract/generate-bounds.ts';

const WEB_ROOT = path.resolve(import.meta.dirname, '../..');
const OPENAPI_PATH = path.resolve(WEB_ROOT, '../../contracts/openapi.json');

const EXPECTED_GROUPS = [
  'AUTOMATIONS',
  'AI',
  'PERSON_NAME',
  'PASSWORD',
  'HANDLE',
  'NAMES',
  'CATALOG',
  'TITLES',
  'FORMS',
  'BOOKING',
  'CANVAS',
  'SEARCH',
  'CARDS',
  'RELATIONS',
  'TIME_ENTRY',
  'JOURNAL',
  'DIARY',
  'GRAPH',
  'PAGINATION',
  'FSRS',
  'LATEX',
  'TRIP',
  'PRODUCT_STATS',
  'ORG_SETTINGS',
  'WEBHOOKS',
  'GOALS',
  'ROUTINES',
  'CARD_TEMPLATES',
  'INLINE_COMMENTS',
  'FEEDBACK',
  'READER',
  'PAPERS',
  'TOKENS',
  'SEALS',
  'WAITLIST',
  'CONTAINERS',
  'IMPORTS',
] as const;

describe('contract-bounds generator', () => {
  it('emits every B1-B28 bound group matching contracts/openapi.json', () => {
    expect(Object.keys(bounds.CONTRACT_BOUNDS)).toEqual([...EXPECTED_GROUPS]);
    for (const group of EXPECTED_GROUPS) {
      const section = bounds.CONTRACT_BOUNDS[group];
      const entries = Object.entries(section);
      expect(entries.length, `${group} is non-empty`).toBeGreaterThan(0);
      for (const [key, value] of entries) {
        if (typeof value === 'number') {
          expect(Number.isFinite(value), `${group}.${key} is finite`).toBe(true);
        } else if (typeof value === 'string') {
          expect(value.length, `${group}.${key} is non-empty`).toBeGreaterThan(0);
        } else {
          expect.unreachable(`${group}.${key} must be a number or string`);
        }
      }
    }
  });

  it('passes --check on fresh output, fails on stale or missing output, and rethrows non-ENOENT errors', () => {
    const dir = mkdtempSync(path.join(os.tmpdir(), 'fvoci-contract-bounds-'));
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    try {
      const target = path.join(dir, 'contract-bounds.ts');
      expect(runGenerateBounds([OPENAPI_PATH, '-o', target, '--check'], WEB_ROOT)).toBe(1);

      expect(runGenerateBounds([OPENAPI_PATH, '-o', target], WEB_ROOT)).toBe(0);
      expect(runGenerateBounds([OPENAPI_PATH, '-o', target, '--check'], WEB_ROOT)).toBe(0);

      writeFileSync(target, `${readFileSync(target, 'utf8')}\n// stale drift\n`, 'utf8');
      expect(runGenerateBounds([OPENAPI_PATH, '-o', target, '--check'], WEB_ROOT)).toBe(1);

      // Reading a directory triggers EISDIR (non-ENOENT) and must rethrow instead of reporting missing.
      expect(() => runGenerateBounds([OPENAPI_PATH, '-o', dir, '--check'], WEB_ROOT)).toThrow();
    } finally {
      errorSpy.mockRestore();
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it('throws loudly when a required OpenAPI bound is missing', () => {
    const doc = JSON.parse(readFileSync(OPENAPI_PATH, 'utf8')) as OpenApiDoc;
    delete doc.components.schemas.Container?.properties?.title?.maxLength;
    expect(() => generateBoundsSource(doc)).toThrow(/Container\.title\.maxLength/);
  });
});
