<!--
  Strictly lazy Workspace-Wide Cited AI Q&A dialog (opened via ⌘J / Ctrl+J, TopBar
  trigger, or Cmd+K palette). Asks across readable non-diary boards, wikis, and courses
  and renders grounded Markdown with clickable citations and expandable source cards with
  1-click navigation. An answer is saved as a wiki page by who may edit one.
-->
<script lang="ts">
  import CopyIcon from '@lucide/svelte/icons/copy';
  import FilePlusIcon from '@lucide/svelte/icons/file-plus';
  import SparklesIcon from '@lucide/svelte/icons/sparkles';
  import SquareIcon from '@lucide/svelte/icons/square';
  import XIcon from '@lucide/svelte/icons/x';
  import { tick } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { page } from '$lib/layout/room.svelte.ts';
  import { AI_WORKSPACE_QUESTION_MAX_CHARS, type WorkspaceAiKind } from '$lib/state/assistant.ts';
  import type { WikiPage } from '$lib/state/wiki-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import { AiAvailabilityHolder } from './ai-availability.svelte.ts';
  import type { AnswerSource } from './briefing-page.ts';
  import SaveBriefing from './SaveBriefing.svelte';
  import { WorkspaceQaSession } from './workspace-qa-session.svelte.ts';
  import WorkspaceAiAnswerView from './WorkspaceAiAnswerView.svelte';
  import WorkspaceAiSources from './WorkspaceAiSources.svelte';

  interface Props {
    open: boolean;
    workspace: Workspace;
    initialQuestion?: string | undefined;
    hrefOf: (source: AnswerSource) => string;
    onJump: (source: AnswerSource) => void;
    /** Goes to the page an answer was saved as. */
    onSaved: (page: WikiPage) => void;
    returnTo: () => HTMLElement | undefined;
  }

  let {
    open = $bindable(),
    workspace,
    initialQuestion = '',
    hrefOf,
    onJump,
    onSaved,
    returnTo,
  }: Props = $props();

  const uid = $props.id();
  const compact = $derived(page.stage === 'compact');
  const workspaceId = $derived(workspace.info?.id);
  const assistant = $derived(workspace.backend.assistant);

  const KINDS: readonly { kind: WorkspaceAiKind; label: () => string }[] = [
    { kind: 'board', label: m.ai_qa_kind_board },
    { kind: 'wiki', label: m.ai_qa_kind_wiki },
    { kind: 'course', label: m.ai_qa_kind_course },
  ];

  const availability = $derived(new AiAvailabilityHolder(assistant, workspaceId, open));
  /** A session per workspace: another workspace, or another opening question, is a new one. */
  const session = $derived(new WorkspaceQaSession(workspaceId, initialQuestion));

  // Each instance is let go once another replaces it, and when the dialog goes: the
  // request of a session for another workspace is stopped, not left to spend a turn.
  $effect(() => {
    const current = availability;
    return () => {
      current.dispose();
    };
  });
  $effect(() => {
    const current = session;
    return () => {
      current.dispose();
    };
  });

  /**
   * Non-diary, non-trip, non-template containers available for scoping, of the kinds
   * asked about (all of them while none is picked).
   */
  const scopeContainers = $derived(
    workspace.containers.filter(
      (container) =>
        !container.isTemplate &&
        (container.kind === 'board' || container.kind === 'wiki' || container.kind === 'course') &&
        (session.selectedKinds.length === 0 || session.selectedKinds.includes(container.kind)),
    ),
  );

  function containerLabel(container: { title: string; kind: string }): string {
    const trimmed = container.title.trim();
    if (trimmed) return trimmed;
    if (container.kind === 'wiki') return m.ai_qa_kind_wiki();
    if (container.kind === 'course') return m.ai_qa_kind_course();
    return m.ai_qa_kind_board();
  }

  let field = $state<HTMLTextAreaElement | null>(null);
  let went = false;

  closeOnBack(
    () => open,
    () => {
      session.stop();
      open = false;
    },
  );

  export function focusField(): void {
    field?.focus();
    field?.select();
  }

  function submit(): void {
    void session.submit(assistant, workspace.locale);
  }

  function handleFieldKeydown(event: KeyboardEvent): void {
    if (isComposing(event)) return;
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      // A held Enter asks once.
      if (!event.repeat) submit();
    }
  }

  function kindOf(containerId: string): string | undefined {
    return workspace.containers.find((container) => container.id === containerId)?.kind;
  }

  async function focusCitation(index: number): Promise<void> {
    session.selectCitation(index);
    await tick();
    const el = document.getElementById(`${uid}-source-${index}`);
    if (el && typeof el.scrollIntoView === 'function') {
      el.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
    }
  }

  /** Closes for a place the reader goes to: the focus goes there with them. */
  function leave(): void {
    went = true;
    session.stop();
    open = false;
  }
</script>

<Dialog.Root
  bind:open={
    () => open,
    (next: boolean) => {
      if (!next) session.stop();
      open = next;
    }
  }
