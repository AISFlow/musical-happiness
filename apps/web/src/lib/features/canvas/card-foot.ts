/**
 * The row under the title of a card that is painted on a canvas and not made: its chips, when
 * it is due and who it is for, where and as wide as a made card has them (CardNode.svelte).
 */
import { avatarColor, avatarInitial } from '$lib/components/avatar/avatar.ts';
import type { OptionColor } from '$lib/components/option-chip/colors.ts';
import type { DisplayContext } from '$lib/logic/format.ts';
import { propertyBehavior } from '$lib/logic/properties.ts';
import type { Point } from '$lib/logic/viewport.ts';
import type { Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import { cardParts } from './card-parts.ts';
import type { Font } from './plane-surface.svelte.ts';
import type { ScreenPaint } from './tints.ts';

/** Between two parts of the row, and beside the words of a chip. */
const GAP = 4;
const CHIP_PADDING = 6;
/** How wide the picture of a person is. */
const PERSON = 20;

export interface CardFoot {
  readonly chips: readonly { readonly name: string; readonly color: OptionColor }[];
  readonly due: string;
  readonly people: readonly { readonly initial: string; readonly color: OptionColor }[];
}

/** What the rows of the cards of `board` say: each read once while its card, the options and the people are the same. */
export function cardFeet(
  board: BoardStore,
  shownProperties: readonly string[],
  context: DisplayContext,
): (card: Card) => CardFoot {
  const known = new WeakMap<Card, { foot: CardFoot; of: unknown; users: unknown }>();
  return (card) => {
    const { users } = board.workspace;
    const kept = known.get(card);
    if (kept && kept.of === board.board && kept.users === users) return kept.foot;
    const { chips, due, people } = cardParts(card, board, shownProperties);
    const value = due && card.fields.properties[due.id];
    const written = due && propertyBehavior(due.type).displayValue(value, card, due, context);
    const foot: CardFoot = {
      chips: chips.map(({ name, color }) => ({ name, color: color as OptionColor })),
      due: String(written ?? '').replace(' -> ', ' → '),
      people: people.map((id) => ({
        initial: avatarInitial(board.workspace.userName(id) ?? '?', context.locale),
        color: avatarColor(id),
      })),
    };
    known.set(card, { foot, of: board.board, users });
    return foot;
  };
}

/** The chips of a row as wide as there is room for, each with as much of its name. */
interface LaidFoot {
  /** What its words were measured in. */
  readonly font: Font;
  readonly chips: readonly { x: number; width: number; words: string; color: OptionColor }[];
  readonly dueAt: number;
  /** At the end of the row, or after what takes all of it. */
  readonly peopleAt: number;
}

const laid = new WeakMap<CardFoot, LaidFoot>();

function laidOut(
  on: CanvasRenderingContext2D,
  foot: CardFoot,
  width: number,
  font: Font,
): LaidFoot {
  const kept = laid.get(foot);
  if (kept?.font === font) return kept;
  const wide = (words: string): number => on.measureText(words).width;
  const wanted = foot.chips.map(({ name }) => wide(name) + 2 * CHIP_PADDING);
  const all = wanted.reduce((sum, one) => sum + one, 0);
  // The date and the people stay as wide as they are: the chips give way.
  const due = foot.due ? wide(foot.due) + GAP : 0;
  const people = foot.people.length * PERSON;
  const room = width - due - people - foot.chips.length * GAP;
  const share = Math.min(1, Math.max(0, room) / (all || 1));
  let x = 0;
  const chips = foot.chips.map(({ name, color }, at) => {
    const chip = Math.max(2 * CHIP_PADDING, (wanted[at] ?? 0) * share);
    let words = name;
    while (
      words !== '' &&
      wide(words === name ? name : `${words}…`) > chip - 2 * CHIP_PADDING + 0.5
    )
      words = words.slice(0, -1);
    const found = { x, width: chip, words: words === name || !words ? words : `${words}…`, color };
    x += chip + GAP;
    return found;
  });
  const made = { font, chips, dueAt: x, peopleAt: Math.max(width - people, x + due) };
  laid.set(foot, made);
  return made;
}

/** Paints `foot` in the row that begins `at` and is `width` wide; what does not fit is cut there. */
export function paintFoot(
  on: CanvasRenderingContext2D,
  foot: CardFoot,
  { x, y }: Point,
  width: number,
  paint: ScreenPaint,
  font: Font,
): void {
  if (foot.chips.length + foot.people.length === 0 && !foot.due) return;
  on.font = `12px ${font.family}`;
  const { chips, dueAt, peopleAt } = laidOut(on, foot, width, font);
  const isCut = peopleAt + foot.people.length * PERSON > width;
  if (isCut) {
    on.save();
    on.beginPath();
    on.rect(x, y, width, PERSON);
    on.clip();
  }
  for (const chip of chips) {
    on.fillStyle = paint.options[chip.color];
    on.beginPath();
    on.roundRect(x + chip.x, y + 1, chip.width, 18, 6);
    on.fill();
    on.fillStyle = paint.foreground;
    on.fillText(chip.words, x + chip.x + CHIP_PADDING, y + 14);
  }
  if (foot.due) {
    on.fillStyle = paint.muted;
    on.fillText(foot.due, x + dueAt, y + 14);
  }
  on.textAlign = 'center';
  foot.people.forEach(({ initial, color }, at) => {
    const middle = x + peopleAt + (at + 0.5) * PERSON;
    on.fillStyle = paint.options[color];
    on.beginPath();
    on.arc(middle, y + PERSON / 2, PERSON / 2, 0, 2 * Math.PI);
    on.fill();
    on.fillStyle = paint.foreground;
    on.fillText(initial, middle, y + 14);
  });
  on.textAlign = 'start';
  if (isCut) on.restore();
}
