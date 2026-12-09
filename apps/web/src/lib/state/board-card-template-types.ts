/**
 * Database card templates (`board_card_templates`) and scheduled recurring
 * auto-creation types at the backend boundary (`backend.ts`).
 */
import type { TemplateRecurrence, TemplateRecurrenceKind } from '../logic/card-template-pattern.ts';
import type { PropertyValue } from '../logic/wire.ts';
import type { CardSummary } from './backend-model.ts';

export type { TemplateRecurrence, TemplateRecurrenceKind };

export interface BoardCardTemplate {
  id: string;
  workspaceId: string;
  boardId: string;
  name: string;
  icon: string;
  titlePattern: string;
  defaultProperties: Record<string, PropertyValue>;
  bodyMarkdown: string;
  isDefault: boolean;
  recurrence?: TemplateRecurrence;
  nextRunAt?: number;
  /** The last due run, if it made no card; saving the template clears it. */
  skipped?: TemplateSkip;
  createdBy: string;
  createdAt: number;
  updatedAt: number;
}

/** A due run of a recurring template that made no card: when, and why. */
export interface TemplateSkip {
  at: number;
  reason: string;
}

export interface NewBoardCardTemplate {
  name: string;
  icon?: string;
  titlePattern?: string;
  defaultProperties?: Record<string, PropertyValue>;
  bodyMarkdown?: string;
  isDefault?: boolean;
  recurrence?: TemplateRecurrence;
}

export interface BoardCardTemplatePatch {
  name?: string;
  icon?: string;
  titlePattern?: string;
  defaultProperties?: Record<string, PropertyValue>;
  bodyMarkdown?: string;
  isDefault?: boolean;
  /** `null` clears recurrence; `undefined` leaves it unchanged. */
  recurrence?: TemplateRecurrence | null;
}

export interface InstantiateCardTemplateRequest {
  title?: string;
  parentId?: string;
  properties?: Record<string, PropertyValue>;
  timeZone?: string;
}

export interface BoardCardTemplates {
  list(workspaceId: string, boardId: string): Promise<BoardCardTemplate[]>;
  create(
    workspaceId: string,
    boardId: string,
    draft: NewBoardCardTemplate,
  ): Promise<BoardCardTemplate>;
  update(
    workspaceId: string,
    boardId: string,
    templateId: string,
    patch: BoardCardTemplatePatch,
  ): Promise<BoardCardTemplate>;
  remove(workspaceId: string, boardId: string, templateId: string): Promise<void>;
  instantiate(
    workspaceId: string,
    boardId: string,
    templateId: string,
    request?: InstantiateCardTemplateRequest,
  ): Promise<CardSummary>;
}

export interface BoardCardTemplatesOfBackend {
  /** Loaded on demand (`api/board-card-templates.ts` or `state/memory/board-card-templates.ts`). */
  readonly boardCardTemplates?: () => Promise<BoardCardTemplates>;
}
