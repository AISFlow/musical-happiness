/**
 * The AI assistant: whether the members of a workspace's organization may ask
 * it, its suggestions about a card of a board, a page of a wiki, or a unit of
 * a course, and the organization's settings of it for its administrators.
 *
 * What it is asked about is a card, a page, or a course unit and nothing else:
 * there is no way to name a diary's entry here (`AiTarget`), and the server
 * answers one, by any identifier, as what is not there. A suggestion changes
 * nothing: the reader copies it, or one who may edit puts it at the end of the
 * body.
 */

import { AI } from '$lib/api/contract-bounds.ts';

import type { FsrsCardKind } from './fsrs-types.ts';
import type { WorkspaceInfo } from './workspace-types.ts';

/**
 * Whether the reader may be offered the assistant in a workspace at all: one of
 * an organization's, where they are no guest. A guest is refused it, and the
 * reader's own space never has it; whether this one has it is `available`.
 */
export const offersAssistant = (info: WorkspaceInfo | undefined): boolean =>
  info !== undefined && info.kind !== 'personal' && info.role !== 'guest';

/** What the assistant is asked to write: a text. */
export type AiAction = 'summarize' | 'improve' | 'checklist' | 'quiz';

/** What the assistant is asked to draft: action items, or flashcards (`AiSuggestion.drafts`). */
export type AiDraftAction = 'extract_actions' | 'draft_flashcards';

/** What the assistant is asked about: a card, a wiki page, a course unit, or a journal entry. */
export type AiTarget =
  | { kind: 'card'; boardId: string; cardId: string }
  | { kind: 'page'; wikiId: string; pageId: string }
  | { kind: 'unit'; courseId: string; unitId: string }
  | { kind: 'journal_entry'; journalId: string; entryId: string };

export interface AiAsk {
  target: AiTarget;
  action: AiAction | AiDraftAction;
  /** The reader's own words, at most `AI_MAX_PROMPT_CHARS`. */
  prompt?: string;
  /** The language to answer in, as a tag (`ko`, `en-US`); the document's own without it. */
  language?: string;
  /** Whether extracted text of files currently attached to the block is sent with it (defaults to true). */
  includeAttachments?: boolean;
  /** Conversation ID shared across turns of one assistant conversation. */
  conversationId?: string;
  /**
   * The part of the body the reader picked, a line a block, at most
   * `AI_EXCERPT_MAX_CHARS`: only this is sent of it. The server refuses what
   * the body does not say (400 at `/excerpt`).
   */
  excerpt?: string;
}

/**
 * A new conversation id (the server's `is_ai_conversation_id`: 1–64 of `[A-Za-z0-9_-]`),
 * made with `getRandomValues` alone: a page served over plain HTTP is no secure context
 * and has no `crypto.randomUUID`.
 */
export function newConversationId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

/** The most characters of the reader's own words a request takes. */
export const AI_MAX_PROMPT_CHARS = AI.assistPromptMaxChars;

/** The most characters of a body a request picks out. */
export const AI_EXCERPT_MAX_CHARS = AI.assistExcerptMaxChars;

/** Workspace AI Q&A bounds generated from the server contract. */
export const AI_WORKSPACE_QUESTION_MAX_CHARS = AI.workspaceQuestionMaxChars;
export const AI_WORKSPACE_SCOPE_CONTAINERS_MAX = AI.workspaceScopeContainersMax;

/** Board DB AI property autofill bounds generated from the server contract. */
export const AI_AUTOFILL_MAX_CARDS = AI.autofillMaxCards;
export const AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS = AI.autofillCustomInstructionMaxChars;
/** The most options of a choice the model is offered (`AI.autofillOfferedOptionsMax`). */
export const AI_AUTOFILL_OFFERED_OPTIONS_MAX = AI.autofillOfferedOptionsMax;

/** Container kinds eligible for workspace AI Q&A (`diary` and `trip` are unrepresentable). */
export type WorkspaceAiKind = 'board' | 'wiki' | 'course';

export interface WorkspaceAiAskInput {
  question: string;
  scopeContainerIds?: readonly string[];
  includeKinds?: readonly WorkspaceAiKind[];
  language?: string;
  conversationId?: string;
}

