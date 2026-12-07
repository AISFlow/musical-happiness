import { render, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import MathText from '$lib/components/math/MathText.svelte';
import * as mathModule from '$lib/editor/math.ts';

describe('MathText strictly lazy KaTeX rendering and security', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('never calls loadMath for plain text, currency, escaped dollars, or code spans', async () => {
    const loadSpy = vi.spyOn(mathModule, 'loadMath');
    const samples = [
      'Plain flashcard without formulas.',
      'Prices are $5 and $10 today.',
      'Code span `$e^{i\\pi} + 1 = 0$` is ignored.',
      'Escaped \\$x^2\\$ is literal text.',
      '```\n$$\\int_0^1 x\\,dx$$\n```',
    ];
    for (const text of samples) {
      const { container, unmount } = render(MathText, { props: { text, testId: 'plain-math' } });
      expect(container.querySelector('[data-math-slot]')).toBeNull();
      unmount();
    }
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(loadSpy).not.toHaveBeenCalled();
  });

  it('renders inline and display math lazily with role=math and KaTeX DOM nodes', async () => {
    const { container } = render(MathText, {
      props: {
        text: 'Inline $e^{i\\pi} + 1 = 0$ and display $$\\frac{1}{2}$$',
        testId: 'live-math',
      },
    });
    await waitFor(() => {
      const slots = container.querySelectorAll('[data-math-slot]');
      expect(slots).toHaveLength(2);
      expect(slots[0]?.getAttribute('data-math-state')).toBe('drawn');
      expect(slots[1]?.getAttribute('data-math-state')).toBe('drawn');
    });
    expect(container.querySelectorAll('.katex')).toHaveLength(2);
    expect(container.querySelector('[data-math-kind="inline"]')?.getAttribute('role')).toBe('math');
    expect(container.querySelector('[data-math-kind="display"]')?.getAttribute('role')).toBe(
      'math',
    );
  });

  it('blocks XSS, HTML extensions, javascript links, macro bombs, and deeply nested DOM attacks', async () => {
    const deepRoots = `${'\\sqrt{'.repeat(60)}x${'}'.repeat(60)}`;
    const mustRefuse = [
      '$\\htmlClass{evil}{x}$',
      '$\\htmlId{evil}{x}$',
      '$\\htmlData{x=1}{y}$',
      '$\\htmlStyle{color:red}{y}$',
      '$\\def\\a{\\a\\a}\\a$',
      `$${deepRoots}$`,
    ];

    for (const payload of mustRefuse) {
      const { container, unmount } = render(MathText, { props: { text: payload } });
      await waitFor(() => {
        const slot = container.querySelector('[data-math-slot]');
        expect(slot?.getAttribute('data-math-state')).toBe('error');
      });
      expect(container.querySelector('.evil')).toBeNull();
      unmount();
    }

    const neutralized = [
      '$<script>alert(1)</script>$',
      '$\\href{javascript:alert(1)}{click}$',
      '$\\url{javascript:alert(1)}$',
      '$\\includegraphics{https://evil.example/pixel.png}$',
    ];
    for (const payload of neutralized) {
      const { container, unmount } = render(MathText, { props: { text: payload } });
      await waitFor(() => {
        const state = container.querySelector('[data-math-slot]')?.getAttribute('data-math-state');
        expect(state === 'drawn' || state === 'error').toBe(true);
      });
      expect(container.querySelector('script')).toBeNull();
      expect(container.querySelector('img')).toBeNull();
      expect(container.querySelector('a')).toBeNull();
      unmount();
    }
  });

  it('cancels cleanly when unmounted while KaTeX is still loading', async () => {
    let resolveLoad!: (library: mathModule.MathLibrary) => void;
    const pending = new Promise<mathModule.MathLibrary>((resolve) => {
      resolveLoad = resolve;
    });
    vi.spyOn(mathModule, 'loadMath').mockReturnValueOnce(pending);

    const { unmount } = render(MathText, { props: { text: 'Pending $x^2 + 1$' } });
    unmount();
    resolveLoad({
      render: () => {
        throw new Error('must not render after unmount');
      },
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
});
