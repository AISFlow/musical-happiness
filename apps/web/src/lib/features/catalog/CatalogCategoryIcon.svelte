<!--
  A catalog's visual mark: custom user-supplied icon text when non-empty,
  otherwise the crisp Lucide SVG icon for its category.
-->
<script lang="ts">
  import BookOpenIcon from '@lucide/svelte/icons/book-open';
  import CoffeeIcon from '@lucide/svelte/icons/coffee';
  import FilmIcon from '@lucide/svelte/icons/film';
  import ImageIcon from '@lucide/svelte/icons/image';
  import StarIcon from '@lucide/svelte/icons/star';
  import UtensilsIcon from '@lucide/svelte/icons/utensils';

  import type { CatalogCategory } from '$lib/state/catalog-types.ts';

  interface Props {
    category: CatalogCategory;
    icon?: string | undefined;
    class?: string | undefined;
  }

  let { category, icon = '', class: className = 'size-4 shrink-0' }: Props = $props();

  const CATEGORY_ICON: Record<CatalogCategory, typeof StarIcon> = {
    dining: UtensilsIcon,
    cafe_drink: CoffeeIcon,
    book: BookOpenIcon,
    film: FilmIcon,
    exhibition: ImageIcon,
    other: StarIcon,
  };

  const customIcon = $derived(icon.trim());
  const FallbackIcon = $derived(CATEGORY_ICON[category]);
</script>

{#if customIcon}
  <span aria-hidden="true">{customIcon}</span>
{:else}
  <FallbackIcon class={className} aria-hidden="true" />
{/if}
