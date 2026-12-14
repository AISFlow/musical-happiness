/**
 * Hierarchy toggle and leaf spacer layout checks for Gantt `BarRow`.
 */
import { cleanup, render } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import BarRow from '$lib/features/views/gantt/BarRow.svelte';
import type { CardLine } from '$lib/features/views/gantt/chart.svelte.ts';

afterEach(() => {
  cleanup();
});

function makeCardLine(overrides: Partial<CardLine> = {}): CardLine {
  return {
    kind: 'card',
    id: 'p1',
    bar: { x: 4.5, width: 3, fromBefore: false, toAfter: false },
    title: 'Parent',
    number: 1,
    name: 'number 1, Parent, November 12',
    late: false,
    loop: false,
    milestone: false,
    level: 0,
    hasChildren: false,
    collapsed: false,
    showIndent: true,
    ...overrides,
  };
}

describe('Gantt BarRow hierarchy controls', () => {
  it('gives hierarchy toggles and leaf spacers the same layout box while keeping the roomy touch target clear of the card number', () => {
    const parent = render(BarRow, {
      props: {
        line: makeCardLine({
          id: 'p1',
          title: 'Parent',
          showIndent: true,
          hasChildren: true,
          level: 0,
        }),
        axisWidth: 30,
        current: true,
        href: '/card/p1',
        viaTitle: false,
        pointed: false,
        onopen: vi.fn(),
        onopentitle: vi.fn(),
        onkeys: vi.fn(),
        onfocused: vi.fn(),
        ontoggle: vi.fn(),
      },
    });
    const toggle = parent.container.querySelector<HTMLElement>('[data-hierarchy-toggle="p1"]');
    expect(toggle).toHaveClass(
      'relative',
      'size-6',
      'shrink-0',
      'roomy:after:absolute',
      'roomy:after:-inset-y-2.5',
      'roomy:after:-left-2.5',
      'roomy:after:right-0',
    );
    expect(toggle).not.toHaveClass('roomy:size-touch', 'roomy:after:-inset-2.5');
    parent.unmount();

    const leaf = render(BarRow, {
      props: {
        line: makeCardLine({
          id: 'c1',
          title: 'Child',
          showIndent: true,
          hasChildren: false,
          level: 1,
        }),
        axisWidth: 30,
        current: false,
        href: '/card/c1',
        viaTitle: false,
        pointed: false,
        onopen: vi.fn(),
        onopentitle: vi.fn(),
        onkeys: vi.fn(),
        onfocused: vi.fn(),
      },
    });
    const spacer = leaf.container.querySelector<HTMLElement>('[data-hierarchy-spacer]');
    expect(spacer).toHaveClass('size-6', 'shrink-0');
    expect(spacer).not.toHaveClass('roomy:size-touch');
  });
});
