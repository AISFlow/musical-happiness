import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';

import UnitScheduleControls from '$lib/features/course/UnitScheduleControls.svelte';
import { UnitOpenings } from '$lib/features/course/unit-openings.svelte.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { isOwnSpace } from '$lib/state/backend.ts';
import { CourseStore } from '$lib/state/course.svelte.ts';

import { setup } from '../../state/support.ts';

afterEach(async () => {
  cleanup();
  await setLocale('en', { reload: false });
});

async function mountInSpace(personal: boolean) {
  const made = setup();
  await made.workspace.load();
  const targetSpace = made.workspace.workspaces.find((ws) =>
    personal ? isOwnSpace(ws) : !isOwnSpace(ws),
  );
  if (!targetSpace) throw new Error(`expected ${personal ? 'personal' : 'shared'} workspace`);
  await made.workspace.load(targetSpace.id);

  const course = await made.backend.course.createCourse(targetSpace.id, {
    title: 'Algorithms',
    visibility: 'private',
  });
  const unit = await made.backend.course.createUnit(course.id, {
    kind: 'unit',
    title: 'Dijkstra',
  });
  const store = new CourseStore(made.workspace, course.id);
  await store.load();
  await store.schedule.patchUnitMeta(unit.id, { scheduledDate: '2026-11-20' });
  const loadedUnit = store.units.find((one) => one.id === unit.id);
  if (!loadedUnit) throw new Error('expected loaded unit');
  const openings = new UnitOpenings();
  return { store, unit: loadedUnit, openings };
}

describe('UnitScheduleControls workspace-aware planned date label', () => {
  it('shows a single effective planned date in personal space without Reset-to-shared wording, and preserves dual dates in shared workspaces', async () => {
    await setLocale('ko', { reload: false });

    const own = await mountInSpace(true);
    try {
      const view = render(UnitScheduleControls, {
        props: { course: own.store, unit: own.unit, openings: own.openings },
      });
      expect(screen.getByTestId('unit-shared-date-text')).toHaveTextContent('예정일: 2026-11-20');
      expect(screen.getByTestId('unit-shared-date-text')).not.toHaveTextContent('공유 예정일');

      own.openings.schedule = own.unit.id;
      await screen.findByTestId('unit-schedule-setting');
      expect(screen.getByLabelText('예정일')).toBe(screen.getByTestId('unit-shared-date-input'));
      expect(screen.getByTestId('unit-shared-date-clear')).toHaveAttribute(
        'aria-label',
        '예정일 지우기',
      );
      // Personal space does not show a redundant secondary myPlannedDate input when null.
      expect(screen.queryByTestId('unit-my-date-input')).toBeNull();
      expect(document.body.innerHTML).not.toContain('공유 일정 따르기');

      // If a pre-existing myPlannedDate exists in personal space, its clear label stays "예정일 지우기".
      await own.store.schedule.setUnitPlannedDate(own.unit.id, '2026-11-25');
      const clearOwnMyDate = await screen.findByTestId('unit-my-date-clear');
      expect(clearOwnMyDate).toHaveAttribute('aria-label', '예정일 지우기');
      expect(document.body.innerHTML).not.toContain('공유 일정 따르기');
      view.unmount();
    } finally {
      own.store.close();
    }

    const shared = await mountInSpace(false);
    try {
      await shared.store.schedule.setUnitPlannedDate(shared.unit.id, '2026-11-25');
      const view = render(UnitScheduleControls, {
        props: { course: shared.store, unit: shared.unit, openings: shared.openings },
      });
      expect(screen.getByTestId('unit-shared-date-text')).toHaveTextContent(
        '공유 예정일: 2026-11-20',
      );
      expect(screen.getByTestId('unit-my-date-text')).toHaveTextContent('내 예정일: 2026-11-25');
      shared.openings.schedule = shared.unit.id;
      await screen.findByTestId('unit-schedule-setting');
      expect(screen.getByLabelText('공유 예정일')).toBe(
        screen.getByTestId('unit-shared-date-input'),
      );
      expect(screen.getByTestId('unit-shared-date-clear')).toHaveAttribute(
        'aria-label',
        '공유 예정일 지우기',
      );
      expect(screen.getByLabelText('내 예정일')).toBe(screen.getByTestId('unit-my-date-input'));
      expect(screen.getByTestId('unit-my-date-clear')).toHaveAttribute(
        'aria-label',
        '공유 일정 따르기',
      );
      view.unmount();
    } finally {
      shared.store.close();
    }
  });
});
