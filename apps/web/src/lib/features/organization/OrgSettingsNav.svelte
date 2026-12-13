<!--
  Sticky Settings IA navigation rail for `/org/<orgId>`: chunks the 12 organization
  sections into four scannable groups (Space & People, Plan & Services, Access &
  Activity, Danger Zone) while keeping every section mounted in the DOM.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    showDanger: boolean;
  }

  let { showDanger }: Props = $props();
  let activeSection = $state('org-sec-workspaces');

  interface NavItem {
    id: string;
    label: () => string;
  }

  const NAV_GROUPS: readonly (readonly NavItem[])[] = [
    [
      { id: 'org-sec-workspaces', label: m.org_workspaces },
      { id: 'org-sec-sso', label: m.org_sso_title },
      { id: 'org-sec-members', label: m.org_members },
      { id: 'org-sec-policy', label: m.org_policy },
    ],
    [
      { id: 'org-sec-usage', label: m.org_usage_title },
      { id: 'org-sec-ai', label: m.org_ai },
      { id: 'org-sec-embeddings', label: m.org_embeddings },
      { id: 'org-sec-geo', label: m.org_geo },
    ],
    [
      { id: 'org-sec-tokens', label: m.org_api_tokens_list },
      { id: 'org-sec-integrations', label: m.org_integrations },
      { id: 'org-sec-records', label: m.org_records },
    ],
  ];
</script>

<nav class="org-nav" aria-label={m.org_title()} data-testid="org-settings-nav">
  {#each NAV_GROUPS as group, idx (idx)}
    <div class="org-nav-group">
      {#each group as item (item.id)}
        <a
          href="#{item.id}"
          class="org-nav-link"
          aria-current={activeSection === item.id ? 'location' : undefined}
          onclick={() => (activeSection = item.id)}
        >
          {item.label()}
        </a>
      {/each}
    </div>
  {/each}
  {#if showDanger}
    <div class="org-nav-group">
      <a
        href="#org-sec-danger"
        class="org-nav-link"
        data-danger="true"
        aria-current={activeSection === 'org-sec-danger' ? 'location' : undefined}
        onclick={() => (activeSection = 'org-sec-danger')}
      >
        {m.org_danger_title()}
      </a>
    </div>
  {/if}
</nav>
