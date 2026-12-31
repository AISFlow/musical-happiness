/**
 * The rectangle that selects on a canvas: it is its pointer's from the press on, and over
 * once that pointer is let go of, pressed again or taken over by the system.
 */
import { expect, it } from 'vitest';

import { SelectionArea } from '$lib/features/canvas/selection-area.svelte.ts';

it('ends the rectangle that selects with its own pointer, drawn yet or not', () => {
  const at = { x: 40, y: 40 };
  // What it selects is asked of the whiteboard by `select`, which no step here runs.
  const area = new SelectionArea({} as never, () => ({ x: 0, y: 0, zoom: 1 }));
  // Svelte Flow's pane and the plane in it: a release that comes from within is no click.
  const pane = document.createElement('div');
  pane.className = 'svelte-flow__pane';
  pane.append(document.createElement('div'));
  const told: string[] = [];
  for (const type of ['pointerup', 'click']) {
    pane.addEventListener(type, ({ target }) =>
      told.push(`${type} ${target === pane ? 'on' : 'in'}`),
    );
  }
  const pointer = (pointerId: number) => ({ pointerId, target: pane }) as unknown as PointerEvent;
  for (const how of ['cancel', 'release', 'pressed'] as const) {
    // Past the four pixels the rectangle is drawn; before them Svelte Flow waits with it.
    for (const drawn of [true, false]) {
      area.pressed(at, 1);
      if (drawn) area.begin(at, 1);
      area.cancel(pointer(2));
      area.release(pointer(2));
      expect([area.drawn, ...told], how).toEqual([drawn]);
      if (how === 'pressed') area.pressed(at);
      else area[how](pointer(1));
      const waited = drawn ? ['pointerup on', 'click on'] : ['pointerup in'];
      expect(told.splice(0), how).toEqual(how === 'cancel' ? waited : []);
      area.move(at, 1);
      // Over, it is told of no end again.
      area.cancel(pointer(1));
      expect([area.drawn, ...told], how).toEqual([false]);
    }
  }
});
