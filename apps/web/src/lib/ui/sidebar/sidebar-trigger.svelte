<!-- fvoci: the label is a translated message, not fixed English. -->
<script lang="ts">
	import { m } from "$lib/i18n/paraglide/messages.js";
	import PanelLeftIcon from '@lucide/svelte/icons/panel-left';
	import { Button } from "$lib/ui/button/index.js";
	import * as Tooltip from "$lib/ui/tooltip/index.js";
	import { cn } from "$lib/utils.js";
	import { useSidebar } from "./context.svelte.js";
	import type { ComponentProps } from "svelte";

	let {
		ref = $bindable(null),
		class: className,
		onclick,
		...restProps
	}: ComponentProps<typeof Button> & {
		onclick?: (e: MouseEvent) => void;
	} = $props();

	const sidebar = useSidebar();
</script>

<Tooltip.Tip text={m.ui_toggle_sidebar()} disabled={Boolean(restProps.disabled)}>
	{#snippet child({ props: tipProps })}
		<Button
			bind:ref
			data-sidebar="trigger"
			data-slot="sidebar-trigger"
			variant="ghost"
			size="icon-sm"
			class={cn(className)}
			type="button"
			{...Tooltip.mergeTipProps(tipProps, restProps, {
				onclick: (e: MouseEvent) => {
					onclick?.(e);
					sidebar.toggle();
				},
			})}
		>
			<PanelLeftIcon class="cn-rtl-flip" />
			<span class="sr-only">{m.ui_toggle_sidebar()}</span>
		</Button>
	{/snippet}
</Tooltip.Tip>
