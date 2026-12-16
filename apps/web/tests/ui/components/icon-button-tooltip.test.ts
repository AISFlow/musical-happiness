/**
 * Styled bottom tooltips on `IconButton` and `Tooltip.mergeTipProps`:
 * - no native `title` double-tooltip attribute
 * - standalone rendering without an external `<Tooltip.Provider>`
 * - bottom tooltip on hover & keyboard `:focus-visible`, respecting `title` shortcut override
 * - automatic suppression when `aria-expanded="true"` or `data-state="open"` (without reopening)
 * - prop precedence and `aria-describedby` concatenation in `mergeTipProps`
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import IconButton from '$lib/components/icon-button/IconButton.svelte';
import { mergeTipProps } from '$lib/ui/tooltip/index.js';

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('IconButton styled bottom tooltips', () => {
  it('renders standalone without a native title and shows a bottom tooltip on hover', async () => {
    render(IconButton, { props: { label: 'Undo', title: '실행 취소 (⌘Z)' } });
    const button = screen.getByRole('button', { name: 'Undo' });

    expect(button).not.toHaveAttribute('title');
    await fireEvent.pointerEnter(button);
    await vi.advanceTimersByTimeAsync(200);

    const tip = document.querySelector('[data-slot="tooltip-content"]');
    expect(tip).not.toBeNull();
    expect(tip).toHaveAttribute('data-side', 'bottom');
    expect(tip).toHaveTextContent('실행 취소 (⌘Z)');

    await fireEvent.pointerLeave(button);
    await vi.advanceTimersByTimeAsync(50);
    expect(document.querySelector('[data-slot="tooltip-content"]')).toBeNull();
  });

  it('opens immediately on keyboard focus-visible and ignores non-keyboard focus', async () => {
    render(IconButton, { props: { label: 'Close' } });
    const button = screen.getByRole('button', { name: 'Close' });

    // Programmatic / mouse focus (`:focus-visible` false) does not pop a floating tooltip.
    const matchesSpy = vi.spyOn(button, 'matches').mockReturnValue(false);
    await fireEvent.focus(button);
    await vi.advanceTimersByTimeAsync(250);
    expect(document.querySelector('[data-slot="tooltip-content"]')).toBeNull();

    // Keyboard focus (`:focus-visible` true) opens the styled tooltip immediately.
    matchesSpy.mockImplementation((selector: string) => selector === ':focus-visible');
    await fireEvent.blur(button);
    await fireEvent.focus(button);
    await vi.advanceTimersByTimeAsync(0);
    const tip = document.querySelector('[data-slot="tooltip-content"]');
    expect(tip).toHaveAttribute('data-side', 'bottom');
    expect(tip).toHaveTextContent('Close');
  });

  it('suppresses tooltip when expanded via aria-expanded or data-state and stays closed on collapse', async () => {
    const { rerender } = render(IconButton, {
      props: { label: 'More actions', 'aria-expanded': false },
    });
    const button = screen.getByRole('button', { name: 'More actions' });

    await fireEvent.pointerEnter(button);
    await vi.advanceTimersByTimeAsync(200);
    expect(document.querySelector('[data-slot="tooltip-content"]')).toHaveTextContent(
      'More actions',
    );

    // Expanding hides the tooltip immediately without disabling the trigger button.
    await rerender({ label: 'More actions', 'aria-expanded': true });
    await vi.advanceTimersByTimeAsync(50);
    expect(document.querySelector('[data-slot="tooltip-content"]')).toBeNull();
    expect(button).not.toBeDisabled();

    // Collapsing does not resurrect the previously open tooltip.
    await rerender({ label: 'More actions', 'aria-expanded': false });
    await vi.advanceTimersByTimeAsync(250);
    expect(document.querySelector('[data-slot="tooltip-content"]')).toBeNull();

    // `data-state="open"` also prevents opening on hover.
    await rerender({
      label: 'More actions',
      'aria-expanded': false,
      'data-state': 'open',
    } as Record<string, unknown>);
    await fireEvent.pointerLeave(button);
    await fireEvent.pointerEnter(button);
    await vi.advanceTimersByTimeAsync(250);
    expect(document.querySelector('[data-slot="tooltip-content"]')).toBeNull();
  });

  it('omits the tooltip entirely when tooltip={false} is passed', async () => {
    render(IconButton, { props: { label: 'Quiet button', tooltip: false } });
    const button = screen.getByRole('button', { name: 'Quiet button' });
    expect(button).not.toHaveAttribute('title');
    await fireEvent.pointerEnter(button);
    await vi.advanceTimersByTimeAsync(250);
    expect(document.querySelector('[data-slot="tooltip-content"]')).toBeNull();
  });
});

describe('mergeTipProps', () => {
  it('lets caller attributes win while chaining handlers and combining aria-describedby', () => {
    const order: string[] = [];
    const merged = mergeTipProps(
      {
        id: 'tip-id',
        tabindex: 0,
        'data-state': 'closed',
        'aria-describedby': 'tooltip-desc',
        onclick: () => order.push('tip'),
      },
      {
        id: 'caller-id',
        tabindex: -1,
        'data-state': 'open',
        'aria-describedby': 'field-hint',
        onclick: () => order.push('caller'),
      },
    );

    expect(merged.id).toBe('caller-id');
    expect(merged.tabindex).toBe(-1);
    expect(merged['data-state']).toBe('open');
    expect(merged['aria-describedby']).toBe('tooltip-desc field-hint');
    (merged.onclick as (event: MouseEvent) => void)(new MouseEvent('click'));
    expect(order).toEqual(['tip', 'caller']);
  });
});
