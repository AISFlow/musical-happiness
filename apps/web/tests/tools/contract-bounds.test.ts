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
      expect(Object.keys(section).length, `${group} is non-empty`).toBeGreaterThan(0);
    }

    // Spot-check key values across code-wins divergences and ClientLimits exports.
    expect(bounds.AUTOMATIONS.perBoard).toBe(50);
    expect(bounds.AI.autofillOfferedOptionsMax).toBe(200);
    expect(bounds.PERSON_NAME.maxCredentials).toBe(3);
    expect(bounds.PASSWORD.minLength).toBe(8);
    expect(bounds.PASSWORD.twoClassMinLength).toBe(10);
    expect(bounds.PASSWORD.maxBytes).toBe(1024);
    expect(bounds.HANDLE.baseMaxChars).toBe(59);
    expect(bounds.NAMES.organizationNameMaxChars).toBe(64);
    expect(bounds.TITLES.blockTitleMaxChars).toBe(16383);
    expect(bounds.TITLES.containerTitleMaxChars).toBe(255);
    expect(bounds.CANVAS.positionsMax).toBe(5000);
    expect(bounds.CANVAS.coordinateMax).toBe(1_000_000);
    expect(bounds.CARDS.idPrefixPattern).toBe('^[A-Z][A-Z0-9]{1,7}$');
    expect(bounds.CARDS.maxDepth).toBe(3);
    expect(bounds.FSRS.sourceSectionAnchorMaxChars).toBe(256);
    expect(bounds.LATEX.maxChars).toBe(4000);
    expect(bounds.TRIP.currencyMaxChars).toBe(8);
    expect(bounds.TRIP.currencyPattern).toBe('^[A-Za-z]{1,8}$');
    expect(bounds.ORG_SETTINGS.embeddingsModelMaxChars).toBe(128);
    expect(bounds.ORG_SETTINGS.embeddingsEndpointMaxChars).toBe(512);
    expect(bounds.IMPORTS.maxEntries).toBe(10_000);
  });

  it('passes --check on fresh output and fails on stale or missing output', () => {
    const dir = mkdtempSync(path.join(os.tmpdir(), 'fvoci-contract-bounds-'));
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    try {
      const target = path.join(dir, 'contract-bounds.ts');
      expect(runGenerateBounds([OPENAPI_PATH, '-o', target, '--check'], WEB_ROOT)).toBe(1);

      expect(runGenerateBounds([OPENAPI_PATH, '-o', target], WEB_ROOT)).toBe(0);
      expect(runGenerateBounds([OPENAPI_PATH, '-o', target, '--check'], WEB_ROOT)).toBe(0);

      writeFileSync(target, `${readFileSync(target, 'utf8')}\n// stale drift\n`, 'utf8');
      expect(runGenerateBounds([OPENAPI_PATH, '-o', target, '--check'], WEB_ROOT)).toBe(1);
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
