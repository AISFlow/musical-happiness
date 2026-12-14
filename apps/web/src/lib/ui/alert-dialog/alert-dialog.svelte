<!-- fvoci: tracks the opener for `open`-bound alert dialogs (`provideDialogFocus`), so focus returns reliably when opened without `AlertDialog.Trigger`. -->
<script lang="ts">
	import { AlertDialog as AlertDialogPrimitive } from "bits-ui";
	import { provideDialogFocus } from "$lib/layout/dialog-focus.svelte.ts";

	let { open = $bindable(false), ...restProps }: AlertDialogPrimitive.RootProps = $props();

	provideDialogFocus(() => open);
</script>

<AlertDialogPrimitive.Root bind:open {...restProps} />
