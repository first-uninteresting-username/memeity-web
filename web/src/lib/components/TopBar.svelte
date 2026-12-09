<script lang="ts">
	// M3 small top app bar: the menu button (narrow screens only) plus the page's content.
	import { icons } from '#lib/icons.js';
	import { lib } from '#lib/library.svelte.js';
	import { Button, Icon } from 'm3-svelte';
	import type { Snippet } from 'svelte';

	let { children }: { children: Snippet } = $props();
</script>

<header class="top-bar">
	<span class="menu-btn">
		<Button variant="text" iconType="full" aria-label="Menu" onclick={() => (lib.drawerOpen = true)}>
			<Icon icon={icons.menu} />
		</Button>
	</span>
	{@render children()}
</header>
