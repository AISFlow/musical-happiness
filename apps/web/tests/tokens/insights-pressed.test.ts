/**
 * The chosen button of the insights' choices (`ChoiceButtons.svelte`), on the
 * tokens of both themes: its words 4.5 to 1 on its own tint over the dialog,
 * and its outline 3 to 1 against the dialog, so that it is told from the
 * others without its tint. The tint is read from the component's own style.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { contrast, over, parseOklch } from '../support/color.ts';

const read = (file: string): string =>
  readFileSync(path.resolve(import.meta.dirname, '../../src', file), 'utf8');
const css = read('styles/app.css');
const component = read('lib/features/board-insights/ChoiceButtons.svelte');

/** The colour token `name` of the theme whose rule has this selector. */
function token(selector: ':root' | '.dark', name: string) {
  const block = new RegExp(`(?:^|\\n)${selector.replace('.', '\\.')}\\s*\\{([^}]*)\\}`).exec(css);
  const value = new RegExp(`--${name}:\\s*(oklch\\([^)]*\\))`).exec(block?.[1] ?? '')?.[1];
  if (!value) throw new Error(`${selector} has no --${name}`);
  return parseOklch(value);
}

const pressed = /\[aria-pressed='true'\]\)\s*\{([^}]*)\}/.exec(component)?.[1] ?? '';
const share = Number(/var\(--primary\) (\d+)%, transparent/.exec(pressed)?.[1]) / 100;

describe.each([':root', '.dark'] as const)('the chosen button on %s', (theme) => {
  const primary = token(theme, 'primary');
  it.each(['background', 'popover'])('is read and told apart on --%s', (surface) => {
    const under = token(theme, surface);
    expect(pressed).toContain('color: var(--primary)');
    expect(pressed).toContain('border-color: var(--primary)');
    expect(contrast(primary, over({ ...primary, alpha: share }, under))).toBeGreaterThanOrEqual(
      4.5,
    );
    expect(contrast(primary, under)).toBeGreaterThanOrEqual(3);
  });
});
