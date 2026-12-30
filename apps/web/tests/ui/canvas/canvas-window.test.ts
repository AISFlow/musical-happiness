/**
 * A canvas of 5,000 cards: what is made of it is what is near sight and what is held on to, and
 * a selection, a move or another place looked at makes anew only what it touches. What was not
 * made anew is told by its being the same object; no time is measured.
 */
import { flushSync } from 'svelte';
import { SvelteMap, SvelteSet } from 'svelte/reactivity';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { CanvasState, type CanvasSource } from '$lib/features/canvas/canvas-state.svelte.ts';
import { CanvasWindow, WINDOW_FROM } from '$lib/features/canvas/canvas-window.svelte.ts';
import {
  foundAt,
  foundOver,
  foundWithin,
  nearestOf,
  reaches,
  withOver,
} from '$lib/features/canvas/canvas-window.ts';
import { cardFeet } from '$lib/features/canvas/card-foot.ts';
import type { CanvasFlowEdge, CanvasFlowNode } from '$lib/features/canvas/flow-nodes.ts';
import { mapView, paintPlane } from '$lib/features/canvas/plane-painting.ts';
import { SelectionArea } from '$lib/features/canvas/selection-area.svelte.ts';
import type { ScreenPaint } from '$lib/features/canvas/tints.ts';
import { Whiteboard } from '$lib/features/canvas/whiteboard.svelte.ts';
import { newEdgeName } from '$lib/logic/canvas-items.ts';
import { isNearCurve } from '$lib/logic/canvas-paths.ts';
import { relationLink } from '$lib/logic/relations.ts';
import { createCard, type Card } from '$lib/logic/wire.ts';

import { watched } from '../../state/watched.svelte.ts';
import { fakeFrames, type Frames } from '../views/window-fakes.ts';

const MANY = 5000;
const ids = Array.from({ length: MANY }, (_, at) => `c${String(at)}`);

/** Card `at`, which comes after the one before it. */
function cardAt(id: string, at: number): Card {
  const before = ids[at - 1];
  const properties = before === undefined ? {} : { after: [relationLink(before)] };
  return createCard({ id, title: id, type: 'card', fields: { properties } } as never);
}

/** The names of what is another object than it was. */
function madeAnew<One extends { id: string }>(was: readonly One[], is: readonly One[]): string[] {
  expect(is).toHaveLength(was.length);
  return is.filter((one, at) => one !== was[at]).map((one) => one.id);
}

let frames: Frames;
beforeEach(() => {
  frames = fakeFrames();
});
afterEach(() => {
  vi.unstubAllGlobals();
});

