import { cleanup, render } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import GraphPicture from '$lib/features/graph/GraphPicture.svelte';
import type { GraphNode, WorkspaceGraph } from '$lib/state/graph-types.ts';

class FakeResize {
  readonly #cb: ResizeObserverCallback;
  constructor(cb: ResizeObserverCallback) {
    this.#cb = cb;
  }
  observe(target: Element): void {
    this.#cb(
      [
        {
          target,
          contentRect: { width: 400, height: 300 },
        } as ResizeObserverEntry,
      ],
      this,
    );
  }
  unobserve = vi.fn();
  disconnect = vi.fn();
}

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', FakeResize);
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(400);
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(300);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function makeNode(
  id: string,
  title: string,
  kind: GraphNode['kind'] = 'card',
  degree = 1,
): GraphNode {
  return {
    id,
    kind,
    title,
    containerId: 'c1',
    containerTitle: 'Container',
    containerKind: kind === 'wiki' || kind === 'page' ? 'wiki' : 'board',
    degree,
  };
}

describe('GraphPicture label de-overlap, truncation, and viewport clamping', () => {
  it('prioritizes hubs and higher degree nodes, truncates long unfocused labels, and clamps clipped edges', async () => {
    const longTitle = '아주 긴 한국어 지식 그래프 노드 제목 테스트입니다';
    const graph: WorkspaceGraph = {
      nodes: [
        makeNode('hub', '핵심 보드 허브', 'board', 2),
        makeNode('overlap-card', '겹치는 카드', 'card', 10),
        makeNode('long-card', longTitle, 'card', 5),
        makeNode('edge-card', '화면 밖 잘림', 'card', 4),
      ],
      edges: [
        { sourceId: 'hub', targetId: 'overlap-card', kind: 'body_link' },
        { sourceId: 'hub', targetId: 'long-card', kind: 'body_link' },
      ],
      truncated: false,
    };
    const positions = new Map([
      ['hub', { x: 200, y: 120 }],
      ['overlap-card', { x: 208, y: 122 }],
      ['long-card', { x: 200, y: 210 }],
      ['edge-card', { x: 6, y: 120 }],
    ]);
    const baseProps = {
      graph,
      positions,
      viewport: { x: 0, y: 0, zoom: 1 },
      range: { min: 0.1, max: 4 },
      selected: undefined as string | undefined,
      width: 400,
      height: 300,
      onLook: vi.fn(),
      onSelect: vi.fn(),
      onOpen: vi.fn(),
    };

    const { container, rerender } = render(GraphPicture, { props: baseProps });
    const textOf = (id: string) =>
      container.querySelector(`[data-node-id="${id}"] text`)?.textContent.trim();
    const titleOf = (id: string) =>
      container.querySelector(`[data-node-id="${id}"] title`)?.textContent.trim();

    // Hub wins over overlapping card despite lower degree; clipped edge card is omitted.
    expect(textOf('hub')).toBe('핵심 보드 허브');
    expect(textOf('overlap-card')).toBeUndefined();
    expect(textOf('edge-card')).toBeUndefined();

    // Unfocused long label is truncated to <= 18 characters with ellipsis while <title> stays full.
    const truncated = textOf('long-card');
    expect(truncated).toBeDefined();
    expect(truncated?.endsWith('…')).toBe(true);
    expect(Array.from(truncated ?? '').length).toBeLessThanOrEqual(18);
    expect(titleOf('long-card')).toBe(longTitle);
    expect(titleOf('overlap-card')).toBe('겹치는 카드');
    expect(titleOf('edge-card')).toBe('화면 밖 잘림');

    // Focusing the long-title node renders its full untruncated label centered when it fits.
    await rerender({ ...baseProps, selected: 'long-card' });
    expect(textOf('long-card')).toBe(longTitle);
    expect(
      container.querySelector('[data-node-id="long-card"] text')?.getAttribute('x'),
    ).toBeNull();
  });

  it('accounts for wide Latin glyph width in collision/edge checks and clamps focused near-edge labels inward', async () => {
    const wideTitle = 'WWWWWWWWWWWWWWWWWW';
    const graph: WorkspaceGraph = {
      nodes: [
        makeNode('wide-hub', wideTitle, 'board', 5),
        makeNode('wide-neighbor', 'Neighbor', 'card', 2),
        makeNode('wide-edge', wideTitle, 'card', 4),
        makeNode('left-edge', 'Long Focused Left Edge Label', 'card', 2),
        makeNode('right-edge', 'Long Focused Right Edge Label', 'card', 2),
      ],
      edges: [],
      truncated: false,
    };
    const positions = new Map([
      // wide-hub label width is 18 * 10.5 + 14 = 203px (halfW = 101.5px) -> spans [98.5, 301.5].
      ['wide-hub', { x: 200, y: 80 }],
      // wide-neighbor at x = 310 has halfW = (8.5 + 7*7 + 14)/2 = 35.75 -> spans [274.25, 345.75], colliding with wide-hub.
      ['wide-neighbor', { x: 310, y: 82 }],
      // wide-edge at x = 75 would pass a naive 7px/char estimate (75 - 67 = 8 >= 4) but clips under wide-Latin metrics (75 - 101.5 < 4).
      ['wide-edge', { x: 75, y: 180 }],
      ['left-edge', { x: 12, y: 240 }],
      ['right-edge', { x: 388, y: 240 }],
    ]);
    const baseProps = {
      graph,
      positions,
      viewport: { x: 0, y: 0, zoom: 1 },
      range: { min: 0.1, max: 4 },
      selected: undefined as string | undefined,
      width: 400,
      height: 300,
      onLook: vi.fn(),
      onSelect: vi.fn(),
      onOpen: vi.fn(),
    };

    const { container, rerender } = render(GraphPicture, { props: baseProps });
    const textEl = (id: string) => container.querySelector(`[data-node-id="${id}"] text`);

    expect(textEl('wide-hub')?.textContent.trim()).toBe(wideTitle);
    expect(textEl('wide-neighbor')).toBeNull();
    expect(textEl('wide-edge')).toBeNull();

    // Focusing left-edge shifts <text x> positively so its left boundary stays inside VIEWPORT_MARGIN.
    await rerender({ ...baseProps, selected: 'left-edge' });
    const leftText = textEl('left-edge');
    expect(leftText?.textContent.trim()).toBe('Long Focused Left Edge Label');
    const leftDx = Number(leftText?.getAttribute('x'));
    expect(leftDx).toBeGreaterThan(50);

    // Focusing right-edge shifts <text x> negatively so its right boundary stays inside width - VIEWPORT_MARGIN.
    await rerender({ ...baseProps, selected: 'right-edge' });
    const rightText = textEl('right-edge');
    expect(rightText?.textContent.trim()).toBe('Long Focused Right Edge Label');
    const rightDx = Number(rightText?.getAttribute('x'));
    expect(rightDx).toBeLessThan(-50);

    // Zoomed in (zoom = 2): local x shift is scaled by 1 / zoom so screen X lands at the clamped coordinate.
    await rerender({
      ...baseProps,
      viewport: { x: 0, y: 0, zoom: 2 },
      selected: 'left-edge',
    });
    const zoomedDx = Number(textEl('left-edge')?.getAttribute('x'));
    expect(zoomedDx).toBeGreaterThan(0);
    expect(zoomedDx).toBeLessThan(leftDx);
  });
});
