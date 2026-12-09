<script lang="ts">
	import { api, errorText } from '#lib/api/client.js';
	import type { components } from '#lib/api/schema.js';
	import TopBar from '#lib/components/TopBar.svelte';
	import { icons } from '#lib/icons.js';
	import { lib } from '#lib/library.svelte.js';
	import { Button, Dialog, Divider, Icon, ListItem } from 'm3-svelte';
	import { onMount } from 'svelte';

	let items = $state<components['schemas']['TrashedMeme'][]>([]);
	let loaded = $state(false);
	// Confirmation before deleting for good: one meme, or everything (`'all'`).
	let confirming = $state<components['schemas']['TrashedMeme'] | 'all' | null>(null);
	let confirmOpen = $state(false);
	const ask = (what: typeof confirming) => ((confirming = what), (confirmOpen = true));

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

	async function confirmed() {
		confirmOpen = false;
		if (confirming === 'all') await empty();
		else if (confirming) await purge(confirming.id);
	}

	async function purge(id: string) {
		const { error } = await api.DELETE('/api/v1/trash/{id}', { params: { path: { id } } });
		if (error) return lib.toast(errorText(error));
		load();
	}

	async function empty() {
		const { data, error } = await api.DELETE('/api/v1/trash');
		if (error) return lib.toast(errorText(error));
		lib.toast(`Deleted ${data?.purged ?? 0}`);
		load();
	}

	const days = (at: number) => Math.max(0, Math.ceil((at * 1000 - Date.now()) / 86400000));
</script>

<TopBar>
	<h1 class="title-large">Trash</h1>
	<span class="spacer"></span>
	{#if items.length}<Button variant="text" onclick={() => ask('all')}>Empty trash</Button>{/if}
</TopBar>

<main>
	{#if loaded && !items.length}
		<p class="body-medium muted">The trash is empty.</p>
	{/if}
	<ul>
		{#each items as m (m.id)}
			<ListItem
				headline={m.title}
				supporting={m.restorable ? `Deleted for good in ${days(m.purge_at)} days` : 'File deleted outside memeity'}
				lines={2}
			>
				{#snippet leading()}
					<img src="{m.thumb_url}?w=160" alt="" width="56" height="56" loading="lazy" />
				{/snippet}
				{#snippet trailing()}
					<div class="actions">
						{#if m.restorable}
							<Button variant="text" iconType="full" aria-label="Restore {m.title}" title="Restore" onclick={() => restore(m.id)}>
								<Icon icon={icons.restore} />
							</Button>
						{/if}
						<Button variant="text" iconType="full" aria-label="Delete {m.title} for good" title="Delete for good" onclick={() => ask(m)}>
							<Icon icon={icons.deleteForever} />
						</Button>
					</div>
				{/snippet}
			</ListItem>
			<Divider />
		{/each}
	</ul>
</main>

<Dialog
	icon={icons.deleteForever}
	headline={confirming === 'all' ? `Delete all ${items.length} memes for good?` : 'Delete this meme for good?'}
	bind:open={confirmOpen}
>
	This can’t be undone.
	{#snippet buttons()}
		<Button variant="text" onclick={() => (confirmOpen = false)}>Cancel</Button>
		<Button variant="text" onclick={confirmed}>Delete</Button>
	{/snippet}
</Dialog>

<style>
	main {
		padding: 0 16px 32px;
		max-width: 840px;
	}
	.spacer {
		flex: 1;
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	ul :global(.body) {
		min-width: 0;
	}
	ul :global(.headline) {
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	img {
		display: block;
		width: 56px;
		height: 56px;
		object-fit: cover;
		border-radius: var(--m3-shape-small);
		background: var(--m3c-surface-container);
	}
	.actions {
		display: flex;
	}
</style>
