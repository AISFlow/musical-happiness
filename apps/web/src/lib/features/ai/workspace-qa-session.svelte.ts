/**
 * Reactive Q&A session state of one workspace for `WorkspaceAiDialog.svelte`.
 * Encapsulates abortable ask requests, scope/kind toggles, citation focus, and
 * clipboard copy with sequence guards; `dispose` stops its request and drops what
 * comes back, once another workspace's session replaces it.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { createId } from '$lib/logic/wire-blocks.ts';
import {
  AI_WORKSPACE_QUESTION_MAX_CHARS,
  AI_WORKSPACE_SCOPE_CONTAINERS_MAX,
  type Assistant,
  type WorkspaceAiAskResult,
  type WorkspaceAiKind,
} from '$lib/state/assistant.ts';

import { assistProblem } from './ai-problem.ts';

export class WorkspaceQaSession {
  question = $state('');
  selectedKinds = $state<WorkspaceAiKind[]>([]);
  selectedContainerIds = $state<string[]>([]);
  asking = $state.raw<AbortController>();
  result = $state.raw<WorkspaceAiAskResult>();
  problem = $state('');
  notice = $state('');
  activeCitation = $state<number | undefined>(undefined);
  expandedSources = $state<Record<number, boolean>>({});
  readonly #workspaceId: string | undefined;
  /** From `getRandomValues` alone: plain HTTP has no `crypto.randomUUID`. */
  #conversationId = createId('none');
  #askSeq = 0;
  #disposed = false;

  constructor(workspaceId: string | undefined, seed: string) {
    this.#workspaceId = workspaceId;
    this.question = seed.trim().slice(0, AI_WORKSPACE_QUESTION_MAX_CHARS);
  }

  stop(): void {
    this.asking?.abort();
    this.asking = undefined;
  }

  dispose(): void {
    this.#disposed = true;
    this.stop();
  }

  /**
   * Picks or unpicks a kind. A picked container of a kind no longer asked about is let
   * go: the server reads what is both in the scope and of the kinds, which it is not.
   */
  toggleKind(kind: WorkspaceAiKind, kindOf: (containerId: string) => string | undefined): void {
    const kinds = this.selectedKinds.includes(kind)
      ? this.selectedKinds.filter((item) => item !== kind)
      : [...this.selectedKinds, kind];
    this.selectedKinds = kinds;
    if (kinds.length === 0) return;
    this.selectedContainerIds = this.selectedContainerIds.filter((id) => {
      const of = kindOf(id);
      return of !== undefined && kinds.some((item) => item === of);
    });
  }

  toggleContainer(id: string): void {
    if (this.selectedContainerIds.includes(id)) {
      this.selectedContainerIds = this.selectedContainerIds.filter((item) => item !== id);
      return;
    }
    if (this.selectedContainerIds.length >= AI_WORKSPACE_SCOPE_CONTAINERS_MAX) {
      this.notice = m.ai_qa_scope_limit({ max: AI_WORKSPACE_SCOPE_CONTAINERS_MAX });
      return;
    }
    this.notice = '';
    this.selectedContainerIds = [...this.selectedContainerIds, id];
  }

  clearScope(): void {
    this.selectedContainerIds = [];
    this.notice = '';
  }

  clear(): void {
    this.stop();
    this.#conversationId = createId('none');
    this.question = '';
    this.result = undefined;
    this.problem = '';
    this.notice = '';
    this.activeCitation = undefined;
    this.expandedSources = {};
  }

  toggleSource(index: number): void {
    this.expandedSources = { ...this.expandedSources, [index]: !this.expandedSources[index] };
  }

  selectCitation(index: number): void {
    this.activeCitation = index;
    this.expandedSources = { ...this.expandedSources, [index]: true };
  }

  async submit(assistant: Assistant | undefined, language: string): Promise<void> {
    const workspaceId = this.#workspaceId;
    const trimmed = this.question.trim();
    // An ask under way is not asked again: each would take another turn of the hour.
    if (this.asking || !trimmed || !workspaceId || !assistant?.askWorkspace) return;
    const seq = ++this.#askSeq;
    const control = new AbortController();
    this.asking = control;
    this.problem = '';
    this.notice = '';
    this.activeCitation = undefined;
    this.expandedSources = {};
    try {
      const answered = await assistant.askWorkspace(
        workspaceId,
        {
          question: trimmed,
          ...(this.selectedContainerIds.length > 0
            ? { scopeContainerIds: this.selectedContainerIds }
            : {}),
          ...(this.selectedKinds.length > 0 ? { includeKinds: this.selectedKinds } : {}),
          language,
          conversationId: this.#conversationId,
        },
        control.signal,
      );
      if (this.#disposed || seq !== this.#askSeq || this.asking !== control) return;
      this.result = answered;
    } catch (error) {
      if (control.signal.aborted || this.#disposed || seq !== this.#askSeq) return;
      this.problem = assistProblem(error);
    } finally {
      if (this.asking === control) this.asking = undefined;
    }
  }

  async copyAnswer(): Promise<void> {
    if (!this.result) return;
    const seq = this.#askSeq;
    try {
      await navigator.clipboard.writeText(this.result.answerMarkdown);
      if (!this.#disposed && seq === this.#askSeq) this.notice = m.ai_assist_copied();
    } catch {
      // Said beside the answer, which stays: `problem` takes the answer's place.
      if (!this.#disposed && seq === this.#askSeq) this.notice = m.ai_qa_copy_failed();
    }
  }
}