export interface WorkspaceAiCitation {
  index: number;
  blockId: string;
  containerId: string;
  containerKind: WorkspaceAiKind;
  containerTitle: string;
  title: string;
  excerpt: string;
}

/** A paper of the workspace's library an answer was written from, numbered after its documents. */
export interface WorkspaceAiPaper {
  index: number;
  citekey: string;
  title: string;
  ownerId: string;
  libraryId: string;
  itemKey: string;
  excerpt: string;
}

export interface WorkspaceAiAskResult {
  answerMarkdown: string;
  citations: WorkspaceAiCitation[];
  papers: WorkspaceAiPaper[];
  model: string;
  provider: string;
  truncated: boolean;
}

export type BoardAiAutofillPreset = 'summary' | 'keywords' | 'action_items' | 'custom';

export interface BoardAiAutofillInput {
  cardIds: readonly string[];
  propertyId: string;
  preset: BoardAiAutofillPreset;
  customInstruction?: string;
  language?: string;
}

export type BoardAiAutofillStatus = 'updated' | 'skipped' | 'failed';

export interface BoardAiAutofillItem {
  cardId: string;
  status: BoardAiAutofillStatus;
  value: string | string[] | null;
  reason?: string | undefined;
}

export interface BoardAiAutofillResult {
  propertyId: string;
  model: string;
  provider: string;
  items: BoardAiAutofillItem[];
}

/** Something a document says is to be done. */
export interface AiActionItem {
  title: string;
  notes: string | null;
  /** `YYYY-MM-DD`. */
  dueDate: string | null;
}

/** A flashcard of what a document teaches, within the limits of one that is made. */
export interface AiFlashcardDraft {
  kind: FsrsCardKind;
  front: string;
  back: string;
}

/** What a drafting action drafted; no items where the document has nothing of the kind. */
export type AiDrafts =
  | { kind: 'action_items'; items: AiActionItem[] }
  | { kind: 'flashcards'; items: AiFlashcardDraft[] };

/** What the assistant suggested, whole. */
export interface AiSuggestion {
  /** The text; empty where it is `drafts`. */
  result: string;
  drafts?: AiDrafts;
  /** The model that answered. */
  model: string;
  /**
   * The answer stopped at its length limit: what came is a beginning. A
   * rewrite cut short is not put in the body.
   */
  truncated: boolean;
}

export type AiAvailability = 'available' | 'unavailable' | 'failed';

export interface Assistant {
  /**
   * Whether the members of the workspace's organization may ask it: turned on,
   * with a key to use. Never in a user's own space.
   */
  available(workspaceId: string): Promise<boolean>;
  /**
   * Detailed workspace availability: `'unavailable'` when genuinely turned off or
   * disallowed, `'failed'` when a transient error prevented checking so the UI can retry.
   */
  availability?(workspaceId: string): Promise<AiAvailability>;
  /**
   * Asks the assistant: `onText` hears each piece as it comes, and the whole
   * suggestion is what it resolves with. Rejects with a `BackendError`: 400
   * (`errors` at `/blockId` with reason `too_long` when `improve` is asked on a
   * document longer than the assistant's context), 403 `ai_disabled`, 503
   * `ai_not_configured`, `ai_key_unreadable` or `ai_unavailable`, 409
   * `ai_refused` (what was heard is not to be used), 429 `ai_rate_limited`;
   * 404 for what is not there for the reader.
   */
  suggest(
    workspaceId: string,
    ask: AiAsk,
    onText: (text: string) => void,
    signal?: AbortSignal,
  ): Promise<AiSuggestion>;
  /**
   * Answers a natural-language question across readable non-diary containers in
   * `workspaceId` with numbered source citations.
   */
  askWorkspace?(
    workspaceId: string,
    input: WorkspaceAiAskInput,
    signal?: AbortSignal,
  ): Promise<WorkspaceAiAskResult>;
  /**
   * Generates and atomically writes values for one writable `text` or
   * `multiSelect` property across `1..=20` cards on `boardId`.
   */
  autofillBoard?(
    workspaceId: string,
    boardId: string,
    input: BoardAiAutofillInput,
    signal?: AbortSignal,
  ): Promise<BoardAiAutofillResult>;
}

