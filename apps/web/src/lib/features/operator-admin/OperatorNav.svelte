<!--
  Grouped section navigation rail for `/admin` (matching 31B-2 `OrgSettingsNav` IA):
  chunks the 8 operator domains into 3 scannable groups (Operations & Audit,
  Compliance & Delivery, Plans & Telemetry) as a sticky left rail on >= 64rem
  viewports and a horizontal scroll strip on narrower screens.
-->
<script lang="ts">
  import { tick } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';

  import type { OperatorTabId } from './operator-nav.ts';

  interface Props {
    activeTab: OperatorTabId;
    onSelect: (tab: OperatorTabId) => void;
  }

  let { activeTab, onSelect }: Props = $props();

  interface NavItem {
    id: OperatorTabId;
    label: () => string;
  }

  const NAV_GROUPS: readonly (readonly NavItem[])[] = [
    [
      { id: 'overview', label: m.operator_tab_overview },
      { id: 'subjects', label: m.operator_tab_subjects },
      { id: 'registers', label: m.operator_tab_registers },
    ],
    [
      { id: 'destructions', label: m.operator_tab_destructions },
      { id: 'mail', label: m.operator_tab_mail },
    ],
    [
      { id: 'plans', label: m.operator_tab_plans },
      { id: 'stats', label: m.operator_tab_stats },
      { id: 'growth', label: m.operator_tab_growth },
    ],
  ];

  const FLAT_IDS: readonly OperatorTabId[] = NAV_GROUPS.flatMap((group) =>
    group.map((item) => item.id),
  );

  function focusTab(id: OperatorTabId): void {
    onSelect(id);
    void tick().then(() => {
      document.getElementById(`operator-tab-btn-${id}`)?.focus();
    });
  }

  function handleKeydown(event: KeyboardEvent): void {
    const index = FLAT_IDS.indexOf(activeTab);
    if (index < 0) return;
    if (event.key === 'ArrowRight' || event.key === 'ArrowDown') {
      event.preventDefault();
      focusTab(FLAT_IDS[(index + 1) % FLAT_IDS.length] ?? 'overview');
    } else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') {
      event.preventDefault();
      focusTab(FLAT_IDS[(index - 1 + FLAT_IDS.length) % FLAT_IDS.length] ?? 'overview');
    } else if (event.key === 'Home') {
      event.preventDefault();
      focusTab(FLAT_IDS[0] ?? 'overview');
    } else if (event.key === 'End') {
      event.preventDefault();
      focusTab(FLAT_IDS.at(-1) ?? 'overview');
    }
  }
</script>

<div
  class="operator-nav"
  role="tablist"
  tabindex="-1"
  aria-label={m.operator_title()}
  data-testid="operator-nav"
  onkeydown={handleKeydown}
>
  {#each NAV_GROUPS as group, idx (idx)}
    <div class="operator-nav-group">
      {#each group as item (item.id)}
        {@const selected = activeTab === item.id}
        <button
          id="operator-tab-btn-{item.id}"
          type="button"
          role="tab"
          class="operator-nav-link roomy:min-h-touch"
          aria-selected={selected}
          aria-controls="operator-panel-{item.id}"
          tabindex={selected ? 0 : -1}
          data-testid="operator-tab-{item.id}"
          onclick={() => {
            onSelect(item.id);
          }}
        >
          {item.label()}
        </button>
      {/each}
    </div>
  {/each}
</div>
