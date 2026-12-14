<!--
  Unified page-header bar implementing the calm workspace chrome grammar:
  `[Context / Title + Quiet Inline Status] — [View Switcher + <= 1 Primary Action + Compact "⋯" Overflow ActionMenu]`.

  Follows UI Pattern Atlas v1.3.0 (`sticky-header`, `button`, `dropdown-menu`,
  Hick's Law, Von Restorff Effect, Progressive Disclosure): one crisp hairline
  bottom rule, `600` weight page title with Korean `word-break: keep-all`,
  single-line no-wrap view switcher slot, at most one primary CTA, and a
  compact `"⋯"` overflow menu that adapts to `BottomSheet` on compact screens.
-->
<script lang="ts">
  import EllipsisIcon from '@lucide/svelte/icons/ellipsis';
  import type { Snippet } from 'svelte';
  import type { ClassValue } from 'svelte/elements';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import type { MenuAction } from '$lib/components/menu/actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    /** Main page heading text (also used as fallback overflow menu title). */
    title: string;
    /** Optional custom title snippet (e.g. inline-editable title input). */
    titleContent?: Snippet;
    /** Heading level (`h1` default for top-level pages, `h2` for sub-views). */
    headingLevel?: 1 | 2;
    /** Quiet parent context or scope label rendered beside/above the title. */
    context?: string;
    /** Quiet inline status metadata (item count, save state, sync state). */
    status?: string;
    /** Announce `status` politely to screen readers when it updates live. */
    liveStatus?: boolean;
    /** Optional single-line view switcher or tabs slot. */
    switcher?: Snippet;
    /** Slot for at most one primary CTA (`Button` with default primary variant). */
    primaryAction?: Snippet;
    /** Optional quiet secondary tools placed next to the overflow trigger. */
    trailing?: Snippet;
    /** Secondary/overflow actions placed inside the compact `"⋯"` `ActionMenu`. */
    overflowActions?: readonly MenuAction[];
    /** Accessible name and sheet title for the overflow `"⋯"` `ActionMenu`. */
    overflowTitle?: string;
    /** Pin to the top edge with a clean hairline bottom rule. */
    sticky?: boolean;
    /** Constrain inner content to `--container-wide` (`90rem` / `1440px`). */
    wide?: boolean;
    testId?: string;
    class?: ClassValue;
  }

  let {
    title,
    titleContent,
    headingLevel = 1,
    context,
    status,
    liveStatus = false,
    switcher,
    primaryAction,
    trailing,
    overflowActions = [],
    overflowTitle,
    sticky = false,
    wide = false,
    testId,
    class: className,
  }: Props = $props();

  const menuTitle = $derived(overflowTitle ?? title);
  const overflowLabel = $derived(overflowTitle ?? m.shared_more());
  const hasControls = $derived(
    switcher !== undefined ||
      primaryAction !== undefined ||
      trailing !== undefined ||
      overflowActions.length > 0,
  );
</script>

<header
  data-slot="page-header-bar"
  data-testid={testId}
  class={['w-full border-b border-border bg-background', sticky && 'sticky top-0 z-10', className]}
>
  <div
    class={[
      'flex flex-wrap items-center justify-between gap-3 px-4 py-3',
      wide && 'mx-auto max-w-wide',
    ]}
  >
    <div class="flex min-w-0 flex-1 flex-wrap items-baseline gap-2">
      {#if context}
        <span class="truncate text-xs font-medium text-muted-foreground">{context}</span>
        <span aria-hidden="true" class="text-xs text-muted-foreground/60">/</span>
      {/if}
      <svelte:element
        this={`h${headingLevel}`}
        class={[
          'min-w-0 text-lg font-semibold tracking-tight text-foreground',
          !titleContent && 'truncate',
        ]}
      >
        {#if titleContent}
          {@render titleContent()}
        {:else}
          {title}
        {/if}
      </svelte:element>
      {#if liveStatus}
        <span
          role="status"
          class={status ? 'shrink-0 text-xs text-muted-foreground tabular-nums' : 'sr-only'}
        >
          {status ?? ''}
        </span>
      {:else if status}
        <span class="shrink-0 text-xs text-muted-foreground tabular-nums">
          {status}
        </span>
      {/if}
    </div>

    {#if hasControls}
      <div class="flex max-w-full shrink-0 flex-wrap items-center gap-2">
        {#if switcher}
          <div class="max-w-full min-w-0 overflow-x-auto">
            {@render switcher()}
          </div>
        {/if}
        {#if primaryAction}
          {@render primaryAction()}
        {/if}
        {#if trailing}
          {@render trailing()}
        {/if}
        {#if overflowActions.length > 0}
          <ActionMenu title={menuTitle} actions={overflowActions}>
            {#snippet trigger(props: Record<string, unknown>)}
              <IconButton
                {...props}
                variant="quiet"
                label={overflowLabel}
                data-testid={testId ? `${testId}-overflow` : 'page-header-overflow'}
              >
                <EllipsisIcon aria-hidden="true" />
              </IconButton>
            {/snippet}
          </ActionMenu>
        {/if}
      </div>
    {/if}
  </div>
</header>
