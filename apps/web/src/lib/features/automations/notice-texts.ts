/** What a finding about a board's rules (rule-conflicts.ts) is called, and says in words. */
import { m } from '$lib/i18n/paraglide/messages.js';

import type { RuleNotice, Undoing } from './rule-conflicts.ts';

export const NOTICE_NAMES: Record<RuleNotice['kind'], () => string> = {
  contradiction: m.automations_notice_contradiction,
  overlap: m.automations_notice_overlap,
  cycle: m.automations_notice_cycle,
  chain: m.automations_notice_chain,
};

const UNDOING_TEXTS: Record<Undoing, (said: { name: string; property: string }) => string> = {
  cleared: m.automations_notice_cleared_text,
  twice: m.automations_notice_twice_text,
  taken: m.automations_notice_taken_text,
};

/** How a finding names what it is about. */
interface NoticeNames {
  rule: (ruleId: string) => string;
  property: (propertyId: string) => string;
}

export function noticeText(notice: RuleNotice, names: NoticeNames): string {
  const properties = notice.propertyIds.map(names.property).join(', ');
  if (notice.kind === 'contradiction') {
    const said = { name: names.rule(notice.ruleIds[0]), property: properties };
    return UNDOING_TEXTS[notice.how](said);
  }
  const [first, second] = [names.rule(notice.ruleIds[0]), names.rule(notice.ruleIds[1])];
  switch (notice.kind) {
    case 'overlap':
      return notice.ordered
        ? m.automations_notice_overlap_text({ first, second, properties })
        : m.automations_notice_zones_text({ first, second, properties });
    case 'cycle':
      return m.automations_notice_cycle_text({ first, second, properties });
    case 'chain':
      return m.automations_notice_chain_text({ first, second, property: properties });
  }
}
