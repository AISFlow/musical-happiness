<!--
  Verified corporate email domains for organization OIDC SSO discovery.
  Loaded lazily when an administrator opens the organization's SSO settings.
-->
<script lang="ts">
  import { onMount } from 'svelte';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { OrgVerifiedDomain } from '$lib/state/oidc.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import { oidcProblem } from './oidc-problem.ts';

  interface Props {
    read: () => Promise<OrgVerifiedDomain[]>;
    claim: (domain: string) => Promise<OrgVerifiedDomain>;
    verify: (domainId: string) => Promise<OrgVerifiedDomain>;
    remove: (domainId: string) => Promise<void>;
  }

  let { read, claim, verify, remove }: Props = $props();

  const uid = $props.id();
  let domains = $state.raw<OrgVerifiedDomain[] | undefined>(undefined);
  let input = $state('');
  let busy = $state(false);
  let unread = $state(false);
  let problem = $state('');
  let notice = $state('');
  let removing = $state.raw<OrgVerifiedDomain | undefined>(undefined);
  let confirmRemove = $state(false);
  let heading: HTMLElement | null = null;
  let seq = 0;

  async function load(): Promise<void> {
    const turn = ++seq;
    unread = false;
    try {
      const listed = await read();
      if (turn === seq) {
        domains = listed;
        problem = '';
      }
    } catch (error) {
      if (turn !== seq) return;
      domains = undefined;
      unread = true;
      problem = oidcProblem(error);
    }
  }

  onMount(() => {
    void load();
    return () => {
      seq += 1;
    };
  });

  async function addDomain(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const candidate = input.trim();
    if (busy || candidate === '') return;
    busy = true;
    problem = '';
    notice = '';
    try {
      await claim(candidate);
      input = '';
      notice = m.org_sso_domain_added();
      await load();
    } catch (error) {
      problem = oidcProblem(error);
    } finally {
      busy = false;
    }
  }

  async function runVerify(domainId: string): Promise<void> {
    if (busy) return;
    busy = true;
    problem = '';
    notice = '';
    try {
      await verify(domainId);
      notice = m.org_sso_domain_verified_notice();
      await load();
    } catch (error) {
      problem = oidcProblem(error);
    } finally {
      busy = false;
    }
  }

  async function runRemove(domainId: string): Promise<void> {
    if (busy) return;
    busy = true;
    problem = '';
    notice = '';
    try {
      await remove(domainId);
      notice = m.org_sso_domain_removed_notice();
      await load();
    } catch (error) {
      problem = oidcProblem(error);
    } finally {
      busy = false;
    }
  }
</script>

<section
  class="grid min-w-0 gap-3 rounded-md border p-4"
  aria-labelledby="{uid}-heading"
  data-testid="sso-domains"
>
  <div class="grid min-w-0 gap-1">
    <h3
      id="{uid}-heading"
      tabindex="-1"
      class="text-sm font-semibold outline-none"
      {@attach (node: HTMLElement) => {
        heading = node;
        return () => {
          heading = null;
        };
      }}
    >
      {m.org_sso_domains_title()}
    </h3>
    <p class="text-xs text-muted-foreground">{m.org_sso_domains_hint()}</p>
  </div>

  <p role="alert" class="text-sm text-destructive empty:hidden" data-testid="sso-domains-problem">
    {problem}
  </p>
  <p
    role="status"
    class="text-sm text-muted-foreground empty:hidden"
    data-testid="sso-domains-notice"
  >
    {notice}
  </p>

  <form class="flex flex-wrap items-end gap-2" onsubmit={(event) => void addDomain(event)}>
    <div class="grid min-w-0 flex-1 gap-1.5">
      <Label for="{uid}-domain">{m.org_sso_domain_label()}</Label>
      <Input
        id="{uid}-domain"
        bind:value={input}
        disabled={busy}
        autocomplete="off"
        spellcheck={false}
        placeholder="example.com"
        class="text-base md:text-sm roomy:h-touch"
        data-testid="sso-domain-input"
      />
    </div>
    <Button
      type="submit"
      variant="outline"
      class="roomy:min-h-touch"
      disabled={busy || input.trim() === ''}
      data-testid="sso-domain-add"
    >
      {m.org_sso_domain_add()}
    </Button>
  </form>

  {#if unread}
    <div class="flex items-center gap-3">
      <p class="min-w-0 flex-1 text-sm" role="alert">{m.app_problem_load()}</p>
      <Button variant="outline" class="roomy:min-h-touch" onclick={() => void load()}>
        {m.app_retry()}
      </Button>
    </div>
  {:else if domains === undefined}
    <p class="text-sm text-muted-foreground">{m.app_loading()}</p>
  {:else if domains.length === 0}
    <p class="text-sm text-muted-foreground">{m.org_sso_domains_none()}</p>
  {:else}
    <ul class="flex flex-col gap-2">
      {#each domains as item (item.id)}
        <li
          class="flex flex-col gap-2 rounded-md border px-3 py-2"
          data-testid="sso-domain-item"
          data-verified={item.verifiedAt !== null}
        >
          <div class="flex flex-wrap items-center justify-between gap-2">
            <span class="truncate text-sm font-medium" translate="no">{item.domain}</span>
            <span class="text-xs text-muted-foreground" data-testid="sso-domain-status">
              {item.verifiedAt !== null ? m.org_sso_domain_verified() : m.org_sso_domain_pending()}
            </span>
          </div>

          {#if item.verifiedAt === null}
            <div class="grid min-w-0 gap-1.5 text-xs text-muted-foreground">
              <p>
                {m.org_sso_domain_txt_record()}:
                <code class="font-mono" translate="no">{item.txtRecordName}</code>
              </p>
              <div class="flex min-w-0 flex-wrap items-center gap-2">
                <code
                  class="min-w-0 flex-1 overflow-x-auto rounded bg-muted p-2 font-mono text-xs break-all"
                  translate="no"
                  data-testid="sso-domain-token"
                >
                  {item.verificationToken}
                </code>
                <CopyButton
                  class="shrink-0"
                  size="sm"
                  text={item.verificationToken}
                  label={m.org_sso_domain_copy()}
                  testId="sso-domain-copy"
                  onFailed={() => {
                    problem = m.org_sso_domain_copy_failed();
                  }}
                />
              </div>
            </div>
          {/if}

          <div class="flex flex-wrap gap-2">
            {#if item.verifiedAt === null}
              <Button
                size="sm"
                variant="outline"
                class="roomy:min-h-touch"
                disabled={busy}
                onclick={() => void runVerify(item.id)}
                data-testid="sso-domain-verify-dns"
              >
                {m.org_sso_domain_verify_dns()}
              </Button>
            {/if}
            <Button
              size="sm"
              variant="outline"
              class="roomy:min-h-touch"
              disabled={busy}
              onclick={() => {
                if (item.verifiedAt !== null) {
                  removing = item;
                  confirmRemove = true;
                } else {
                  void runRemove(item.id);
                }
              }}
              data-testid="sso-domain-delete"
            >
              {m.org_sso_domain_remove()}
            </Button>
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<ConfirmDialog
  bind:open={confirmRemove}
  title={m.org_sso_domain_remove_title({ domain: removing?.domain ?? '' })}
  description={m.org_sso_domain_remove_info()}
  confirmLabel={m.org_sso_domain_remove()}
  destructive
  focusAfter={() => heading}
  onConfirm={() => {
    if (removing) void runRemove(removing.id);
  }}
/>