describe('a canvas of 5,000 cards', () => {
  const drawnByHand = newEdgeName();

  /** The canvas of the first `many` cards, where `fields` say. */
  function canvasOf(many: number, fields: Record<string, unknown>) {
    const cards = ids.slice(0, many).map(cardAt);
    const property = { id: 'after', name: 'After', type: 'relation', options: [] };
    const source = {
      board: { workspace: {}, realCards: cards, board: { cardProperties: [property] } },
      view: { id: 'v', fields },
      cards,
    } as unknown as CanvasSource;
    const canvas = new CanvasState(() => source);
    const use = { writes: true, reached: true };
    const whiteboard = new Whiteboard(
      canvas,
      () => cards,
      () => use,
      'uid',
    );
    return { canvas, whiteboard };
  }

  it('makes anew only the node selected or moved, and the lines to it', () => {
    const { canvas, whiteboard } = canvasOf(MANY, {
      canvasPositions: { c7: { x: 5000, y: 0 } },
      canvasEdges: { [drawnByHand]: { from: 'c200', to: 'c300' } },
    });
    let drawn = { nodes: whiteboard.nodes, edges: whiteboard.edges };
    let draws = 0;
    const stop = watched(() => {
      drawn = { nodes: whiteboard.nodes, edges: whiteboard.edges };
      draws += 1;
    });
    const after = (change: () => void): [string[], string[]] => {
      const was = drawn;
      change();
      flushSync();
      return [madeAnew(was.nodes, drawn.nodes), madeAnew(was.edges, drawn.edges)];
    };
    expect(drawn.edges).toHaveLength(MANY);
    expect(after(() => whiteboard.selected.add('c100'))).toEqual([['c100'], []]);
    // A step of a drag: the card, and the lines that come to it and leave it.
    const drag = () => {
      canvas.preview('c100', { x: 9, y: 9 });
    };
    expect(after(drag)).toEqual([['c100'], ['c99>c100', 'c100>c101']]);
    // A plane that moves or is zoomed asks for nothing at all.
    const before = draws;
    after(() => {
      canvas.look({ x: 40, y: -300, zoom: 0.5 });
    });
    expect(draws).toBe(before);
    stop();
  });

  it('ends the rectangle that selects with its own pointer, whether or not that is told of', () => {
    const at = { x: 40, y: 40 };
    const area = new SelectionArea(canvasOf(1, {}).whiteboard, () => ({ x: 0, y: 0, zoom: 1 }));
    const pointer = (pointerId: number) => ({ pointerId, target: null }) as PointerEvent;
    for (const how of ['cancel', 'release', 'pressed'] as const) {
      area.begin(at, 1);
      area.cancel(pointer(2));
      area.release(pointer(2));
      expect(area.drawn, how).toBe(true);
      if (how === 'pressed') area.pressed(at);
      else area[how](pointer(1));
      area.move(at, 1);
      expect(area.drawn, how).toBe(false);
    }
  });

  /** A canvas looked at on a screen of 1,000 by 600, its cards in rows of fifty. */
  function windowOf(many: number, width = 1000, height = 600) {
    const canvasPositions = Object.fromEntries(
      ids
        .slice(0, many)
        .map((id, at) => [id, { x: (at % 50) * 250, y: Math.floor(at / 50) * 100 }]),
    );
    // Tab goes to the first arrow and the last from outside: their ends are held as well.
    const ends = { from: 'c0', to: 'c4999' };
    const canvasEdges = {
      [newEdgeName()]: ends,
      [drawnByHand]: { from: 'c4000', to: 'c4900' },
      [newEdgeName()]: ends,
    };
    const { whiteboard } = canvasOf(many, { canvasPositions, canvasEdges });
    const view = new SvelteMap([['shown', { x: 0, y: 0, zoom: 1 }]]);
    const focused = new SvelteSet<string>();
    const look = (x: number, y: number, zoom = 1) => view.set('shown', { x, y, zoom });
    const elements = new CanvasWindow({
      whiteboard,
      viewport: () => view.get('shown') ?? { x: 0, y: 0, zoom: 1 },
      width: () => width,
      height: () => height,
      focused: () => [...focused][0],
    });
    // As an effect does, the frame asked for before is let go of.
    let drop: (() => void) | undefined;
    const stop = watched(() => {
      drop?.();
      drop = elements.follow();
    });
    const names = () => elements.nodes.map(({ id }) => id);
    /** The most that were made anew in one of the frames until nothing more is to be made. */
    const settle = (): number => {
      let most = 0;
      flushSync();
      // The largest screen takes 43 frames; one that never comes to its end is a fault.
      for (let frame = 0; frames.waiting() > 0; frame += 1) {
        if (frame === 60) throw new Error('more is made in each of sixty frames');
        const was = new Set(names());
        frames.run();
        flushSync();
        most = Math.max(most, names().filter((id) => !was.has(id)).length);
      }
      return most;
    };
    return { whiteboard, look, focused, elements, names, settle, stop };
  }

  it('makes those near sight, a few in each frame, and none where they are too many', () => {
    const { whiteboard, look, elements, names, settle, stop } = windowOf(MANY);
    // Before any frame there are the first and the last, which Tab goes to.
    expect(names()).toEqual(['c0', 'c4999']);
    expect(settle()).toBeLessThanOrEqual(4);
    // Five across and seven down reach what the screen shows and a sixteenth more.
    const near = ids.filter((_, at) => at % 50 < 5 && at < 7 * 50);
    expect(names()).toEqual([...near, 'c4999']);
    // The same nodes as those of the whole canvas, which knows them all.
    expect(elements.nodes.every((node) => whiteboard.nodes.includes(node))).toBe(true);
    const [made, drawn] = [elements.isMade, elements.nodes];
    look(-20, -10);
    expect(settle()).toBe(0);
    expect(elements.isMade).toBe(made);
    expect(elements.nodes).toBe(drawn);
    // Kept while it is little larger than what is in sight, both across and down.
    const sight = { minX: 0, minY: 0, maxX: 100, maxY: 100 };
    expect(reaches({ ...sight, maxX: 125, maxY: 125 }, sight)).toBe(true);
    expect(reaches({ ...sight, maxY: 126 }, sight)).toBe(false);

    look(-6000, -5000);
    expect(settle()).toBeLessThanOrEqual(4);
    expect(names()).toContain('c2525');
    expect(names()).not.toContain('c1');
    expect(names().length).toBeLessThan(60);
    look(0, 0, 0.1);
    settle();
    expect(names()).toEqual(['c0', 'c4999']);
    stop();
  });

  it.each([
    [2560, 1440],
    [3840, 2160],
  ])('makes at most 200 on a screen of %i by %i, those around its middle', (width, height) => {
    const { look, focused, elements, names, settle, stop } = windowOf(MANY, width, height);
    // Come to from the whole plane, as a canvas that is opened is.
    look(0, 0, 0.1);
    settle();
    expect(names()).toEqual(['c0', 'c4999']);
    for (let zoom = 0.1; zoom < 1; zoom *= 1.05) {
      look(width / 2 - 6300 * zoom, height / 2 - 5040 * zoom, zoom);
      settle();
    }
    look(width / 2 - 6300, height / 2 - 5040);
    settle();
    focused.add('c3535');
    elements.hover({ x: 5, y: 5 });
    // More are in sight there at their full size, and the others of them are painted.
    expect(names().length).toBeGreaterThan(150);
    expect(names().length).toBeLessThanOrEqual(200);
    expect(names()).toContain(ids[50 * 50 + 25]);
    stop();
  });

  it('holds on to those beside the focus, the one pressed and the ends of a line in use', () => {
    const { look, focused, elements, names, settle, stop } = windowOf(MANY);
    look(0, 0, 0.1);
    settle();
    focused.add('c2000');
    expect(names()).toEqual(['c0', 'c1999', 'c2000', 'c2001', 'c4999']);
    focused.clear();
    focused.add(drawnByHand);
    expect(names()).toEqual(['c0', 'c4000', 'c4900', 'c4999']);
    expect(elements.edges.map(({ id }) => id)).toContain(drawnByHand);
    focused.clear();
    elements.hover({ x: 251, y: 201 });
    expect(names()).toEqual(['c0', 'c1010', 'c4999']);
    // Pressed, it is held on to wherever the pointer goes, until it is let go.
    elements.press({ x: 251, y: 201 });
    elements.hover({ x: 1, y: 11 });
    expect(names()).toContain('c1010');
    elements.release();
    elements.hover({ x: 1, y: 11 });
    expect(names()).toEqual(['c0', 'c50', 'c4999']);
    // The plane moves by two rows under the pointer, which rests.
    look(0, -20, 0.1);
    elements.rest();
    expect(names()).toEqual(['c0', 'c150', 'c4999']);
    // A press whose release was never told is over with the next one.
    elements.press({ x: 1, y: 11 });
    elements.press({ x: 251, y: 181 });
    expect(names()).toEqual(['c0', 'c1010', 'c4999']);
    stop();
  });

  it('gives Svelte Flow the selected ones that are not made as hidden, the same each time', () => {
    const { whiteboard, look, elements, settle, stop } = windowOf(MANY);
    look(0, 0, 0.1);
    settle();
    whiteboard.selectWithin({ x: 2490, y: 1990, width: 500, height: 200 });
    const chosen = () => elements.nodes.filter(({ selected }) => selected);
    expect(chosen().map(({ id, hidden }) => [id, hidden])).toEqual([
      ['c1010', true],
      ['c1011', true],
      ['c1060', true],
      ['c1061', true],
    ]);
    const was = chosen();
    elements.hover({ x: 276, y: 201 });
    expect(chosen().map((node, at) => node === was[at])).toEqual([true, false, true, true]);
    expect(chosen()[1]?.hidden).toBeUndefined();
    stop();
  });

  it('is made whole where the cards are few', () => {
    const { whiteboard, elements, stop } = windowOf(WINDOW_FROM - 1);
    expect(elements.nodes).toBe(whiteboard.nodes);
    expect(elements.edges).toBe(whiteboard.edges);
    stop();
  });

  it('finds what is at a point, and what a rectangle touches with its lines', () => {
    const { whiteboard, stop } = windowOf(MANY);
    const { nodes, edges, boxes, canvas } = whiteboard;
    const at = (x: number, y: number, zoom = 1) => foundAt({ x, y }, nodes, edges, zoom);
    expect(at(255, 105)).toEqual(['c51']);
    expect(at(235, 90)).toEqual([]);
    // From the bottom of c4000 to the top of c4900: beside it, nearer the farther it is looked at from.
    expect(at(118, 8089)).toEqual([drawnByHand]);
    expect(at(130, 8089)).toEqual([]);
    expect(at(130, 8089, 0.5)).toEqual([drawnByHand]);
    // On a line across the whole plane, where it bends.
    const [, a, b, t] =
      edges.find(({ source, target }) => source === 'c0' && target === 'c4999')?.data?.curve
        .points ?? [];
    if (!a || !b || !t) throw new Error('no line');
    const along = (axis: 'x' | 'y', part: number, s: number) =>
      (1 - part) ** 3 * s +
      3 * (1 - part) ** 2 * part * a[axis] +
      3 * (1 - part) * part ** 2 * b[axis] +
      part ** 3 * t[axis];
    for (const part of [1 / 48, 3 / 48]) {
      expect(
        isNearCurve(
          { points: [{ x: 220, y: 38 }, a, b, t] } as never,
          { x: along('x', part, 220), y: along('y', part, 38) },
          2,
        ),
      ).toBe(true);
    }
    // The least part of a card is enough.
    const area = { x: 219, y: 8075, width: 32, height: 10 };
    expect([...foundWithin(area, boxes, canvas.edges)]).toEqual(['c4000', 'c4001', drawnByHand]);
    stop();
  });

  it('makes what lies over a made one too, and finds it there', () => {
    const at = (id: string, x: number, zIndex: number, type = 'card') =>
      ({ id, type, position: { x, y: 0 }, width: 220, height: 76, zIndex }) as CanvasFlowNode;
    const nodes = [
      at('note', 200, 2, 'sticky'),
      at('one', 0, 1),
      at('two', 400, 1),
      at('far', 700, 1),
      at('frame', 0, -1, 'frame'),
    ];
    // The note lies over both cards; what lies over a frame is painted over it.
    const made = (...held: string[]) => [...withOver(new Set(held), nodes)];
    expect(made('one')).toEqual(['one', 'note']);
    expect(made('two', 'far')).toEqual(['two', 'far', 'note']);
    expect(made('note', 'frame')).toEqual(['note', 'frame']);
    // The note is made with the last card of those that are, though others are nearer than it.
    expect(nearestOf(['one', 'two', 'far', 'note'], 9, nodes)).toEqual(['one', 'note']);
    const over = (made: string, x: number) =>
      foundOver(made, { x, y: 9 }, foundAt({ x, y: 9 }, nodes, [], 1), nodes);
    expect(over('one', 210)).toEqual(['note']);
    expect(over('one', 10)).toEqual(['one']);
    // A handle of the card reaches past its side, over what lies there.
    expect(over('one', 225)).toEqual(['one']);
    expect(over('an arrow', 210)).toEqual(['note']);
    expect(over('an arrow', 300)).toEqual(['note']);
    expect(over('an arrow', 650)).toEqual(['an arrow']);
  });

  it('shows the whole plane and what is in sight in the middle of its map', () => {
    const [all, sight] = [
      { minX: 0, minY: 0, maxX: 1000, maxY: 100 },
      { minX: -1000, minY: 0, maxX: 0, maxY: 100 },
    ];
    const { x, y, zoom } = mapView(all, sight, 210, 120);
    expect(zoom).toBeCloseTo(0.1);
    expect([x, y]).toEqual([105, expect.closeTo(55)]);
  });
});

