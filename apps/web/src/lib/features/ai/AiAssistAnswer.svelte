<!--
  The answer of the AI assistant in its panel (`AiAssist`): as it is written, with the way to stop
  it, and then what may be done with it: copied, or put in the body by one who may (`onInsert`).
  Under it, that it was cut short, and what came of the last press.
-->
<script lang="ts">
  import CopyIcon from '@lucide/svelte/icons/copy';
  import ListPlusIcon from '@lucide/svelte/icons/list-plus';
  import SquareIcon from '@lucide/svelte/icons/square';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { AiSuggestion } from '$lib/state/assistant.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    asking: boolean;
    /** What has come of the answer so far. */
    text: string;
    suggestion: AiSuggestion | undefined;
    /** A rewrite cut short, which one who may edit is told is not put in the body. */
    cutRewrite: boolean;
    problem: string;
    notice: string;
    onStop: () => void;
    onCopy: () => void;
    onInsert?: (() => void) | undefined;
  }

  let { asking, text, suggestion, cutRewrite, problem, notice, onStop, onCopy, onInsert }: Props =
    $props();
</script>

{#if asking || text !== ''}
  <div
    class="max-h-64 overflow-y-auto rounded-md border bg-muted/40 px-3 py-2 text-sm whitespace-pre-wrap"
    aria-live="polite"
    aria-busy={asking}
    data-testid="ai-assist-result"
  >
    {text === '' ? m.ai_assist_working() : text}
  </div>
{/if}
{#if asking}
  <Button variant="outline" size="sm" class="self-start roomy:min-h-touch" onclick={onStop}>
    <SquareIcon class="size-3 fill-current" aria-hidden="true" />
    {m.ai_assist_stop()}
  </Button>
{:else if suggestion}
  <div class="flex flex-wrap items-center gap-2">
    <Button
      variant="outline"
      size="sm"
      class="roomy:min-h-touch"
      data-testid="ai-assist-copy"
      onclick={onCopy}
    >
      <CopyIcon class="size-3.5" aria-hidden="true" />
      {m.ai_assist_copy()}
    </Button>
    {#if onInsert}
      <Button
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        data-testid="ai-assist-insert"
        onclick={onInsert}
      >
        <ListPlusIcon class="size-3.5" aria-hidden="true" />
        {m.ai_assist_insert()}
      </Button>
    {/if}
    {#if suggestion.model}
      <span class="text-xs text-muted-foreground">
        {m.ai_assist_model({ model: suggestion.model })}
      </span>
    {/if}
  </div>
  {#if suggestion.truncated}
    <p class="text-xs text-muted-foreground" data-testid="ai-assist-truncated">
      {m.ai_assist_truncated()}
      {#if cutRewrite}{m.ai_assist_truncated_rewrite()}{/if}
    </p>
  {/if}
{/if}
{#if problem}
  <p class="text-sm text-destructive" role="alert" data-testid="ai-assist-problem">
    {problem}
  </p>
{:else if notice}
  <p class="text-sm text-muted-foreground" role="status">{notice}</p>
{/if}
