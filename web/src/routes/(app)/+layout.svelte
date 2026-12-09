<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api, errorText } from '#lib/api/client.js';
	import { icons } from '#lib/icons.js';
	import { lib, type Folder } from '#lib/library.svelte.js';
	import { Button, Dialog, Icon, LinearProgress, Snackbar, TextFieldOutlined } from 'm3-svelte';
	import { onMount } from 'svelte';

	let { children } = $props();
	let ready = $state(false);

	onMount(async () => {
		const { data } = await api.GET('/api/v1/auth/session');
		if (!data?.authenticated) return goto('/login');
		await lib.refresh();
		ready = true;
		lib.watchJobs();
	});

	const params = $derived(page.url.searchParams);
	const onLibrary = $derived(page.url.pathname === '/');
	const isActive = (key: string, value: string | null) =>
		onLibrary && (value === null ? !params.get(key) : params.get(key) === value);
	const allActive = $derived(onLibrary && !params.get('folder') && !params.get('tag') && !params.get('fav'));

	function children_of(parent: string | null): Folder[] {
		return lib.folders.filter((f) => (f.parent_id ?? null) === parent);
	}

	// New folder dialog: created inside the folder being viewed.
	let folderOpen = $state(false);
	let folderName = $state('');
	async function newFolder(e: SubmitEvent) {
		e.preventDefault();
		const name = folderName.trim();
		if (!name) return;
		const parent = params.get('folder');
		const { data, error } = await api.POST('/api/v1/folders', {
			body: { name, parent_id: onLibrary && parent && parent !== 'root' ? parent : null }
		});
		if (error || !data) return lib.toast(errorText(error));
		folderOpen = false;
		folderName = '';
		await lib.refresh();
		goto(`/?folder=${data.id}`);
	}

	async function newMeme() {
		nav();
		const { data, error } = await api.POST('/api/v1/documents', { body: { width: 1080, height: 1080 } });
		if (error || !data) return lib.toast(errorText(error));
		goto(`/edit/${data.id}`);
	}

	async function logout() {
		await api.POST('/api/v1/auth/logout');
		goto('/login');
	}

	function nav() {
		lib.drawerOpen = false;
	}
</script>

