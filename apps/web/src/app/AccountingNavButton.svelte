<!--
  Sidebar navigation button for the secret accounting data workbench, dynamically loaded
  only for organizations with `secret_accounting_enabled` so regular organizations never
  download its icon, test ID, route slug, or localized label.
-->
<script lang="ts">
  import DatabaseIcon from '@lucide/svelte/icons/database';

  import { ACCOUNTING_ROUTE_SLUG } from '$lib/features/accounting-data/spec.ts';
  import SidebarNavButton from '$lib/features/shell/SidebarNavButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    active: boolean;
    onOpen: (slug: string) => void;
  }

  let { active, onOpen }: Props = $props();
</script>

<SidebarNavButton
  testId="open-accounting-data"
  {active}
  label={m.accounting_nav_label()}
  onclick={() => {
    onOpen(ACCOUNTING_ROUTE_SLUG);
  }}
  icon={DatabaseIcon}
/>
