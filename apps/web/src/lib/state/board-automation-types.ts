/**
 * The automations of a board: rules its admins set ("when … if … then …"),
 * which the server runs in the write of a card that fires them, as the rule's
 * own doing (`BoardAutomations`, through the backend's `boardAutomations`).
 * The shapes are the contract's (`Automation`, `AutomationRun`, `AutomationDryRun`).
 */

/** Where a made card came from, for a rule that fires on new cards. */
export type CreatedFrom = 'anywhere' | 'form';

/** What happened to a card that fires a rule. */
export type AutomationTrigger =
  | { type: 'cardCreated'; from?: CreatedFrom }
  | { type: 'propertyChanged'; propertyId: string; to?: string | null }
  | { type: 'assigned'; propertyId?: string | null }
  | { type: 'unassigned'; propertyId?: string | null }
  | { type: 'dueReached' }
  | { type: 'commentAdded' };

/** What a card must be for a rule to act on it; a rule's conditions all hold. */
export type AutomationCondition =
  | { type: 'propertyEquals'; propertyId: string; value: string }
  | { type: 'propertyEmpty'; propertyId: string }
  | { type: 'propertyNotEmpty'; propertyId: string }
  | { type: 'assigneeIncludes'; propertyId?: string | null; userId: string }
  | { type: 'isTopLevel' }
  | { type: 'isChild' };

/** A value a rule sets: text, an option, now, or the day `days` after today. */
export type AutomationValue =
  | { kind: 'text'; text: string }
  | { kind: 'option'; optionId: string }
  | { kind: 'now' }
  | { kind: 'today'; days?: number };

/** What a rule does to the card, in its order. */
export type AutomationAction =
  | { type: 'setProperty'; propertyId: string; value: AutomationValue }
  | { type: 'clearProperty'; propertyId: string }
  | { type: 'addAssignee'; propertyId: string; userId: string }
  | { type: 'removeAssignee'; propertyId: string; userId: string }
  | { type: 'addComment'; text: string }
  | { type: 'notifyUsers'; userIds?: string[]; assignees?: boolean }
  | { type: 'moveToColumn'; propertyId: string; optionId: string };

/** What a board's admins set of a rule. */
export interface AutomationSettings {
  name: string;
  enabled: boolean;
  trigger: AutomationTrigger;
  conditions: AutomationCondition[];
  actions: AutomationAction[];
  /** The time zone of `today` and of a deadline of a day: an IANA name, or `auto` (UTC). */
  timeZone: string;
}

/** Why a rule that is on does not run, until an admin saves it or turns it on again. */
export type AutomationPause = 'ownerLostAccess' | 'staleSettings';

/** A rule as its board's admins read it. */
export interface Automation extends AutomationSettings {
  id: string;
  boardId: string;
  /** The admin whose rights it runs with: whoever last saved it or turned it on. */
  ownerId: string;
  createdBy: string;
  createdAt: number;
  updatedAt: number;
  paused?: AutomationPause | null;
}

/** One thing a rule did to a card, or would do. */
export type AutomationEffect =
  | { type: 'set'; propertyId: string; before: unknown; after: unknown }
  | { type: 'commented'; text: string }
  | { type: 'notified'; userIds: string[] };

/** Why a run of a rule did nothing: one of a closed set, which the reader's language names. */
export type AutomationRunReason =
  | 'ownerLostAccess'
  | 'staleSettings'
  | 'actionCap'
  | 'completesRepeating'
  | 'cardRefused'
  | 'writeFailed';

/** One run of a rule, as its log keeps it. */
export interface AutomationRun {
  id: string;
  automationId: string;
  cardId: string;
  outcome: 'applied' | 'skipped' | 'paused';
  /** Why it was skipped or paused; none where it applied. */
  reason?: AutomationRunReason | null;
  effects: AutomationEffect[];
  createdAt: number;
}

/** Whether a rule would run on a card, in a dry run. */
export type DryRunVerdict =
  | 'fires'
  | 'disabled'
  | 'paused'
  | 'notTriggered'
  | 'conditionsUnmet'
  | 'actionCap'
  | 'completesRepeating'
  | 'cardRefused';

/** What a dry run answers of one rule. */
export interface DryRunRule {
  automationId: string;
  name: string;
  verdict: DryRunVerdict;
  effects: AutomationEffect[];
}

/** A change of a rule: what it names replaces what the rule had. */
export type AutomationPatch = Partial<AutomationSettings>;

/** The rules of the boards the reader is an admin of. */
export interface BoardAutomations {
  /** The rules of a board, in the order they run. */
  list(workspaceId: string, boardId: string): Promise<Automation[]>;
  create(workspaceId: string, boardId: string, settings: AutomationSettings): Promise<Automation>;
  update(
    workspaceId: string,
    boardId: string,
    automationId: string,
    patch: AutomationPatch,
  ): Promise<Automation>;
  /** Turns a rule on (its owner becomes the reader) or off. */
  setEnabled(
    workspaceId: string,
    boardId: string,
    automationId: string,
    enabled: boolean,
  ): Promise<Automation>;
  remove(workspaceId: string, boardId: string, automationId: string): Promise<void>;
  /** The newest runs of a rule, the newest first. */
  runs(workspaceId: string, boardId: string, automationId: string): Promise<AutomationRun[]>;
  /**
   * Which rules a write of the card would fire and what they would do; `properties`, the
   * values the write would set, or none to ask each rule as if what fires it happened.
   * Nothing is written.
   */
  dryRun(
    workspaceId: string,
    boardId: string,
    cardId: string,
    properties?: Record<string, unknown>,
  ): Promise<DryRunRule[]>;
}

/** The automations' calls, which the server's backend fetches as their own chunk the first time. */
export interface BoardAutomationsOfBackend {
  readonly boardAutomations?: () => Promise<BoardAutomations>;
}