{#snippet tree(parent: string | null, depth: number)}
	{#each children_of(parent) as f (f.id)}
		<a
			class="nav-item m3-layer"
			class:active={isActive('folder', f.id)}
			style:padding-left="{16 + depth * 16}px"
			href="/?folder={f.id}"
			onclick={nav}
		>
			<Icon icon={icons.folder} />
			<span class="label">{f.name}</span>
			{#if f.meme_count}<span class="badge">{f.meme_count}</span>{/if}
		</a>
		{@render tree(f.id, depth + 1)}
	{/each}
{/snippet}

{#if ready}
	<div class="shell">
		{#if lib.drawerOpen}
			<button class="scrim" aria-label="Close menu" onclick={() => (lib.drawerOpen = false)}></button>
		{/if}
		<nav class="drawer" class:open={lib.drawerOpen} aria-label="Library">
			<div class="title-large brand">memeity</div>
			<a class="nav-item m3-layer" class:active={allActive} href="/" onclick={nav}>
				<Icon icon={icons.library} /><span class="label">All memes</span>
			</a>
			<a class="nav-item m3-layer" class:active={isActive('fav', '1')} href="/?fav=1" onclick={nav}>
				<Icon icon={icons.star} /><span class="label">Favorites</span>
			</a>
			<button class="nav-item m3-layer" onclick={newMeme}>
				<Icon icon={icons.newImage} /><span class="label">New meme</span>
			</button>
			<a class="nav-item m3-layer" class:active={page.url.pathname.startsWith('/templates')} href="/templates" onclick={nav}>
				<Icon icon={icons.template} /><span class="label">Templates</span>
			</a>

			<div class="section">
				<span class="title-small">Folders</span>
				<Button variant="text" iconType="full" aria-label="New folder" title="New folder" onclick={() => (folderOpen = true)}>
					<Icon icon={icons.newFolder} />
				</Button>
			</div>
			{@render tree(null, 0)}

			{#if lib.tags.length}
				<div class="section"><span class="title-small">Tags</span></div>
				{#each lib.tags as t (t.id)}
					<a class="nav-item m3-layer" class:active={isActive('tag', t.id)} href="/?tag={t.id}" onclick={nav}>
						<span class="dot" style:background={t.color}></span>
						<span class="label">{t.name}</span>
						{#if t.meme_count}<span class="badge">{t.meme_count}</span>{/if}
					</a>
				{/each}
			{/if}

			<div class="divider"></div>
			{#if lib.ocrPending}
				{@const done = lib.ocrBatch - lib.ocrPending}
				<div class="ocr-status" role="status">
					<span class="body-medium">Reading text · {lib.ocrPending} left</span>
					<LinearProgress percent={lib.ocrBatch ? (100 * done) / lib.ocrBatch : 0} title="Reading text" />
				</div>
			{/if}
			<a class="nav-item m3-layer" class:active={page.url.pathname === '/trash'} href="/trash" onclick={nav}>
				<Icon icon={icons.delete} /><span class="label">Trash</span>
			</a>
			<a class="nav-item m3-layer" class:active={page.url.pathname === '/settings'} href="/settings" onclick={nav}>
				<Icon icon={icons.settings} /><span class="label">Settings</span>
			</a>
			<a class="nav-item m3-layer" href="/api/docs" target="_blank" rel="noreferrer">
				<Icon icon={icons.code} /><span class="label">API docs</span>
			</a>
			<button class="nav-item m3-layer" onclick={logout}>
				<Icon icon={icons.logout} /><span class="label">Log out</span>
			</button>
		</nav>
		<div class="content">{@render children()}</div>
	</div>

	<Dialog headline="New folder" icon={icons.newFolder} bind:open={folderOpen}>
		<form id="new-folder" onsubmit={newFolder}>
			<TextFieldOutlined label="Name" bind:value={folderName} required />
		</form>
		{#snippet buttons()}
			<Button variant="text" onclick={() => (folderOpen = false)}>Cancel</Button>
			<Button form="new-folder" disabled={!folderName.trim()}>Create</Button>
		{/snippet}
	</Dialog>
{/if}

<Snackbar />

<style>
	.shell {
		min-height: 100dvh;
	}
	.drawer {
		position: fixed;
		inset: 0 auto 0 0;
		width: 300px;
		max-width: 85vw;
		padding: 12px;
		overflow-y: auto;
		background: var(--m3c-surface-container-low);
		border-radius: 0 var(--m3-shape-large) var(--m3-shape-large) 0;
		transform: translateX(-105%);
		transition: transform 200ms cubic-bezier(0.2, 0, 0, 1);
		z-index: 30;
		display: flex;
		flex-direction: column;
		gap: 2px;
	}
	.drawer.open {
		transform: none;
	}
	.scrim {
		position: fixed;
		inset: 0;
		border: 0;
		background: rgb(0 0 0 / 0.32);
		z-index: 29;
	}
	.brand {
		padding: 16px 16px 12px;
	}
	.nav-item {
		display: flex;
		align-items: center;
		gap: 12px;
		min-height: 48px;
		padding: 0 16px;
		border: 0;
		border-radius: var(--m3-shape-full);
		background: transparent;
		color: var(--m3c-on-surface-variant);
		@apply --m3-label-large;
		text-decoration: none;
		cursor: pointer;
		text-align: left;
		flex-shrink: 0;
	}
	.nav-item.active {
		background: var(--m3c-secondary-container);
		color: var(--m3c-on-secondary-container);
	}
	.label {
		flex: 1;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.badge {
		@apply --m3-label-medium;
	}
	.dot {
		width: 12px;
		height: 12px;
		margin: 0 6px;
		border-radius: 50%;
		flex-shrink: 0;
	}
	.section {
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 16px 8px 4px 16px;
		color: var(--m3c-on-surface-variant);
	}
	.ocr-status {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 8px 16px 12px;
		color: var(--m3c-on-surface-variant);
	}
	.divider {
		height: 1px;
		margin: 8px 16px;
		background: var(--m3c-outline-variant);
	}
	@media (min-width: 840px) {
		.drawer {
			transform: none;
			border-radius: 0;
		}
		.scrim {
			display: none;
		}
		.content {
			margin-left: 300px;
		}
	}
</style>
