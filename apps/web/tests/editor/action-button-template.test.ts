/**
 * Unit tests for deterministic `/button` template substitution across time zones
 * (`action-button-template.ts`) and synced-block link parsing (`synced-block.ts`).
 */
import { describe, expect, it } from 'vitest';

import {
  formatActionDate,
  formatActionDateTime,
  renderActionTemplate,
} from '$lib/editor/action-button-template.ts';
import { formatSyncedBlockLink, parseSyncedBlockLink } from '$lib/editor/synced-block.ts';

describe('action button deterministic template substitution', () => {
  // 2026-04-14T16:30:00Z spans two calendar days across Seoul, UTC, and Los Angeles.
  const instant = new Date(Date.UTC(2026, 3, 14, 16, 30, 0));

  it('formats {{today}} and {{now}} deterministically per explicit IANA timeZone', () => {
    expect(formatActionDate(instant, 'Asia/Seoul')).toBe('2026-04-15');
    expect(formatActionDateTime(instant, 'Asia/Seoul')).toBe('2026-04-15 01:30');

    expect(formatActionDate(instant, 'UTC')).toBe('2026-04-14');
    expect(formatActionDateTime(instant, 'UTC')).toBe('2026-04-14 16:30');

    expect(formatActionDate(instant, 'America/Los_Angeles')).toBe('2026-04-14');
    expect(formatActionDateTime(instant, 'America/Los_Angeles')).toBe('2026-04-14 09:30');
  });

  it('normalizes midnight hour 24 to 00 across time zones', () => {
    const midnightKst = new Date(Date.UTC(2026, 3, 14, 15, 5, 0));
    expect(formatActionDateTime(midnightKst, 'Asia/Seoul')).toBe('2026-04-15 00:05');
  });

  it('substitutes {{today}}, {{now}}, and {{caller}} in a single pass without re-expansion', () => {
    const template = '## {{today}} 회의록 ({{now}}) - 작성자: {{caller}}';
    const rendered = renderActionTemplate(template, {
      now: instant,
      timeZone: 'Asia/Seoul',
      caller: '김지수 ({{today}})',
    });
    expect(rendered).toBe('## 2026-04-15 회의록 (2026-04-15 01:30) - 작성자: 김지수 ({{today}})');
  });

  it('falls back to UTC on invalid timeZone and preserves unknown tokens verbatim', () => {
    const rendered = renderActionTemplate('{{today}} {{unknown}} {{now}}', {
      now: instant,
      timeZone: 'Not/A_Zone',
      caller: 'Alice',
    });
    expect(rendered).toBe('2026-04-14 {{unknown}} 2026-04-14 16:30');
  });
});

describe('synced block link formatting and parsing', () => {
  const wsId = '01930000-0000-7000-8000-000000000001';
  const blockId = '01930000-0000-7000-8000-000000000042';

  it('round-trips workspace synced-block URLs and enforces workspace match', () => {
    const url = formatSyncedBlockLink(wsId, blockId);
    expect(parseSyncedBlockLink(url, wsId)).toBe(blockId);
    expect(parseSyncedBlockLink(`fvoci-synced://${wsId}/${blockId}`, wsId)).toBe(blockId);
    expect(parseSyncedBlockLink(url, '01930000-0000-7000-8000-000000000099')).toBeUndefined();
    expect(parseSyncedBlockLink('https://example.com/not-a-synced-block', wsId)).toBeUndefined();
  });
});
