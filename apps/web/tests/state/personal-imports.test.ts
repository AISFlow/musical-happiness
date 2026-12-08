import { describe, expect, it, vi } from 'vitest';

import { diaryBarTools } from '$lib/features/shell/container-bar-tools.svelte.ts';
import { BOARD_EXTERNAL_FORMATS, IMPORT_FORMATS } from '$lib/state/import-types.ts';
import { readImportFile } from '$lib/state/memory/archive.ts';

describe('Wave 29T personal migration formats and diary menu tools', () => {
  it('exposes ics, todoist, ticktick, and mstodo without leaking dayone into board/workspace pickers', () => {
    expect(IMPORT_FORMATS).toEqual([
      'fvoci',
      'trello',
      'notion',
      'ics',
      'todoist',
      'ticktick',
      'mstodo',
    ]);
    expect(BOARD_EXTERNAL_FORMATS).toEqual(['ics', 'todoist', 'ticktick', 'mstodo']);
    expect(IMPORT_FORMATS).not.toContain('dayone');
  });

  it('adds a quiet Day One (.zip) import action to diaryBarTools only when provided', () => {
    const onImportDayOne = vi.fn();
    const withImport = diaryBarTools({
      title: 'Diary',
      onRename: vi.fn(),
      onTrash: vi.fn(),
      onImportDayOne,
      onDelete: vi.fn(),
    });
    const action = withImport.menu?.actions.find((item) => item.id === 'import-dayone');
    expect(action).toBeDefined();
    action?.afterClose?.();
    expect(onImportDayOne).toHaveBeenCalledOnce();

    const withoutImport = diaryBarTools({
      title: 'Diary',
      onRename: vi.fn(),
      onTrash: vi.fn(),
      onDelete: vi.fn(),
    });
    expect(withoutImport.menu?.actions.find((item) => item.id === 'import-dayone')).toBeUndefined();
  });

  it('reads ics and task exports as boards in the memory backend helper', async () => {
    const icsFile = new File(['BEGIN:VCALENDAR\nEND:VCALENDAR\n'], 'PersonalSchedule.ics', {
      type: 'text/calendar',
    });
    const parsed = await readImportFile(icsFile, 'ics', 'ws-1');
    expect(parsed.containers).toHaveLength(1);
    expect(parsed.containers[0]?.kind).toBe('board');
    expect(parsed.containers[0]?.title).toBe('PersonalSchedule');
  });
});
