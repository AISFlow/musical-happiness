<!-- fvoci: tracks the opener for `open`-bound sheets (`provideDialogFocus`), so drawers and bottom sheets restore focus on close. -->
<script lang="ts">
	import { Dialog as SheetPrimitive } from "bits-ui";
	import { provideDialogFocus } from "$lib/layout/dialog-focus.svelte.ts";

	let { open = $bindable(false), ...restProps }: SheetPrimitive.RootProps = $props();

	provideDialogFocus(() => open);
</script>

<SheetPrimitive.Root bind:open {...restProps} />
