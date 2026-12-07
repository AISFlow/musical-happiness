<!--
  The organization's plan and what it used, on the organization screen: the tier,
  each limit the plan sets beside what was used of it, whether it may require single
  sign-on, and when the monthly counts start anew, in the reader's own time. Where the
  server bounds no organization by its plan, a line says so: nothing here is refused.
-->
<script lang="ts">
  import { onMount } from 'svelte';

  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { humanFileSize } from '$lib/logic/file-size.ts';
  import type { OrgUsage } from '$lib/state/plan-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { CAPABILITY_NAMES, limitText, tierName } from '$lib/state/plan-words.ts';

  interface Props {
    read: () => Promise<OrgUsage>;
  }

  let { read }: Props = $props();

  let usage = $state.raw<OrgUsage | undefined>(undefined);
  let unread = $state(false);

  const counts = $derived(new Intl.NumberFormat(getLocale()));
  const times = $derived(
    new Intl.DateTimeFormat(getLocale(), { dateStyle: 'medium', timeStyle: 'short' }),
  );

  async function load(): Promise<void> {
    unread = false;
    try {
      usage = await read();
    } catch {
      usage = undefined;
      unread = true;
    }
  }
  onMount(() => {
    void load();
  });

  /** `used` of `most`, or `used` and that nothing bounds it, each `format`ted. */
  function ofMost(used: number, most: number | null, format: (value: number) => string): string {
    return most === null
      ? `${format(used)} · ${limitText(most, format)}`
      : m.org_usage_of({ used: format(used), most: format(most) });
  }

  const count = (value: number): string => counts.format(value);

  const rows = $derived.by(() => {
    if (!usage) return [];
    const { entitlements: most, usage: used } = usage;
    const names = CAPABILITY_NAMES;
    return [
      [names.maxMembers(), ofMost(used.members, most.maxMembers, count)],
      [names.maxStorageBytes(), ofMost(used.storageBytes, most.maxStorageBytes, humanFileSize)],
      [names.maxFileBytes(), limitText(most.maxFileBytes, humanFileSize)],
      [
        names.formSubmissionsPerMonth(),
        ofMost(used.formSubmissions, most.formSubmissionsPerMonth, count),
      ],
      [
        names.workspaceMailPerMonth(),
        ofMost(used.workspaceMail, most.workspaceMailPerMonth, count),
      ],
      [names.maxApiTokensPerMember(), limitText(most.maxApiTokensPerMember, count)],
      [
        names.canRequireSso(),
        most.canRequireSso ? m.org_usage_allowed() : m.org_usage_not_allowed(),
      ],
      [
        names.canEditHwpStudio(),
        most.canEditHwpStudio ? m.org_usage_allowed() : m.org_usage_not_allowed(),
      ],
    ] as const;
  });
</script>

<section class="flex flex-col gap-3" aria-labelledby="org-usage" data-testid="org-usage">
  <h2 id="org-usage" class="text-base font-semibold">{m.org_usage_title()}</h2>
  {#if unread}
    <div class="flex items-center gap-3">
      <p class="min-w-0 flex-1 text-sm" role="alert">{m.org_usage_failed()}</p>
      <Button variant="outline" class="roomy:min-h-touch" onclick={() => void load()}>
        {m.app_retry()}
      </Button>
    </div>
  {:else if usage}
    <p class="text-sm" data-testid="org-usage-tier">
      {m.org_usage_tier({ tier: tierName(usage.tier) })}
    </p>
    {#if !usage.enforced}
      <p class="text-sm text-muted-foreground" data-testid="org-usage-not-enforced">
        {m.org_usage_not_enforced()}
      </p>
    {/if}
    <dl class="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-sm">
      {#each rows as [name, value] (name)}
        <dt class="text-muted-foreground">{name}</dt>
        <dd class="tabular-nums">{value}</dd>
      {/each}
    </dl>
    <p class="text-xs text-muted-foreground" data-testid="org-usage-resets">
      {m.org_usage_resets({ at: times.format(usage.resetsAt) })}
    </p>
  {:else}
    <p class="text-sm text-muted-foreground" role="status">{m.app_loading()}</p>
  {/if}
</section>
