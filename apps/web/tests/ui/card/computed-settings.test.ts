/**
 * Settings for computed (`formula`, `rollup`) and deadline (`date`) properties:
 * rollup aggregate switches drop incompatible date properties, `min`/`max`
 * include `createdTime`/`updatedTime`, existing formulas can be cleared back to
 * empty, and refused saves keep the panel open with an inline error.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ComputedSettings from '$lib/features/card/ComputedSettings.svelte';
import { BackendError } from '$lib/state/backend.ts';

import { openFirstBoard } from '../../state/support.ts';

afterEach(cleanup);

async function setupBoard() {
  const made = await openFirstBoard();
  await made.board.changeBoard((current) => ({
    ...current,
    cardProperties: [
      ...current.cardProperties,
      { id: 'est', name: 'Estimate', type: 'number', options: [] },
      { id: 'due', name: 'Due', type: 'date', options: [] },
      { id: 'created', name: 'Created', type: 'createdTime', options: [] },
      { id: 'updated', name: 'Updated', type: 'updatedTime', options: [] },
      { id: 'calc', name: 'Calc', type: 'formula', options: [], formula: 'prop("Estimate") * 2' },
      {
        id: 'roll',
        name: 'Roll',
        type: 'rollup',
        options: [],
        rollup: { source: 'subCards', aggregate: 'min', propertyId: 'due' },
      },
    ],
  }));
  const template = (id: string) => {
    const found = made.board.board?.cardProperties.find((p) => p.id === id);
    if (!found) throw new Error(`missing property ${id}`);
    return found;
  };
  return { ...made, template };
}

describe('ComputedSettings', () => {
  it('offers createdTime/updatedTime for min/max and clears incompatible date property when switching to sum', async () => {
    const { board, template } = await setupBoard();
    const onDone = vi.fn();
    render(ComputedSettings, { board, template: template('roll'), onDone });

    const propertySelect = screen.getByTestId('rollup-property');
    expect(propertySelect).toHaveTextContent('Due');
    expect(propertySelect).toHaveTextContent('Created');
    expect(propertySelect).toHaveTextContent('Updated');
    expect(screen.getByTestId('rollup-save')).not.toBeDisabled();

    await fireEvent.change(screen.getByTestId('rollup-aggregate'), { target: { value: 'sum' } });
    expect(screen.getByTestId<HTMLSelectElement>('rollup-property').value).toBe('');
    expect(screen.getByTestId('rollup-save')).toBeDisabled();
  });

  it('allows clearing an existing formula back to empty', async () => {
    const { board, template } = await setupBoard();
    const onDone = vi.fn();
    render(ComputedSettings, { board, template: template('calc'), onDone });

    await fireEvent.input(screen.getByTestId('formula-text'), { target: { value: '' } });
    const save = screen.getByTestId('formula-save');
    expect(save).not.toBeDisabled();
    await fireEvent.click(save);
    await waitFor(() => {
      expect(onDone).toHaveBeenCalledOnce();
    });
    expect(template('calc').formula).toBeUndefined();
  });

  it('keeps the settings open and shows an inline error when saving fails', async () => {
    const { board, backend, template } = await setupBoard();
    const onDone = vi.fn();
    render(ComputedSettings, { board, template: template('due'), onDone });

    backend.failNext('patchContainer', new BackendError(403));
    await fireEvent.click(screen.getByTestId('deadline-mode-aoe'));
    await waitFor(() => {
      expect(screen.getByTestId('computed-save-error').textContent).not.toBe('');
    });
    expect(onDone).not.toHaveBeenCalled();
  });
});
