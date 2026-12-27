/**
 * Reactive Q&A session state of one workspace for `WorkspaceAiDialog.svelte`.
 * Encapsulates abortable ask requests, scope/kind toggles, citation focus, the wikis an
 * answer may be saved in, and clipboard copy with sequence guards; `dispose` stops its request and drops what
 * comes back, once another workspace's session replaces it.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { Container } from '$lib/logic/wire.ts';
import {
  AI_WORKSPACE_QUESTION_MAX_CHARS,
  AI_WORKSPACE_SCOPE_CONTAINERS_MAX,
  type Assistant,
  type WorkspaceAiAskResult,
  type WorkspaceAiKind,
  newConversationId,
} from '$lib/state/assistant.ts';
import type { WikiPage } from '$lib/state/wiki-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { assistProblem } from './ai-problem.ts';
import { sourcesOf } from './briefing-page.ts';
import { editableContainers } from './editable-containers.ts';

export class WorkspaceQaSession {
  question = $state('');
  selectedKinds = $state<WorkspaceAiKind[]>([]);
  selectedContainerIds = $state<string[]>([]);
  asking = $state.raw<AbortController>();
  result = $state.raw<WorkspaceAiAskResult>();
  readonly sources = $derived(sourcesOf(this.result ?? { citations: [], papers: [] }));
  /** What the answer shown was asked: the field may say something else by now. */
  asked = $state('');
  /** The wikis the reader may save an answer in, looked for once there is one to save. */
  wikis = $state.raw<readonly Container[]>();
  wikisFailed = $state(false);
  /** Whether the answer is being saved as a page: its form stands in the answer's place. */
  saving = $state(false);
  /** The page made of the answer, once there is one, though its body may not be in it. */
  page = $state.raw<WikiPage>();
  problem = $state('');
  notice = $state('');
  activeCitation = $state<number | undefined>(undefined);
  expandedSources = $state<Record<number, boolean>>({});
  readonly #workspaceId: string | undefined;
  #conversationId = newConversationId();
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
    this.#conversationId = newConversationId();
    this.question = '';
    this.result = undefined;
    this.saving = false;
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
    this.saving = false;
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
      this.asked = trimmed;
      this.page = undefined;
    } catch (error) {
      if (control.signal.aborted || this.#disposed || seq !== this.#askSeq) return;
      this.problem = assistProblem(error);
    } finally {
      if (this.asking === control) this.asking = undefined;
    }
  }

  /** Looks for the wikis an answer may be saved in, once. */
  async findWikis(workspace: Workspace): Promise<void> {
    if (!this.result || this.sources.size === 0 || this.wikis) return;
    if (!workspace.backend.wiki) return;
    this.wikisFailed = false;
    try {
      const found = await editableContainers(workspace, 'wiki');
      if (!this.#disposed) this.wikis = found;
    } catch {
      // The button is shown all the same, and looks again.
      if (!this.#disposed) this.wikisFailed = true;
    }
  }

  /** Opens the form that saves the answer as a page. */
  async save(workspace: Workspace): Promise<void> {
    this.notice = '';
    await this.findWikis(workspace);
    if (this.wikis?.length) this.saving = true;
    else this.notice = this.wikisFailed ? m.ai_page_wikis_failed() : m.ai_page_no_wiki();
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
