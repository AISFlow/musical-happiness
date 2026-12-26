/**
 * A trip's settlement as a message to send to the companions: Markdown in the
 * reader's language that reads as it is in a chat too (headings and lists, no
 * table). The whole spent, by currency and by kind, what each paid and owes,
 * and who sends whom how much. What the sums leave out (expenses without a
 * rate, or without a payer) is said with them.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { categoryShares, formatShare } from '$lib/logic/trip-expense-summary.ts';
import { formatMoney } from '$lib/logic/trip-settle.ts';
import type { TripSettings, TripSettlementSummary } from '$lib/state/trip-types.ts';

import { categoryName } from './trip-format.ts';

export interface SettlementTextInput {
  title: string;
  settings: Pick<TripSettings, 'startDate' | 'endDate'>;
  settlement: TripSettlementSummary;
  locale: string;
}

/**
 * What a person wrote, on one line, with what Markdown would read as markup escaped. The
 * backtick is `\x60` in the pattern: the scan for the messages a file names (`tools/i18n/keys.ts`)
 * reads a bare one as the start of a template, and would miss every message after it.
 */
function plain(text: string): string {
  return text
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/[\\\x60*_[\]|<>~#]/g, (character) => `\\${character}`);
}

const section = (heading: string, lines: readonly string[]): string =>
  [`## ${heading}`, ...lines.map((line) => `- ${line}`)].join('\n');

export function settlementText(input: SettlementTextInput): string {
  const { settings, settlement, locale } = input;
  const home = settlement.homeCurrency;
  const money = (minor: number, currency = home): string => formatMoney(minor, currency, locale);
  const title = plain(input.title) || m.trip_untitled();
  const dates = [settings.startDate, settings.endDate].filter(Boolean).join(' – ');

  const currencies = settlement.totalsByCurrency.map((total) => {
    const paid = money(total.amountMinor, total.currency);
    if (total.currency === home) return paid;
    return settlement.unmappedCurrencies.includes(total.currency)
      ? `${paid} (${m.trip_rate_missing({ currency: total.currency, home })})`
      : `${paid} ≈ ${money(total.homeMinor)}`;
  });
  const categories = categoryShares(settlement.totalsByCategory).map(
    (one) =>
      `${categoryName(one.category)}: ${money(one.homeMinor)} (${formatShare(one.share, locale)})`,
  );
  const balances = settlement.travelerBalances.map((one) =>
    m.trip_settle_text_balance({
      name: plain(one.travelerName),
      paid: money(one.paidHomeMinor),
      owed: money(one.owedHomeMinor),
      net: money(one.netHomeMinor),
    }),
  );
  const transfers = settlement.transfers.map(
    (one) =>
      `${plain(one.fromTravelerName)} → ${plain(one.toTravelerName)}: ${money(one.amountHomeMinor)}`,
  );
  const unassigned = settlement.unassignedExpenseIds.length;

  return [
    `# ${m.trip_settle_text_title({ title })}`,
    dates,
    m.trip_settle_text_intro(),
    `**${m.trip_settle_total({ amount: money(settlement.totalHomeMinor) })}**`,
    section(m.trip_by_currency(), currencies),
    categories.length > 0 ? section(m.trip_by_category(), categories) : '',
    balances.length > 0 ? section(m.trip_settle_text_by_traveler(), balances) : '',
    section(m.trip_transfers(), transfers.length > 0 ? transfers : [m.trip_transfers_none()]),
    unassigned > 0
      ? m.trip_unassigned({ count: unassigned, amount: money(settlement.unassignedHomeMinor) })
      : '',
    transfers.length > 0 ? m.trip_settle_text_thanks() : '',
  ]
    .filter(Boolean)
    .join('\n\n');
}
