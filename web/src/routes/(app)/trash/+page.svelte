<script lang="ts">
	import { api, errorText } from '#lib/api/client.js';
	import type { components } from '#lib/api/schema.js';
	import Icon from '#lib/components/Icon.svelte';
	import { lib } from '#lib/library.svelte.js';
	import { onMount } from 'svelte';

	let items = $state<components['schemas']['TrashedMeme'][]>([]);
	let loaded = $state(false);

	async function load() {
		const { data } = await api.GET('/api/v1/trash');
		items = data ?? [];
		loaded = true;
	}
	onMount(load);

	async function restore(id: string) {
		const { error } = await api.POST('/api/v1/trash/{id}/restore', { params: { path: { id } } });
		if (error) return lib.toast(errorText(error));
		lib.toast('Restored');
		lib.changed();
		load();
	}

	async function purge(id: string) {
		if (!confirm('Delete this meme for good? This can’t be undone.')) return;
		const { error } = await api.DELETE('/api/v1/trash/{id}', { params: { path: { id } } });
		if (error) return lib.toast(errorText(error));
		load();
	}

	async function empty() {
		if (!confirm(`Delete all ${items.length} memes in the trash for good?`)) return;
		const { data, error } = await api.DELETE('/api/v1/trash');
		if (error) return lib.toast(errorText(error));
		lib.toast(`Deleted ${data?.purged ?? 0}`);
		load();
	}

	const days = (at: number) => Math.max(0, Math.ceil((at * 1000 - Date.now()) / 86400000));
</script>

<header class="top-bar">
	<button class="icon-btn menu-btn" aria-label="Menu" onclick={() => (lib.drawerOpen = true)}><Icon name="menu" /></button>
	<h1 class="title-large">Trash</h1>
	<span class="spacer"></span>
	{#if items.length}<button class="btn btn-text" onclick={empty}>Empty trash</button>{/if}
</header>

<main>
	{#if loaded && !items.length}
		<p class="body-medium muted">The trash is empty.</p>
	{/if}
	<ul>
		{#each items as m (m.id)}
			<li>
				<img src="{m.thumb_url}?w=160" alt="" width="64" height="64" loading="lazy" />
				<div class="text">
					<span class="title-medium">{m.title}</span>
					<span class="body-medium muted">
						{m.restorable ? `Deleted for good in ${days(m.purge_at)} days` : 'File deleted outside memeity'}
					</span>
				</div>
				{#if m.restorable}
					<button class="icon-btn" aria-label="Restore {m.title}" title="Restore" onclick={() => restore(m.id)}><Icon name="restore" /></button>
				{/if}
				<button class="icon-btn" aria-label="Delete {m.title} for good" title="Delete for good" onclick={() => purge(m.id)}><Icon name="delete" /></button>
			</li>
		{/each}
	</ul>
</main>

<style>
	main {
		padding: 0 16px 32px;
		max-width: 840px;
	}
	.spacer {
		flex: 1;
	}
	.muted {
		color: var(--md-sys-color-on-surface-variant);
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	li {
		display: flex;
		align-items: center;
		gap: 16px;
		min-height: 80px;
		border-bottom: 1px solid var(--md-sys-color-outline-variant);
	}
	img {
		width: 64px;
		height: 64px;
		object-fit: cover;
		border-radius: var(--md-sys-shape-corner-small);
		background: var(--md-sys-color-surface-container);
	}
	.text {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}
	.text span {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
