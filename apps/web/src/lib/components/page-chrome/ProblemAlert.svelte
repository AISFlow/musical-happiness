<!--
  Calm inline `ProblemDetails` alert banner.

  Follows UI Pattern Atlas v1.3.0 (`alert-banner`, `helper-text-error-message`,
  Nielsen Heuristic #9): uses `role="alert"` for error severity and `role="status"`
  for warning/info, pairs semantic icons with text so severity never relies on
  color alone, uses crisp hairline borders instead of heavy shadows, and offers
  honest single-step recovery (`onRetry`) and accessible icon dismissal (`onDismiss`).
-->
<script lang="ts">
  import CircleAlertIcon from '@lucide/svelte/icons/circle-alert';
  import InfoIcon from '@lucide/svelte/icons/info';
  import TriangleAlertIcon from '@lucide/svelte/icons/triangle-alert';
  import XIcon from '@lucide/svelte/icons/x';
  import type { ClassValue } from 'svelte/elements';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    /** Optional short title summarizing the problem. */
    title?: string;
    /** Factual, calm explanation of what went wrong or needs attention. */
    detail: string;
    /** Severity tone: `error` announces via `role="alert"`, others via `role="status"`. */
    tone?: 'error' | 'warning' | 'info';
    /** Optional retry action label (defaults to translated Retry when `onRetry` is given). */
    retryLabel?: string;
    onRetry?: () => void;
    /** Optional dismiss accessible label (defaults to translated Close when `onDismiss` is given). */
    dismissLabel?: string;
    onDismiss?: () => void;
    testId?: string;
    class?: ClassValue;
  }

  let {
    title,
    detail,
    tone = 'error',
    retryLabel,
    onRetry,
    dismissLabel,
    onDismiss,
    testId,
    class: className,
  }: Props = $props();

  const liveRole = $derived(tone === 'error' ? 'alert' : 'status');
</script>

<div
  data-slot="problem-alert"
  data-tone={tone}
  data-testid={testId}
  role={liveRole}
  class={[
    'flex items-start gap-3 rounded-lg border p-3.5 text-sm text-foreground',
    tone === 'error' ? 'border-destructive/30 bg-destructive/10' : 'border-border bg-muted/50',
    className,
  ]}
>
  <span
    aria-hidden="true"
    class={['mt-0.5 shrink-0', tone === 'error' ? 'text-destructive' : 'text-muted-foreground']}
  >
    {#if tone === 'error'}
      <CircleAlertIcon class="size-4" />
    {:else if tone === 'warning'}
      <TriangleAlertIcon class="size-4" />
    {:else}
      <InfoIcon class="size-4" />
    {/if}
  </span>

  <div class="flex min-w-0 flex-1 flex-col gap-1">
    {#if title}
      <p class="font-medium text-foreground">{title}</p>
    {/if}
    <p class={title ? 'text-muted-foreground' : 'text-foreground'}>{detail}</p>
    {#if onRetry}
      <div class="mt-1.5">
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          data-testid={testId ? `${testId}-retry` : 'problem-alert-retry'}
          onclick={onRetry}
        >
          {retryLabel ?? m.app_retry()}
        </Button>
      </div>
    {/if}
  </div>

  {#if onDismiss}
    <IconButton
      variant="quiet"
      label={dismissLabel ?? m.ui_close()}
      class="-mt-1 -mr-1 shrink-0"
      data-testid={testId ? `${testId}-dismiss` : 'problem-alert-dismiss'}
      onclick={onDismiss}
    >
      <XIcon aria-hidden="true" />
    </IconButton>
  {/if}
</div>
