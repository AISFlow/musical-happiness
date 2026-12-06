/**
 * What each kind of a rule's parts, of a run's end and why, and of a dry run's
 * verdict is called, named one by one so that the build keeps only these messages.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type {
  AutomationAction,
  AutomationCondition,
  AutomationRun,
  AutomationRunReason,
  AutomationTrigger,
  DryRunVerdict,
} from '$lib/state/board-automation-types.ts';

export const TRIGGER_NAMES: Record<AutomationTrigger['type'], () => string> = {
  cardCreated: m.automation_trigger_cardCreated,
  propertyChanged: m.automation_trigger_propertyChanged,
  assigned: m.automation_trigger_assigned,
  unassigned: m.automation_trigger_unassigned,
  dueReached: m.automation_trigger_dueReached,
  commentAdded: m.automation_trigger_commentAdded,
};

export const CONDITION_NAMES: Record<AutomationCondition['type'], () => string> = {
  propertyEquals: m.automation_condition_propertyEquals,
  propertyEmpty: m.automation_condition_propertyEmpty,
  propertyNotEmpty: m.automation_condition_propertyNotEmpty,
  assigneeIncludes: m.automation_condition_assigneeIncludes,
  isTopLevel: m.automation_condition_isTopLevel,
  isChild: m.automation_condition_isChild,
};

/** In the order the builder offers them. */
export const ACTION_NAMES: Record<AutomationAction['type'], () => string> = {
  moveToColumn: m.automation_action_moveToColumn,
  setProperty: m.automation_action_setProperty,
  clearProperty: m.automation_action_clearProperty,
  addAssignee: m.automation_action_addAssignee,
  removeAssignee: m.automation_action_removeAssignee,
  addComment: m.automation_action_addComment,
  notifyUsers: m.automation_action_notifyUsers,
};

export const OUTCOME_NAMES: Record<AutomationRun['outcome'], () => string> = {
  applied: m.automation_outcome_applied,
  skipped: m.automation_outcome_skipped,
  paused: m.automation_outcome_paused,
};

export const VERDICT_NAMES: Record<DryRunVerdict, () => string> = {
  fires: m.automation_verdict_fires,
  disabled: m.automation_verdict_disabled,
  paused: m.automation_verdict_paused,
  notTriggered: m.automation_verdict_notTriggered,
  conditionsUnmet: m.automation_verdict_conditionsUnmet,
  actionCap: m.automation_verdict_actionCap,
  completesRepeating: m.automation_verdict_completesRepeating,
  cardRefused: m.automation_verdict_cardRefused,
};

export const REASON_NAMES: Record<AutomationRunReason, () => string> = {
  ownerLostAccess: m.automation_reason_ownerLostAccess,
  staleSettings: m.automation_reason_staleSettings,
  actionCap: m.automation_reason_actionCap,
  completesRepeating: m.automation_reason_completesRepeating,
  cardRefused: m.automation_reason_cardRefused,
  writeFailed: m.automation_reason_writeFailed,
};
