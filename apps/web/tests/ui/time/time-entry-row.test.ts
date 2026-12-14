import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import TimeEntryRow from '$lib/features/time/TimeEntryRow.svelte';
import type { TimeEntry } from '$lib/state/time-types.ts';

afterEach(cleanup);

const ENTRY: TimeEntry = {
  id: '01930000-0000-7000-8000-000000000010',
  workspaceId: 'ws-1',
  containerId: 'c-1',
  blockId: 'u-1',
  targetKind: 'unit',
  targetTitle: '알고리즘 정리',
  kind: 'study',
  startedAt: Date.UTC(2026, 10, 20, 0, 0, 0),
  endedAt: Date.UTC(2026, 10, 20, 1, 15, 0),
  note: '슬라이드 핵심 공식 정리',
  createdAt: Date.UTC(2026, 10, 20, 0, 0, 0),
  updatedAt: Date.UTC(2026, 10, 20, 1, 15, 0),
};

describe('TimeEntryRow note layout', () => {
  it('renders time range and note without a standalone middle-dot DOM sibling', () => {
    const { container } = render(TimeEntryRow, {
      props: {
        entry: ENTRY,
        runningNow: null,
        locale: 'ko-KR',
        timeZone: 'Asia/Seoul',
        hourCycle: 'h12',
        targetHref: undefined,
        onOpenTarget: undefined,
        onEdit: vi.fn(),
        onStop: undefined,
        onDelete: vi.fn(),
      },
    });

    const range = screen.getByTestId('time-entry-range');
    const note = screen.getByTestId('time-entry-note');
    expect(note.textContent.trim()).toBe('슬라이드 핵심 공식 정리');
    const children = [...(range.parentElement?.children ?? [])];
    expect(children).toEqual([range, note]);
    expect(container.textContent).not.toContain('·');
  });
});