/** Where a backend keeps the assistant; absent on shared links, where nobody is signed in. */
export interface AssistantOfBackend {
  readonly assistant: Assistant | undefined;
}

/** Whose key a request of the organization uses. */
export type AiKeySource = 'org' | 'operator' | 'none';

/** Providers an organization may select for its AI assistant. */
export type AiProvider =
  'anthropic' | 'openai' | 'gemini' | 'openrouter' | 'openai_compatible' | 'opencode';

export const AI_PROVIDERS: readonly AiProvider[] = [
  'anthropic',
  'openai',
  'gemini',
  'openrouter',
  'openai_compatible',
  'opencode',
];

/** OpenCode billing plan endpoints. */
export type OpencodePlan = 'pay_as_you_go' | 'go';

export const OPENCODE_PLANS: readonly OpencodePlan[] = ['pay_as_you_go', 'go'];

/** Written OpenCode approval recorded by the operator for a shared organization. */
export interface OpencodeApprovalRecord {
  reference: string;
  approvedOn: string;
  expiresOn?: string;
  recordedBy?: string;
  recordedAt: number;
  active: boolean;
}

/** Operator view of an organization's OpenCode written approval state. */
export interface OperatorOpencodeApproval {
  orgId: string;
  name: string;
  isInstanceOrg: boolean;
  allowed: boolean;
  approval?: OpencodeApprovalRecord;
}

/** Request payload to record or update an organization's written OpenCode approval. */
export interface OperatorOpencodeApprovalRequest {
  reference: string;
  approvedOn: string;
  expiresOn?: string;
  reason: string;
}

/** The organization's settings of the assistant, as its administrators read them. */
export interface OrgAiSettings {
  enabled: boolean;
  provider: AiProvider;
  /** Base URL when `provider` is `openai_compatible`. */
  baseUrl?: string;
  /** Plan when `provider` is `opencode`. */
  opencodePlan?: OpencodePlan;
  /** Whether the server allows this organization to choose OpenCode. */
  opencodeAllowed: boolean;
  /** Written approval summary when applicable. */
  opencodeApproval?: OpencodeApprovalRecord;
  /** Empty: the server's default (`defaultModel`, Anthropic only). */
  model: string;
  defaultModel: string;
  hasOrgApiKey: boolean;
  /** The last characters of the organization's key (`…abcd`); empty without one. */
  keyHint: string;
  operatorKeyAvailable: boolean;
  operatorProvider: AiProvider;
  effectiveSource: AiKeySource;
  updatedAt: number;
}

/** A change of the settings: `apiKey` stores a new key, `clearApiKey` removes the stored one. */
export interface OrgAiChange {
  enabled: boolean;
  provider: AiProvider;
  baseUrl?: string;
  opencodePlan?: OpencodePlan;
  model: string;
  apiKey?: string;
  clearApiKey?: boolean;
}

/** Parameters tried before saving (or empty to try the currently effective configuration). */
export interface OrgAiTestInput {
  provider?: AiProvider;
  baseUrl?: string;
  opencodePlan?: OpencodePlan;
  apiKey?: string;
  model?: string;
}

export type AiTestOutcome =
  | 'ok'
  | 'key_rejected'
  | 'model_not_found'
  | 'model_not_allowed'
  | 'rate_limited'
  | 'unreachable'
  | 'no_key';

export interface OrgAiTest {
  outcome: AiTestOutcome;
  source: AiKeySource;
  model: string;
}

/** The assistant of an organization, for its administrators (404 for anybody else). */
export interface OrgAi {
  settings(orgId: string): Promise<OrgAiSettings>;
  /** 409 `secret_key_required` for a key on a server that cannot seal it. */
  save(orgId: string, change: OrgAiChange): Promise<OrgAiSettings>;
  /** Tries the given settings (or, omitted, the configuration requests would use now). */
  test(orgId: string, input?: OrgAiTestInput): Promise<OrgAiTest>;
}
