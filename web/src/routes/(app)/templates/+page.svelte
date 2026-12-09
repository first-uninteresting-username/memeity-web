<script lang="ts">
	// Templates: layered documents with slots. Pick one to fill it in and start a meme.
	import { api } from '#lib/api/client.js';
	import type { components } from '#lib/api/schema.js';
	import TopBar from '#lib/components/TopBar.svelte';
	import { onMount } from 'svelte';

	let items = $state<components['schemas']['TemplateSummary'][]>([]);
	let loaded = $state(false);

	onMount(async () => {
		const { data } = await api.GET('/api/v1/templates');
		items = data ?? [];
		loaded = true;
	});

	const slotText = (n: number) => (n === 0 ? 'No slots' : n === 1 ? '1 slot' : `${n} slots`);
</script>

<TopBar>
	<h1 class="title-large">Templates</h1>
</TopBar>

<main>
	{#if loaded && !items.length}
		<p class="body-medium muted empty">
			No templates yet. To make one, open a meme in the editor, give the layers to fill a slot name (in the
			layer’s settings), then use “Save as template”.
		</p>
	{/if}
	<div class="grid">
		{#each items as t (t.id)}
			<a class="card m3-layer" href="/templates/{t.id}">
				<img src="{t.thumb_url}?w=320" alt="" loading="lazy" style:aspect-ratio="{t.width} / {t.height}" />
				<span class="title-small name">{t.name}</span>
				<span class="body-small muted">{slotText(t.slots.length)}</span>
			</a>
		{/each}
	</div>
</main>

<style>
	main {
		padding: 0 16px 32px;
	}
	.empty {
		max-width: 60ch;
	}
	.grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(160px, 1fr));
		gap: 12px;
	}
	.card {
		display: flex;
		flex-direction: column;
		gap: 2px;
		padding: 8px 8px 12px;
		border-radius: var(--m3-shape-medium);
		background: var(--m3c-surface-container-low);
		color: var(--m3c-on-surface);
		text-decoration: none;
		min-width: 0;
	}
	img {
		display: block;
		width: 100%;
		max-height: 240px;
		object-fit: contain;
		margin-bottom: 6px;
		border-radius: var(--m3-shape-small);
		background: var(--m3c-surface-container);
	}
	.name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
