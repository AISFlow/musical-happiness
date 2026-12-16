<!--
  WebDAV and library-sync device tokens in account settings: displays the WebDAV mount URL,
  issues new device tokens (`DavTokenForm.svelte`), shows the raw secret once with copy
  controls and close-guard (`holdClose`), lists active tokens with last-used timestamps,
  and revokes tokens after confirmation.
-->
<script lang="ts">
  import { onMount, untrack } from 'svelte';

  import { holdClose } from '$lib/components/close-guard/close-guard.svelte.ts';
  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import type { DavToken, IssuedDavToken, NewDavToken } from '$lib/state/dav-tokens.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { TokenWorkspace } from './api-tokens.ts';
  import DavTokenForm from './DavTokenForm.svelte';
  import { davRootUrl, davScopesLabel, davTokenProblemOf, davVaultUrl } from './dav-tokens.ts';

  interface Props {
    read: () => Promise<DavToken[]>;
    issue: (token: NewDavToken) => Promise<IssuedDavToken>;
    revoke: (tokenId: string) => Promise<void>;
    workspaces: readonly TokenWorkspace[];
    hasOwnSpace: boolean;
    origin: string;
    /** Bumped when an account action (such as changing the password) ends every token. */
    refreshKey?: number | undefined;
  }

  let { read, issue, revoke, workspaces, hasOwnSpace, origin, refreshKey }: Props = $props();

  const uid = $props.id();
  let tokens = $state.raw<DavToken[] | undefined>(undefined);
  let unread = $state(false);
  let open = $state(false);
  let issued = $state.raw<IssuedDavToken | undefined>(undefined);
  let copied = $state(false);
  let status = $state('');
  let problem = $state('');
  let toggle = $state<HTMLElement | null>(null);
  let asked = $state.raw<{ end: DavToken } | 'leave' | undefined>(undefined);
  let asking = $state(false);

  const issuedUrl = $derived(issued ? davRootUrl(origin, issued.davToken.workspaceId) : '');
  const issuedVaultUrl = $derived(issued ? davVaultUrl(origin, issued.davToken.workspaceId) : '');
  const personalUrl = $derived(davRootUrl(origin, undefined));
  const personalVaultUrl = $derived(davVaultUrl(origin, undefined));
  holdClose(() => (issued && !copied ? 'secret' : undefined));
  const dates = $derived(new Intl.DateTimeFormat(getLocale(), { dateStyle: 'medium' }));

  // A read answers for the moment it started: one that a later read, or a token issued
  // or revoked here while it was out, has overtaken is not shown, and the list is read
  // again after such a change.
  let reads = 0;
  let changes = 0;
  let refreshEpoch = 0;
  let mounted = true;

  async function load(): Promise<void> {
    unread = false;
    const started = ++reads;
    const seen = changes;
    try {
      const list = await read();
      if (started !== reads) return;
      if (seen !== changes) {
        await load();
        return;
      }
      tokens = list;
    } catch {
      if (started !== reads) return;
      tokens = undefined;
      unread = true;
    }
  }

  async function revalidateIssued(result: IssuedDavToken): Promise<void> {
    unread = false;
    const started = ++reads;
    const seen = changes;
    const epoch = refreshEpoch;
    try {
      const list = await read();
      if (started !== reads) return;
      if (seen !== changes || epoch !== refreshEpoch) {
        await load();
        return;
      }
      tokens = list;
      if (list.some((one) => one.id === result.davToken.id)) {
        issued = result;
        copied = false;
        status = m.account_dav_tokens_made();
      } else {
        issued = undefined;
      }
    } catch {
      if (started !== reads) return;
      tokens = undefined;
      issued = undefined;
      unread = true;
    }
  }

  async function submitIssue(newToken: NewDavToken): Promise<IssuedDavToken | undefined> {
    const startedEpoch = refreshEpoch;
    const result = await issue(newToken);
    if (!mounted) return undefined;
    if (startedEpoch !== refreshEpoch) {
      open = false;
      void revalidateIssued(result);
      return undefined;
    }
    return result;
  }

  onMount(() => {
    void load();
    return () => {
      mounted = false;
      reads += 1;
    };
  });

  let seenRefresh = untrack(() => refreshKey);
  $effect(() => {
    const next = refreshKey;
    if (next !== seenRefresh) {
      seenRefresh = next;
      refreshEpoch += 1;
      issued = undefined;
      open = false;
      void load();
    }
  });

  function made(token: IssuedDavToken): void {
    issued = token;
    open = false;
    copied = false;
    status = m.account_dav_tokens_made();
    changes += 1;
    tokens = [token.davToken, ...(tokens ?? [])];
  }

  function focusOnShow(node: HTMLElement): void {
    node.focus();
  }

  function copyFailed(): void {
    problem = m.account_api_tokens_copy_failed();
  }

  function toggleForm(): void {
    open = !open;
    issued = undefined;
    status = '';
  }

  function ask(what: { end: DavToken } | 'leave'): void {
    asked = what;
    asking = true;
  }

  function done(): void {
    issued = undefined;
    status = '';
    toggle?.focus();
  }

  async function end(token: DavToken): Promise<void> {
    problem = '';
    try {
      await revoke(token.id);
      changes += 1;
      tokens = (tokens ?? []).filter((one) => one.id !== token.id);
      if (issued?.davToken.id === token.id) issued = undefined;
      status = m.account_dav_tokens_revoked();
      toggle?.focus();
    } catch (error) {
      problem = davTokenProblemOf(error).text;
    }
  }

  function where(token: DavToken): string {
    return token.workspaceName ?? token.orgName;
  }

  function lastUsedLabel(token: DavToken): string {
    if (token.lastUsedAt === undefined) return m.account_api_tokens_unused();
    return m.account_api_tokens_used({ date: dates.format(token.lastUsedAt) });
  }
