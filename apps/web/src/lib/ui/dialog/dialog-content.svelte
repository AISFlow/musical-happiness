<!-- fvoci: the close label is a translated message; the dialog is centred inside the visible visual viewport (`--visual-top`, `--visual-height`), because iPhone Safari does not shrink the page for the on-screen keyboard and may pan `visualViewport.offsetTop`; and closing restores focus through `useDialogFocus`, for dialogs opened without a trigger. -->
<script lang="ts">
	import { Dialog as DialogPrimitive } from "bits-ui";
	import XIcon from '@lucide/svelte/icons/x';
	import { useDialogFocus } from "$lib/layout/dialog-focus.svelte.ts";
	import { Button } from "$lib/ui/button/index.js";
	import * as Tooltip from "$lib/ui/tooltip/index.js";
	import { cn, type WithoutChildrenOrChild } from "$lib/utils.js";
	import DialogOverlay from "./dialog-overlay.svelte";
	import DialogPortal from "./dialog-portal.svelte";
	import type { Snippet } from "svelte";
	import type { ComponentProps } from "svelte";
	import { m } from "$lib/i18n/paraglide/messages.js";

	let {
		ref = $bindable(null),
		class: className,
		portalProps,
		children,
		showCloseButton = true,
		onCloseAutoFocus,
		...restProps
	}: WithoutChildrenOrChild<DialogPrimitive.ContentProps> & {
		portalProps?: WithoutChildrenOrChild<ComponentProps<typeof DialogPortal>>;
		children: Snippet;
		showCloseButton?: boolean;
	} = $props();

	const dialogFocus = useDialogFocus();
	$effect(() => {
		dialogFocus?.bindSurface(ref);
	});
	const callerClass = $derived(cn(className));
	const isFullViewport = $derived(
		/\b(?:rounded-none|h-dvh)\b/.test(callerClass) ||
			callerClass.includes('h-[calc(100dvh-var(--keyboard))]') ||
			callerClass.includes('@container/card')
	);
</script>

<DialogPortal {...portalProps}>
	<DialogOverlay />
	<DialogPrimitive.Content
		bind:ref
		data-slot="dialog-content"
		onCloseAutoFocus={(event) => {
			onCloseAutoFocus?.(event);
			dialogFocus?.restore(event, ref);
		}}
		class={cn(
			"bg-popover text-popover-foreground data-open:animate-in data-closed:animate-out data-closed:fade-out-0 data-open:fade-in-0 data-closed:zoom-out-95 data-open:zoom-in-95 ring-foreground/10 grid max-w-[calc(100%_-_2rem)] gap-4 rounded-xl p-4 text-sm ring-1 duration-100 sm:max-w-md fixed top-[calc(var(--visual-top)+var(--visual-height)/2)] left-1/2 z-50 w-full -translate-x-1/2 -translate-y-1/2 outline-none",
			!isFullViewport &&
				"max-h-[calc(var(--visual-height)-2rem-var(--safe-top)-var(--safe-bottom))] overflow-y-auto",
			className
		)}
		{...restProps}
	>
		{@render children?.()}
		{#if showCloseButton}
			<DialogPrimitive.Close data-slot="dialog-close">
				{#snippet child({ props: closeProps })}
					<Tooltip.Tip text={m.ui_close()}>
						{#snippet child({ props: tipProps })}
							<Button
								variant="ghost"
								class="absolute top-2 right-2 roomy:size-touch"
								size="icon-sm"
								{...Tooltip.mergeTipProps(tipProps, closeProps)}
							>
								<XIcon aria-hidden="true" />
								<span class="sr-only">{m.ui_close()}</span>
							</Button>
						{/snippet}
					</Tooltip.Tip>
				{/snippet}
			</DialogPrimitive.Close>
		{/if}
	</DialogPrimitive.Content>
</DialogPortal>
