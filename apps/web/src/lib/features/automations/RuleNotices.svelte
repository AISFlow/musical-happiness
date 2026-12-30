<!--
  What of the rules is worth a second look, each finding by its kind and in a
  sentence that names the rules and the properties: said and no more, nothing
  waits for it. Nothing is drawn where there is nothing to say, and of many the
  first alone until the rest are asked for. How many there are, and of which
  kinds, is announced as that changes; the sentences are not, or a rule being
  named would have each read out again with every letter.
-->
<script lang="ts">
  import TriangleAlertIcon from '@lucide/svelte/icons/triangle-alert';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Badge } from '$lib/ui/badge/index.js';
  import { Button } from '$lib/ui/button/index.js';

  import { NOTICE_NAMES, noticeText } from './notice-texts.ts';
  import type { RuleNotice } from './rule-conflicts.ts';

  /** The most said at once, until all are asked for. */
  const MOST = 8;

  interface Props {
    notices: readonly RuleNotice[];
    ruleName: (ruleId: string) => string;
    propertyName: (propertyId: string) => string;
    /** The level of the title, one under the heading it stands below. */
    heading?: 'h3' | 'h4';
  }

  let { notices, ruleName, propertyName, heading = 'h4' }: Props = $props();

  const uid = $props.id();
  let all = $state(false);
  const count = $derived(notices.length);
  const said = $derived.by((): string => {
    if (count === 0) return '';
    const kinds = new Set(notices.map(({ kind }) => NOTICE_NAMES[kind]()));
    return `${m.automations_notices()} (${String(count)}): ${[...kinds].join(', ')}`;
  });
  const lines = $derived(
    (all ? notices : notices.slice(0, MOST)).map((notice) => ({
      key: [notice.kind, ...notice.ruleIds, ...notice.propertyIds].join(' '),
      kind: notice.kind,
      text: noticeText(notice, { rule: ruleName, property: propertyName }),
    })),
  );
</script>

<!-- Mounted from the start, so that what it comes to say is announced. -->
<p class="sr-only" role="status" data-testid="automation-notices-said">{said}</p>
{#if count > 0}
  <section class="notices" aria-labelledby="{uid}-title" data-testid="automation-notices">
    <svelte:element
      this={heading}
      id="{uid}-title"
      class="flex items-center gap-2 text-sm font-semibold"
    >
      <TriangleAlertIcon class="size-4 shrink-0" aria-hidden="true" />
      {m.automations_notices()}
    </svelte:element>
    <ul id="{uid}-list" class="grid gap-2">
      {#each lines as line (line.key)}
        <li class="min-w-0 text-sm break-words" data-notice={line.kind}>
          <Badge variant="outline">{NOTICE_NAMES[line.kind]()}</Badge>
          {line.text}
        </li>
      {/each}
    </ul>
    {#if count > MOST}
      <div>
        <Button
          variant="outline"
          size="sm"
          aria-expanded={all}
          aria-controls="{uid}-list"
          data-testid="automation-notices-all"
          onclick={() => {
            all = !all;
          }}
        >
          {all
            ? m.automations_notices_fewer()
            : m.automations_notices_all({ count: String(count) })}
        </Button>
      </div>
    {/if}
  </section>
{/if}

<style>
  .notices {
    display: grid;
    gap: 0.5rem;
    padding: 0.75rem;
    border: 1px solid var(--border);
    border-radius: 0.625rem;
    background: var(--muted);
  }
</style>