describe('what is painted', () => {
  const words: string[] = [];
  /** What was filled and written, in turn. */
  const steps: string[] = [];
  let letter = 6;
  // A surface that keeps what is written on it, each letter as wide as the next.
  const on = new Proxy(
    {},
    {
      get: (_, name) => {
        if (name === 'measureText') return (text: string) => ({ width: text.length * letter });
        return (text: unknown) => {
          if (name === 'fillText') words.push(String(text));
          if (name === 'fill') steps.push('fill');
          else if (name === 'fillText') steps.push(String(text));
        };
      },
      set: () => true,
    },
  ) as unknown as CanvasRenderingContext2D;
  const paint = { tints: {}, inks: {}, options: {} } as unknown as ScreenPaint;
  const sight = { minX: 0, minY: 0, maxX: 9000, maxY: 9000 };
  beforeEach(() => {
    words.length = 0;
    letter = 6;
  });

  it('covers the words of a card with the one that lies over it, a selected one over a note', () => {
    const cardOf = (title: string, zIndex: number) =>
      ({
        ...{ id: title, type: 'card', position: { x: 0, y: 0 }, width: 220, height: 76, zIndex },
        data: { card: createCard({ id: title, title, type: 'card' } as never) },
      }) as unknown as CanvasFlowNode;
    const note = {
      ...{ id: 'note', type: 'sticky', position: { x: 0, y: 0 }, width: 220, height: 76 },
      ...{ zIndex: 2, data: { item: { kind: 'sticky', text: 'Note', width: 220, height: 76 } } },
    } as unknown as CanvasFlowNode;
    const footOf = () => ({ chips: [], due: '', people: [] });
    const look = { sight, zoom: 1, paint, font: { family: 'x' }, footOf, titleOf: vi.fn() };
    vi.stubGlobal(
      'Path2D',
      class {
        roundRect = vi.fn();
      },
    );
    steps.length = 0;
    paintPlane(
      on,
      [cardOf('Chosen', 3), cardOf('Under', 1), cardOf('Over', 1), note],
      [],
      () => false,
      look,
    );
    expect(steps).toEqual(['Under', 'Over', 'Note', 'Chosen'].flatMap((name) => ['fill', name]));
  });

  it('has the words of an arrow in its middle, where they are found first', () => {
    const line = (id: string, x: number, label?: string) =>
      ({
        ...{ id, source: 'a', target: 'b' },
        data: {
          edge: { from: 'a', to: 'b', ...(label && { label }) },
          curve: {
            points: [0, 0, 400, 400].map((y) => ({ x, y })),
            middle: { x, y: 200 },
          },
        },
      }) as unknown as CanvasFlowEdge;
    // The line lies beside the sight, its words reach into it.
    const edges = [line('named', 9020, 'blocks'), line('plain', 9000)];
    const look = { sight, paint, font: { family: 'x' }, footOf: vi.fn(), titleOf: vi.fn() };
    paintPlane(on, [], edges, () => false, { ...look, zoom: 0.2 });
    expect(words).toEqual([]);
    paintPlane(on, [], edges, () => false, { ...look, zoom: 0.5 });
    expect(words).toEqual(['blocks']);
    expect(foundAt({ x: 9000, y: 200 }, [], edges, 1)).toEqual(['named']);
    expect(foundAt({ x: 9000, y: 100 }, [], edges, 1)).toEqual(['plain']);
  });

  it('says of a card what a made one says: its title, its chips, when it is due and who it is for', () => {
    const template = (id: string, type: string, options: unknown[] = []) => ({
      id,
      name: id,
      type,
      options,
    });
    const options = [{ id: 'o1', label: 'In review', color: 'green' }];
    const board = {
      board: {
        cardProperties: [
          template('state', 'select', options),
          template('day', 'date'),
          template('owner', 'person'),
        ],
      },
      workspace: { users: [], userName: (id: string) => (id === 'u1' ? 'Hana' : undefined) },
    };
    const properties = { state: 'o1', day: { from: '2026-11-09', to: '2026-11-12' }, owner: 'u1' };
    const nodes = ['Plan', 'Made'].map((title, at) => ({
      id: title,
      type: 'card',
      position: { x: at * 250, y: 0 },
      width: 220,
      height: 76,
      data: {
        card: createCard({ id: title, title, type: 'card', fields: { properties } } as never),
      },
    })) as unknown as CanvasFlowNode[];
    const now = Date.UTC(2026, 10, 1);
    const footOf = cardFeet(board as never, [], { locale: 'en', timeZone: 'UTC', now });
    const show = (zoom: number, font = { family: 'x' }) => {
      words.length = 0;
      const look = { sight, zoom, paint, font, footOf, titleOf: () => undefined };
      paintPlane(on, nodes, [], (id) => id === 'Made', look);
      return words;
    };
    // The date takes the room it needs, and the chip gives way.
    expect(show(0.5)).toEqual(['Plan', '', 'November 09 → November 12', 'H']);
    // Measured again once a font has arrived.
    letter = 3;
    const arrived = { family: 'x' };
    expect(show(0.5, arrived)).toEqual(['Plan', 'In review', 'November 09 → November 12', 'H']);
    // From far off there is nothing to read.
    expect(show(0.2, arrived)).toEqual([]);
  });
});
