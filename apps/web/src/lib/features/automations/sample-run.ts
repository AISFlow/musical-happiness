/**
 * Trying a board's rules on a few of its cards: which cards, and what the
 * answers say of each rule taken together. Pure: the panel asks the server,
 * one card after another.
 */
import type {
  AutomationEffect,
  DryRunRule,
  DryRunVerdict,
} from '$lib/state/board-automation-types.ts';

/** The most cards a sample tries: each is a question of its own to the server. */
export const SAMPLE_MAX = 5;

export interface SampleCard {
  id: string;
  title: string;
}

/** What a dry run answered of a card; no rules where it could not be tried. */
export interface Trial {
  card: SampleCard;
  rules: readonly DryRunRule[] | undefined;
}

/**
 * What the trial of a card says of a rule: its verdict; that the card could not be tried;
 * or, of a rule made or deleted while the sample ran, that the answer has no such rule.
 */
export type SampleVerdict = DryRunVerdict | 'failed' | 'absent';

/** What the sample says of one rule. */
export interface RuleOutcome {
  id: string;
  name: string;
  /** What is said of it on each card tried, in their order. */
  verdicts: SampleVerdict[];
  /** How many of the cards answered for it. */
  answered: number;
  /** The cards it would run on, and what it would do to each. */
  matches: { card: SampleCard; effects: AutomationEffect[] }[];
}

/** At most `most` of `cards`, spread evenly from the first to the last, so that every column has a chance. */
export function sampleOf<Item>(cards: readonly Item[], most = SAMPLE_MAX): Item[] {
  if (cards.length <= most) return [...cards];
  const step = (cards.length - 1) / (most - 1);
  return Array.from({ length: most }, (_, at) => cards[Math.round(at * step)]).filter(
    (card) => card !== undefined,
  );
}

/** What `trials` say of each rule, in the order the rules run. */
export function outcomesOf(trials: readonly Trial[]): RuleOutcome[] {
  const outcomes = new Map<string, RuleOutcome>();
  const unanswered = trials.map(({ rules }) => (rules ? 'absent' : 'failed'));
  trials.forEach(({ card, rules }, at) => {
    for (const { automationId: id, name, verdict, effects } of rules ?? []) {
      const outcome: RuleOutcome = outcomes.get(id) ?? {
        ...{ id, name, answered: 0, matches: [] },
        verdicts: [...unanswered],
      };
      outcomes.set(id, outcome);
      outcome.verdicts[at] = verdict;
      outcome.answered += 1;
      if (verdict === 'fires') outcome.matches.push({ card, effects });
    }
  });
  return [...outcomes.values()];
}
