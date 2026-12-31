/** Where a drag would go: by the place of the pointer over what the page draws, and by a key. */
import {
  dropRegion,
  dropTarget,
  intersectRect,
  type Axis,
  type Destination,
  type KeyboardStep,
  type Placement,
  type Point,
  type Rect,
} from '$lib/logic/drop-target.ts';

import { rectMap } from './auto-scroll.ts';
import { ITEM, LIST, placeAmong, ZONE, type SortableDom } from './sortable-dom.ts';

interface Dragged {
  axis: Axis | undefined;
  placement: Placement;
  /** The items on their way, which take no place. */
  carried: ReadonlySet<string>;
  /** A row of items runs against the x coordinate. */
  reversed: boolean;
}

export interface Pointed {
  /** Where the lists and zones are, measured now: the auto-scroll of the same frame reads them again. */
  measured: Map<HTMLElement, DOMRect>;
  /** What is under the pointer, `to` undefined outside of the root; none where nothing says. */
  over: { to: Destination | undefined } | undefined;
}

function viewport(): Rect {
  return { left: 0, top: 0, width: window.innerWidth, height: window.innerHeight };
}

/** What letting go at `point` would do, by where the page draws its lists, zones and items now. */
export function pointedAt(
  point: Point,
  page: SortableDom,
  root: HTMLElement,
  { axis, placement, carried, reversed }: Dragged,
): Pointed {
  // The boxes of the lists and zones first, and then the items of the one
  // list the pointer picks: the cost of a frame does not grow with the
  // other lists.
  const measured = rectMap();
  const rootRect = root.getBoundingClientRect();
  measured.set(root, rootRect);
  const bounds = intersectRect(rootRect, viewport());
  const lists: { element: HTMLElement; id: string; rect: DOMRect }[] = [];
  const zones: { id: string; rect: DOMRect }[] = [];
  for (const element of page.all(LIST, ZONE)) {
    const rect = element.getBoundingClientRect();
    measured.set(element, rect);
    const listId = element.getAttribute(LIST);
    if (listId === null) zones.push({ id: element.getAttribute(ZONE) ?? '', rect });
    else lists.push({ element, id: listId, rect });
  }
  const over = (to: Destination | undefined): Pointed => ({ measured, over: { to } });
  const region = dropRegion(point, { bounds, zones, lists, axis });
  if (!region) return { measured, over: undefined };
  if (region.kind === 'outside') return over(undefined);
  if (region.kind === 'zone') return over({ kind: 'zone', zoneId: region.zoneId });
  if (placement === 'list') return over({ kind: 'list', listId: region.list.id });

  const { element, id, rect } = region.list;
  const nested = lists.some(
    (other) => other.element !== element && element.contains(other.element),
  );
  const staying = page
    .itemsOf(element, nested)
    .filter((item) => !carried.has(item.getAttribute(ITEM) ?? ''));
  const items = staying.map((item) => item.getBoundingClientRect());
  const place = dropTarget(point, [{ id, rect, items }], { axis, bounds, reversed });
  if (!place) return { measured, over: undefined };
  return over({ kind: 'index', ...place, index: placeAmong(staying, place.index) });
}

/** The step a key stands for: along the axis within a list, across it between lists. */
export function stepFor(
  key: string,
  axis: Axis | undefined,
  page: SortableDom,
): KeyboardStep | undefined {
  const vertical = (axis ?? 'y') === 'y';
  switch (key) {
    case 'ArrowUp':
      return vertical ? 'previous' : 'previousList';
    case 'ArrowDown':
      return vertical ? 'next' : 'nextList';
    case 'ArrowLeft':
    case 'ArrowRight': {
      const forward = (key === 'ArrowRight') !== page.rtl();
      if (vertical) return forward ? 'nextList' : 'previousList';
      return forward ? 'next' : 'previous';
    }
    case 'Home':
      return 'first';
    case 'End':
      return 'last';
    default:
      return undefined;
  }
}