>
  <Dialog.Content
    data-testid="workspace-ai-dialog"
    data-workspace-ai-dialog
    data-compact={compact}
    showCloseButton={false}
    class={[
      'flex flex-col gap-3 p-4',
      compact
        ? 'inset-0 h-[calc(100dvh-var(--keyboard))] max-w-none translate-x-0 translate-y-0 rounded-none pt-[calc(var(--safe-top)+0.75rem)] pr-[calc(var(--safe-right)+0.75rem)] pb-(--safe-bottom) pl-[calc(var(--safe-left)+0.75rem)] ring-0 sm:max-w-none'
        : 'top-[12dvh] max-h-[76dvh] translate-y-0 sm:max-w-2xl',
    ]}
    onOpenAutoFocus={(event: Event) => {
      event.preventDefault();
      went = false;
      field?.focus();
    }}
    onCloseAutoFocus={(event: Event) => {
      event.preventDefault();
      if (!went) returnTo()?.focus();
    }}
  >
    <div class="flex items-start justify-between gap-2">
      <div class="min-w-0">
        <Dialog.Title class="flex items-center gap-1.5 text-base font-semibold">
          <SparklesIcon class="size-4 shrink-0 text-primary" aria-hidden="true" />
          <span>{m.ai_qa_title()}</span>
        </Dialog.Title>
        <Dialog.Description class="mt-0.5 text-xs text-muted-foreground">
          {m.ai_qa_description()}
        </Dialog.Description>
      </div>
      <Dialog.Close>
        {#snippet child({ props })}
          <Button variant="ghost" size="icon" class="shrink-0 roomy:size-touch" {...props}>
            <XIcon aria-hidden="true" />
            <span class="sr-only">{m.ui_close()}</span>
          </Button>
        {/snippet}
      </Dialog.Close>
    </div>

    {#if availability.state === 'checking'}
      <p class="py-6 text-center text-sm text-muted-foreground" role="status">
        {m.app_loading()}
      </p>
    {:else if availability.state === 'unavailable'}
      <div
        class="rounded-lg border bg-muted/40 p-4 text-sm"
        data-testid="workspace-ai-unconfigured"
      >
        <p class="font-medium">{m.ai_qa_unconfigured_title()}</p>
        <p class="mt-1 text-xs leading-relaxed text-muted-foreground">
          {m.ai_qa_unconfigured_body()}
        </p>
      </div>
    {:else}
      <form
        class="flex flex-col gap-2"
        onsubmit={(event) => {
          event.preventDefault();
          submit();
        }}
      >
        <Textarea
          bind:ref={field}
          bind:value={session.question}
          rows={2}
          maxlength={AI_WORKSPACE_QUESTION_MAX_CHARS}
          readonly={session.asking !== undefined}
          aria-busy={session.asking !== undefined}
          placeholder={m.ai_qa_placeholder()}
          aria-label={m.ai_qa_title()}
          class="min-h-14 resize-none text-sm"
          data-testid="workspace-ai-input"
          onkeydown={handleFieldKeydown}
        />

        <div class="flex flex-wrap items-center justify-between gap-2">
          <div
            class="flex flex-wrap items-center gap-1"
            role="group"
            aria-label={m.ai_qa_kinds_label()}
            data-testid="workspace-ai-kinds"
          >
            {#each KINDS as item (item.kind)}
              {@const active = session.selectedKinds.includes(item.kind)}
              <button
                type="button"
                aria-pressed={active}
                data-kind={item.kind}
                class={[
                  'rounded-full border px-2.5 py-0.5 text-xs transition-colors roomy:min-h-touch',
                  active
                    ? 'border-primary bg-primary text-primary-foreground'
                    : 'border-border text-muted-foreground hover:bg-muted',
                ]}
                onclick={() => {
                  session.toggleKind(item.kind, kindOf);
                }}
              >
                {item.label()}
              </button>
            {/each}
          </div>

          <div class="flex items-center gap-1.5">
            {#if session.result !== undefined || session.question !== ''}
              <Button
                type="button"
                variant="ghost"
                size="sm"
                class="roomy:min-h-touch"
                disabled={session.asking !== undefined}
                onclick={() => {
                  session.clear();
                  field?.focus();
                }}
              >
                {m.ai_qa_clear()}
              </Button>
            {/if}
            {#if session.asking}
              <Button
                type="button"
                variant="outline"
                size="sm"
                class="roomy:min-h-touch"
                data-testid="workspace-ai-stop"
                onclick={() => {
                  session.stop();
                }}
              >
                <SquareIcon class="size-3 fill-current" aria-hidden="true" />
                {m.ai_assist_stop()}
              </Button>
            {:else}
              <Button
                type="submit"
                size="sm"
                class="roomy:min-h-touch"
                disabled={!session.question.trim()}
                data-testid="workspace-ai-submit"
              >
                <SparklesIcon class="size-3.5" aria-hidden="true" />
                {m.ai_qa_submit()}
              </Button>
            {/if}
          </div>
        </div>

        <!-- "All" stays when no container is of the kinds asked about: the way back. -->
        <div
          class="flex max-h-28 flex-wrap items-center gap-1 overflow-y-auto"
          role="group"
          aria-label={m.ai_qa_scope_label()}
          data-testid="workspace-ai-scope"
        >
          <button
            type="button"
            aria-pressed={session.selectedContainerIds.length === 0}
            data-scope="all"
            class={[
              'rounded-full border px-2.5 py-0.5 text-xs transition-colors roomy:min-h-touch',
              session.selectedContainerIds.length === 0
                ? 'border-primary bg-primary text-primary-foreground'
                : 'border-border text-muted-foreground hover:bg-muted',
            ]}
            onclick={() => {
              session.clearScope();
            }}
          >
            {m.ai_qa_scope_all()}
          </button>
          {#each scopeContainers as container (container.id)}
            {@const picked = session.selectedContainerIds.includes(container.id)}
            <button
              type="button"
              aria-pressed={picked}
              data-scope-id={container.id}
              class={[
                'max-w-44 truncate rounded-full border px-2.5 py-0.5 text-xs transition-colors roomy:min-h-touch',
                picked
                  ? 'border-primary bg-primary text-primary-foreground'
                  : 'border-border text-muted-foreground hover:bg-muted',
              ]}
              onclick={() => {
                session.toggleContainer(container.id);
              }}
            >
              {containerLabel(container)}
            </button>
          {/each}
        </div>
      </form>

      <div class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto overscroll-contain pr-0.5">
        {#if session.asking}
          <div
            class="rounded-lg border bg-muted/40 p-3 text-sm text-muted-foreground"
            role="status"
            aria-busy="true"
            data-testid="workspace-ai-loading"
          >
            {m.ai_qa_asking()}
          </div>
        {:else if session.problem}
          <p
            class="rounded-lg border border-destructive/30 bg-destructive/5 p-3 text-sm text-destructive"
            role="alert"
            data-testid="workspace-ai-problem"
          >
            {session.problem}
          </p>
        {:else if session.result && session.sources.size === 0}
          <p class="px-1 py-4 text-sm text-muted-foreground" data-testid="workspace-ai-no-match">
            {m.ai_qa_no_match()}
          </p>
        {:else if session.result && session.saving}
          {#key session.result}
            <SaveBriefing
              {workspace}
              answer={session.result}
              question={session.asked}
              wikis={session.wikis}
              onCancel={() => {
                session.saving = false;
              }}
              onSaved={(saved: WikiPage) => {
                leave();
                onSaved(saved);
              }}
            />
          {/key}
        {:else if session.result}
          <div class="flex flex-col gap-3 rounded-lg border bg-muted/30 p-3">
            <WorkspaceAiAnswerView
              markdown={session.result.answerMarkdown}
              sources={session.sources}
              activeCitation={session.activeCitation}
              onCite={(index: number) => void focusCitation(index)}
            />
            <div class="flex flex-wrap items-center justify-between gap-2 border-t pt-2">
              <div class="flex items-center gap-2 text-xs text-muted-foreground">
                {#if session.result.model}
                  <span>{m.ai_assist_model({ model: session.result.model })}</span>
                {/if}
                {#if session.result.truncated}
                  <span>{m.ai_assist_truncated()}</span>
                {/if}
              </div>
              <div class="flex items-center gap-1.5">
                {#if workspace.backend.wiki}
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    class="h-7 px-2 text-xs roomy:min-h-touch"
                    disabled={session.finding}
                    aria-busy={session.finding ? true : undefined}
                    data-testid="workspace-ai-save"
                    onclick={() => void session.save(workspace)}
                  >
                    <FilePlusIcon class="size-3" aria-hidden="true" />
                    {m.ai_page_save()}
                  </Button>
                {/if}
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  class="h-7 px-2 text-xs roomy:min-h-touch"
                  data-testid="workspace-ai-copy"
                  onclick={() => void session.copyAnswer()}
                >
                  <CopyIcon class="size-3" aria-hidden="true" />
                  {m.ai_assist_copy()}
                </Button>
              </div>
            </div>
          </div>

          <WorkspaceAiSources
            {uid}
            sources={[...session.sources.values()]}
            activeCitation={session.activeCitation}
            expandedSources={session.expandedSources}
            {hrefOf}
            onToggle={(index: number) => {
              session.toggleSource(index);
            }}
            onJump={(source: AnswerSource) => {
              leave();
              onJump(source);
            }}
          />
        {:else}
          <p class="px-1 py-4 text-sm text-muted-foreground" data-testid="workspace-ai-empty">
            {m.ai_qa_empty_hint()}
          </p>
        {/if}

        {#if session.notice}
          <p class="text-xs text-muted-foreground" role="status">{session.notice}</p>
        {/if}
      </div>
    {/if}
  </Dialog.Content>
</Dialog.Root>
