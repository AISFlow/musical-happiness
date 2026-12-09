/** The words of the goals screen that a value chooses: a status, a key result's source. */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CheckinStatus, GoalStatus, KeyResultSource } from '$lib/state/goal-types.ts';

export function statusLabel(status: GoalStatus | CheckinStatus): string {
  switch (status) {
    case 'on_track':
      return m.goals_status_on_track();
    case 'at_risk':
      return m.goals_status_at_risk();
    case 'off_track':
      return m.goals_status_off_track();
    case 'achieved':
      return m.goals_status_achieved();
    case 'dropped':
      return m.goals_status_dropped();
  }
}

export function sourceLabel(source: KeyResultSource): string {
  switch (source) {
    case 'manual':
      return m.goals_kr_source_manual();
    case 'board_cards_done':
      return m.goals_kr_source_board_done();
    case 'board_cards_percent':
      return m.goals_kr_source_board_percent();
    case 'time_hours':
      return m.goals_kr_source_hours();
  }
}
