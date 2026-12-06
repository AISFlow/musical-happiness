<script lang="ts">
  import { startEmailChange } from './backend.ts';
  import { forgetFragmentToken } from '$lib/fragment-token.ts';
  import ConfirmEmailPage from '$lib/features/account/ConfirmEmailPage.svelte';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { Router } from './router.svelte.ts';

  const SCOPE = 'confirm-email';

  let { router }: { router: Router } = $props();
  const change = startEmailChange();
  const edu = $derived(
    router.fragment.token.length >= 0 &&
      typeof location !== 'undefined' &&
      new URLSearchParams(location.search).get('edu') === '1',
  );

  /** Completes the email change or EDU verification by the token; forgets it from `sessionStorage`. */
  async function confirm(token: string): Promise<void> {
    try {
      const api = await change;
      if (edu) await api.completeEdu(token);
      else await api.confirm(token);
      forgetFragmentToken(SCOPE);
    } catch (error) {
      if (
        isBackendError(error) &&
        (error.errors.some((entry) => entry.pointer === '/token') ||
          error.reason === 'edu_not_eligible' ||
          error.reason === 'edu_limit_reached')
      ) {
        forgetFragmentToken(SCOPE);
      }
      throw error;
    }
  }
</script>

{#key router.fragment}
  <ConfirmEmailPage
    token={router.fragment.token}
    mode={edu ? 'edu' : 'email'}
    {confirm}
    homeHref={router.href({})}
  />
{/key}
