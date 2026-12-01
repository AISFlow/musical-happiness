import '@testing-library/jest-dom/vitest';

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

// jsdom has no layout engine, so `Element.prototype.getClientRects()` returns
// an empty list (`length === 0`), which makes Floating UI / bits-ui mark every
// popover anchor as detached (`visibility: hidden`) once its async position
// microtask settles. Connected, non-hidden elements get one box; tests that
// measure layout replace `getClientRects` or `getBoundingClientRect`.
if (typeof Element !== 'undefined') {
  // eslint-disable-next-line @typescript-eslint/unbound-method -- invoked with `.call(this)` below
  const originalGetClientRects = Element.prototype.getClientRects;
  Element.prototype.getClientRects = function getClientRects(this: Element): DOMRectList {
    const rects = originalGetClientRects.call(this);
    if (rects.length > 0 || !this.isConnected) return rects;
    if (this instanceof HTMLElement && (this.hidden || this.style.display === 'none')) return rects;
    const box = this.getBoundingClientRect();
    return Object.assign([box], {
      item: (index: number) => (index === 0 ? box : null),
    });
  };
}
