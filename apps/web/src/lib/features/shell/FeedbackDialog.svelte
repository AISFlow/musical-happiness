<!--
  Zero-external-script native in-app feedback dialog.
  Submits only what the user explicitly enters directly to fvoci's backend
  (`POST /api/v1/feedback`); never loads third-party scripts or scrapes PII.
-->
<script lang="ts">
  import { FEEDBACK } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { isBackendError, type FeedbackCategory } from '$lib/state/backend.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  interface Props {
    open: boolean;
    workspace: Workspace;
  }

  let { open = $bindable(), workspace }: Props = $props();

  const uid = $props.id();
  const CATEGORIES: readonly FeedbackCategory[] = ['bug', 'feature', 'usability', 'other'];

  let category = $state<FeedbackCategory>('feature');
  let summary = $state('');
  let message = $state('');
  let contactEmail = $state('');
  let working = $state(false);
  let sent = $state(false);
  let problem = $state('');

  function resetForm(): void {
    category = 'feature';
    summary = '';
    message = '';
    contactEmail = '';
    sent = false;
    problem = '';
  }

  closeOnBack(
    () => open,
    () => {
      open = false;
      resetForm();
    },
  );

  function categoryLabel(kind: FeedbackCategory): string {
    switch (kind) {
      case 'bug':
        return m.feedback_category_bug();
      case 'feature':
        return m.feedback_category_feature();
      case 'usability':
        return m.feedback_category_usability();
      case 'other':
        return m.feedback_category_other();
    }
  }

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (working || !workspace.backend.submitFeedback) return;
    working = true;
    problem = '';
    sent = false;
    try {
      await workspace.backend.submitFeedback({
        category,
        summary: summary.trim(),
        message: message.trim(),
        contactEmail: contactEmail.trim(),
      });
      summary = '';
      message = '';
      contactEmail = '';
      sent = true;
    } catch (error) {
      problem =
        isBackendError(error) && error.status === 429
          ? m.feedback_rate_limited()
          : m.feedback_failed();
    } finally {
      working = false;
    }
  }
</script>

<Dialog.Root
  bind:open
  onOpenChange={(next: boolean) => {
    if (!next) resetForm();
  }}
>
  <Dialog.Content
    data-testid="feedback-dialog"
    class="grid max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] gap-4 overflow-y-auto overscroll-contain"
  >
    <Dialog.Header>
      <Dialog.Title>{m.feedback_title()}</Dialog.Title>
      <Dialog.Description>{m.feedback_description()}</Dialog.Description>
    </Dialog.Header>

    <form class="grid gap-3" onsubmit={(event) => void submit(event)} data-testid="feedback-form">
      <div class="grid gap-1.5">
        <span class="text-sm font-medium">{m.feedback_category_label()}</span>
        <div
          class="flex flex-wrap gap-1.5"
          role="radiogroup"
          aria-label={m.feedback_category_label()}
        >
          {#each CATEGORIES as kind (kind)}
            <Button
              type="button"
              role="radio"
              aria-checked={category === kind}
              variant={category === kind ? 'default' : 'outline'}
              size="sm"
              class="roomy:min-h-touch"
              data-testid="feedback-category-{kind}"
              onclick={() => {
                category = kind;
              }}
            >
              {categoryLabel(kind)}
            </Button>
          {/each}
        </div>
      </div>

      <div class="grid gap-1.5">
        <Label for="{uid}-summary">{m.feedback_summary_label()}</Label>
        <Input
          id="{uid}-summary"
          bind:value={summary}
          placeholder={m.feedback_summary_placeholder()}
          maxlength={FEEDBACK.summaryMaxChars}
          required
          data-testid="feedback-summary"
          class="roomy:h-touch roomy:text-base"
        />
      </div>

      <div class="grid gap-1.5">
        <Label for="{uid}-message">{m.feedback_message_label()}</Label>
        <Textarea
          id="{uid}-message"
          bind:value={message}
          placeholder={m.feedback_message_placeholder()}
          rows={4}
          maxlength={FEEDBACK.messageMaxChars}
          required
          data-testid="feedback-message"
        />
      </div>

      <div class="grid gap-1.5">
        <Label for="{uid}-contact">{m.feedback_contact_label()}</Label>
        <Input
          id="{uid}-contact"
          type="email"
          bind:value={contactEmail}
          maxlength={FEEDBACK.contactEmailMaxBytes}
          autocomplete="email"
          data-testid="feedback-contact"
          class="roomy:h-touch roomy:text-base"
        />
      </div>

      {#if sent}
        <p class="text-sm text-muted-foreground" role="status" data-testid="feedback-sent">
          {m.feedback_sent()}
        </p>
      {/if}
      {#if problem}
        <p class="text-sm text-destructive" role="alert" data-testid="feedback-problem">
          {problem}
        </p>
      {/if}

      <Dialog.Footer>
        <Button
          type="button"
          variant="outline"
          class="roomy:min-h-touch"
          onclick={() => {
            resetForm();
            open = false;
          }}
        >
          {m.ui_close()}
        </Button>
        <Button
          type="submit"
          class="roomy:min-h-touch"
          disabled={working}
          data-testid="feedback-submit"
        >
          {working ? m.account_working() : m.feedback_submit()}
        </Button>
      </Dialog.Footer>
    </form>
  </Dialog.Content>
</Dialog.Root>
