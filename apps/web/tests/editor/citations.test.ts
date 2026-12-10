/**
 * Inline citations as the server reads them: the cases of the shared vectors
 * (`contracts/citation-vectors.json`), which `fvoci_model::paper::inline_citation`
 * passes too, and the bounds the reader keeps.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { INTENT_MS as CITATION_INTENT_MS } from '$lib/editor/citation-intent.ts';
import { INTENT_MS as REFERENCE_INTENT_MS } from '$lib/editor/reference-preview.ts';
import {
  citationAt,
  citedKeys,
  findCitations,
  isCitekey,
  MAX_BODY_CITEKEYS,
  textSegments,
} from '$lib/editor/citations.ts';

const CONTRACTS = path.resolve(import.meta.dirname, '../../../../contracts');

interface TextCase {
  readonly name: string;
  readonly text: string;
  readonly groups: readonly {
    readonly raw: string;
    readonly items: readonly { readonly key: string; readonly locator?: string }[];
  }[];
}

interface BodyCase {
  readonly name: string;
  readonly body: Parameters<typeof citedKeys>[0];
  readonly keys: readonly string[];
}

const vectors = JSON.parse(readFileSync(path.join(CONTRACTS, 'citation-vectors.json'), 'utf8')) as {
  texts: TextCase[];
  bodies: BodyCase[];
};

describe('the groups of a text', () => {
  it.each(vectors.texts.map((each) => [each.name, each] as const))('%s', (_, each) => {
    const found = findCitations(each.text).map((group) => ({
      raw: each.text.slice(group.start, group.end),
      items: group.items,
    }));
    expect(found).toEqual(each.groups);
  });

  it('is read in linear time, brackets without end and all', () => {
    const text = `${'['.repeat(100_000)}@a]`;
    const groups = findCitations(text);
    expect(groups).toHaveLength(1);
    expect(groups[0]?.start).toBe(99_999);
    expect(findCitations('[@a '.repeat(50_000))).toEqual([]);
  });

  it('finds the group an offset lies in', () => {
    const text = 'see [@a, p. 3] and [@b]';
    expect(citationAt(text, 6)?.items).toEqual([{ key: 'a', locator: 'p. 3' }]);
    expect(citationAt(text, 15)).toBeUndefined();
    expect(citationAt(text, 20)?.items).toEqual([{ key: 'b' }]);
  });

  it('holds keys to what LaTeX and Pandoc take', () => {
    expect(isCitekey('kim2026attention-b')).toBe(true);
    expect(isCitekey('a'.repeat(101))).toBe(false);
    expect(isCitekey('kim.')).toBe(false);
    expect(isCitekey('김2026')).toBe(false);
  });
});

describe('the keys of a body', () => {
  it.each(vectors.bodies.map((each) => [each.name, each] as const))('%s', (_, each) => {
    expect(citedKeys(each.body)).toEqual(each.keys);
  });

  it('reads at most the bound of keys', () => {
    const text = Array.from({ length: MAX_BODY_CITEKEYS + 30 }, (_, i) => `[@k${i}]`).join(' ');
    const body = {
      type: 'doc',
      content: [{ type: 'paragraph', content: [{ type: 'text', text }] }],
    };
    expect(citedKeys(body)).toHaveLength(MAX_BODY_CITEKEYS);
  });

  it('walks a document far deeper than any recursion would', () => {
    let node: Parameters<typeof textSegments>[0] = {
      type: 'paragraph',
      content: [{ type: 'text', text: '[@deep]' }],
    };
    for (let depth = 0; depth < 50_000; depth += 1) node = { type: 'blockquote', content: [node] };
    expect(textSegments({ type: 'doc', content: [node] })).toEqual(['[@deep]']);
  });
});

describe('the wait before a citation is meant', () => {
  it('is the wait before a reference is', () => {
    expect(CITATION_INTENT_MS).toBe(REFERENCE_INTENT_MS);
  });
});