</script>

{#snippet davUrlRow(
  id: string,
  label: string,
  url: string,
  urlTestId: string,
  copyTestId: string,
  hint?: string,
)}
  <div class="grid gap-1">
    <p {id} class="text-xs font-medium">{label}</p>
    <div role="group" aria-labelledby={id} class="flex min-w-0 flex-wrap items-center gap-2">
      <code
        class="min-w-0 flex-1 overflow-x-auto rounded bg-muted px-2 py-1.5 font-mono text-xs break-all"
        translate="no"
        data-testid={urlTestId}
      >
        {url}
      </code>
      <CopyButton
        text={url}
        label={m.account_dav_tokens_copy_url()}
        testId={copyTestId}
        onCopied={() => {
          problem = '';
        }}
        onFailed={copyFailed}
      />
    </div>
    {#if hint}
      <p class="text-xs text-muted-foreground">{hint}</p>
    {/if}
  </div>
{/snippet}

<section class="grid gap-3 border-t pt-4" aria-labelledby="{uid}-title" data-testid="dav-tokens">
  <div class="flex min-h-8 items-center gap-3 roomy:min-h-touch">
    <div class="grid min-w-0 flex-1 gap-0.5">
      <h3 id="{uid}-title" class="font-medium">{m.account_dav_tokens_title()}</h3>
      <p class="text-xs text-muted-foreground">{m.account_dav_tokens_hint()}</p>
    </div>
    <Button
      bind:ref={toggle}
      variant="outline"
      class="roomy:min-h-touch"
      aria-expanded={open}
      data-testid="dav-token-new"
      onclick={() => {
        if (issued && !copied) ask('leave');
        else toggleForm();
      }}
    >
      {open ? m.shared_cancel() : m.account_dav_tokens_new()}
    </Button>
  </div>

  {#if hasOwnSpace}
    <div class="grid gap-2">
      {@render davUrlRow(
        `${uid}-personal-url`,
        m.account_dav_tokens_url(),
        personalUrl,
        'dav-personal-url',
        'dav-personal-url-copy',
      )}
      {@render davUrlRow(
        `${uid}-personal-vault-url`,
        m.account_dav_tokens_vault_url(),
        personalVaultUrl,
        'dav-personal-vault-url',
        'dav-personal-vault-url-copy',
        m.account_dav_tokens_vault_hint(),
      )}
    </div>
  {/if}

  <p class="text-sm text-muted-foreground empty:hidden" role="status">{status}</p>
  <p class="text-sm text-destructive empty:hidden" role="alert">{problem}</p>

  {#if open}
    <DavTokenForm {workspaces} {hasOwnSpace} issue={submitIssue} onIssued={made} />
  {/if}

  {#if issued}
    <div
      {@attach focusOnShow}
      tabindex="-1"
      class="grid gap-2 rounded-md border p-3 outline-none"
      data-testid="dav-token-issued"
    >
      {#if issued.davToken.scopes.includes('dav')}
        {@render davUrlRow(
          `${uid}-issued-url`,
          m.account_dav_tokens_url(),
          issuedUrl,
          'dav-token-url',
          'dav-token-copy-url',
        )}
        {@render davUrlRow(
          `${uid}-issued-vault-url`,
          m.account_dav_tokens_vault_url(),
          issuedVaultUrl,
          'dav-token-vault-url',
          'dav-token-copy-vault-url',
          m.account_dav_tokens_vault_hint(),
        )}
      {/if}
      <p id="{uid}-secret" class="text-sm font-medium">{m.account_dav_tokens_secret()}</p>
      <div
        role="group"
        aria-labelledby="{uid}-secret"
        class="flex min-w-0 flex-wrap items-center gap-2"
      >
        <code
          class="min-w-0 flex-1 overflow-x-auto rounded bg-muted p-2 font-mono text-xs break-all"
          translate="no"
          data-testid="dav-token-raw"
        >
          {issued.token}
        </code>
        <CopyButton
          variant="default"
          text={issued.token}
          label={m.account_api_tokens_copy_token()}
          testId="dav-token-copy-secret"
          onCopied={() => {
            problem = '';
            copied = true;
          }}
          onFailed={copyFailed}
        />
      </div>
      <p class="text-xs text-muted-foreground">{m.account_dav_tokens_basic_hint()}</p>
      <Button variant="outline" class="justify-self-start roomy:min-h-touch" onclick={done}>
        {m.account_api_tokens_done()}
      </Button>
    </div>
  {/if}

  {#if unread}
    <div class="flex min-h-8 items-center gap-3 roomy:min-h-touch">
      <p class="min-w-0 flex-1 text-sm" role="alert">{m.app_problem_load()}</p>
      <Button variant="outline" class="roomy:min-h-touch" onclick={() => void load()}>
        {m.app_retry()}
      </Button>
    </div>
  {:else if tokens === undefined}
    <p class="text-sm text-muted-foreground">{m.app_loading()}</p>
  {:else if tokens.length === 0}
    <p class="text-sm text-muted-foreground">{m.account_dav_tokens_none()}</p>
  {:else}
    <ul class="grid gap-2">
      {#each tokens as token (token.id)}
        <li class="flex min-h-8 items-center gap-3 roomy:min-h-touch" data-testid="dav-token">
          <span class="grid min-w-0 flex-1">
            <span class="truncate">{token.name}</span>
            <span class="truncate text-xs text-muted-foreground">
              {davScopesLabel(token.scopes, token.access)} · {where(token)}
            </span>
            <span class="truncate text-xs text-muted-foreground">
              <span translate="no">{token.tokenPrefix}…</span> ·
              {#if token.expiresAt !== undefined}
                {m.account_api_tokens_expires({ date: dates.format(token.expiresAt) })} ·
              {:else}
                {m.account_dav_tokens_no_expiry()} ·
              {/if}
              {lastUsedLabel(token)}
            </span>
          </span>
          <Button
            variant="outline"
            class="roomy:min-h-touch"
            aria-label="{m.account_api_tokens_revoke()}: {token.name}"
            onclick={() => {
              ask({ end: token });
            }}
          >
            {m.account_api_tokens_revoke()}
          </Button>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<ConfirmDialog
  bind:open={asking}
  title={asked === 'leave'
    ? m.account_api_tokens_leave_title()
    : m.account_dav_tokens_revoke_title({ name: asked?.end.name ?? '' })}
  description={asked === 'leave'
    ? m.account_api_tokens_leave_info()
    : m.account_dav_tokens_revoke_info()}
  confirmLabel={asked === 'leave' ? m.account_dav_tokens_new() : m.account_api_tokens_revoke()}
  destructive={asked !== 'leave'}
  focusAfter={() => toggle}
  onConfirm={() => {
    if (asked === 'leave') toggleForm();
    else if (asked) void end(asked.end);
  }}
/>
