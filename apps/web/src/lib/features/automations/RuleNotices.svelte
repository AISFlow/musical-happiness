<!--
  What of the rules is worth a second look, each finding by its kind and in a
  sentence that names the rules and the properties: said and no more, nothing
  waits for it. Nothing is drawn where there is nothing to say; what an editor
  comes to say as its rule changes is announced.
-->
<script lang="ts">
  import TriangleAlertIcon from '@lucide/svelte/icons/triangle-alert';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Badge } from '$lib/ui/badge/index.js';

  import { NOTICE_NAMES, noticeText } from './notice-texts.ts';
  import type { RuleNotice } from './rule-conflicts.ts';

  interface Props {
    notices: readonly RuleNotice[];
    ruleName: (ruleId: string) => string;
    propertyName: (propertyId: string) => string;
  }

  let { notices, ruleName, propertyName }: Props = $props();

  const uid = $props.id();
  const lines = $derived(
    notices.map((notice) => ({
      key: [notice.kind, ...notice.ruleIds, ...notice.propertyIds].join(' '),
      kind: notice.kind,
      text: noticeText(notice, { rule: ruleName, property: propertyName }),
    })),
  );
</script>

<div aria-live="polite" class="empty:hidden">
  {#if lines.length > 0}
    <section class="notices" aria-labelledby="{uid}-title" data-testid="automation-notices">
      <h4 id="{uid}-title" class="flex items-center gap-2 text-sm font-semibold">
        <TriangleAlertIcon class="size-4 shrink-0" aria-hidden="true" />
        {m.automations_notices()}
      </h4>
      <ul class="grid gap-2">
        {#each lines as line (line.key)}
          <li class="min-w-0 text-sm break-words" data-notice={line.kind}>
            <Badge variant="outline">{NOTICE_NAMES[line.kind]()}</Badge>
            {line.text}
          </li>
        {/each}
      </ul>
    </section>
  {/if}
</div>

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
