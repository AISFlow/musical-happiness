import Content from "./tooltip-content.svelte";
import { mergeTipProps } from "./merge-tip-props.js";
import Portal from "./tooltip-portal.svelte";
import Provider from "./tooltip-provider.svelte";
import Tip from "./tooltip-tip.svelte";
import Trigger from "./tooltip-trigger.svelte";
import Root from "./tooltip.svelte";

export {
	Root,
	Trigger,
	Content,
	Provider,
	Portal,
	Tip,
	mergeTipProps,
	//
	Root as Tooltip,
	Content as TooltipContent,
	Trigger as TooltipTrigger,
	Provider as TooltipProvider,
	Portal as TooltipPortal,
	Tip as TooltipTip,
};
