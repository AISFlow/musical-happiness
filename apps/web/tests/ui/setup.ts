import '@testing-library/jest-dom/vitest';
import { configure } from '@testing-library/svelte';

// `findBy…` and `waitFor` give up after a second by default. A runner with two processors
// takes longer than that to load a lazy chunk (`body-versions`, `sort-editor`) now and then.
// Under Vitest's five seconds for a test, so what is never found is still named.
configure({ asyncUtilTimeout: 4000 });

// jsdom has no pointer capture. As a browser does for a pointer that is not
// down (a synthetic event's), capturing one is refused; a test that needs it
// taken replaces `setPointerCapture`.
if (typeof Element !== 'undefined' && typeof Element.prototype.setPointerCapture !== 'function') {
  Element.prototype.setPointerCapture = () => {
    throw new DOMException('No active pointer', 'NotFoundError');
  };
}

// jsdom has no media queries. Every query answers "no": a light screen, a
// mouse. A test that needs another answer replaces `window.matchMedia`.
if (typeof window !== 'undefined' && typeof window.matchMedia !== 'function') {
  window.matchMedia = (query: string): MediaQueryList => {
    const list = new EventTarget() as MediaQueryList;
    Object.assign(list, {
      matches: false,
      media: query,
      onchange: null,
      addListener: () => undefined,
      removeListener: () => undefined,
    });
    return list;
  };
}

// jsdom has no ResizeObserver. Bits UI floating layers (`Tooltip`, `Popover`) observe
// their content element via `window.ResizeObserver`; a test that drives resize events
// replaces `ResizeObserver` with its own stub.
if (typeof window !== 'undefined' && typeof window.ResizeObserver !== 'function') {
  class StubResizeObserver implements ResizeObserver {
    observe(): void {
      /* no-op in jsdom */
    }
    unobserve(): void {
      /* no-op in jsdom */
    }
    disconnect(): void {
      /* no-op in jsdom */
    }
  }
  window.ResizeObserver = StubResizeObserver;
  globalThis.ResizeObserver = StubResizeObserver;
}
