<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api } from '#lib/api/client.js';
	import Icon from '#lib/components/Icon.svelte';
	import { lib, type Folder } from '#lib/library.svelte.js';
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

	// Snackbar: hide 4 s after the latest message.
	let visible = $state(false);
	$effect(() => {
		if (!lib.message) return;
		visible = true;
		const t = setTimeout(() => (visible = false), 4000);
		return () => clearTimeout(t);
	});

	const params = $derived(page.url.searchParams);
	const onLibrary = $derived(page.url.pathname === '/');
	const isActive = (key: string, value: string | null) =>
		onLibrary && (value === null ? !params.get(key) : params.get(key) === value);
	const allActive = $derived(onLibrary && !params.get('folder') && !params.get('tag') && !params.get('fav'));

	function children_of(parent: string | null): Folder[] {
		return lib.folders.filter((f) => (f.parent_id ?? null) === parent);
	}

	async function newFolder() {
		const name = prompt('Folder name');
		if (!name?.trim()) return;
		const parent = params.get('folder');
		const { data, error } = await api.POST('/api/v1/folders', {
			body: { name, parent_id: onLibrary && parent && parent !== 'root' ? parent : null }
		});
		if (error) return lib.toast(error.detail);
		await lib.refresh();
		goto(`/?folder=${data!.id}`);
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
			class="nav-item"
			class:active={isActive('folder', f.id)}
			style:padding-left="{16 + depth * 16}px"
			href="/?folder={f.id}"
			onclick={nav}
		>
			<Icon name="folder" />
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
			<a class="nav-item" class:active={allActive} href="/" onclick={nav}>
				<Icon name="library" /><span class="label">All memes</span>
			</a>
			<a class="nav-item" class:active={isActive('fav', '1')} href="/?fav=1" onclick={nav}>
				<Icon name="star" /><span class="label">Favorites</span>
			</a>

			<div class="section">
				<span class="label-large">Folders</span>
				<button class="icon-btn" aria-label="New folder" title="New folder" onclick={newFolder}>
					<Icon name="newFolder" size={20} />
				</button>
			</div>
			{@render tree(null, 0)}

			{#if lib.tags.length}
				<div class="section"><span class="label-large">Tags</span></div>
				{#each lib.tags as t (t.id)}
					<a class="nav-item" class:active={isActive('tag', t.id)} href="/?tag={t.id}" onclick={nav}>
						<span class="dot" style:background={t.color}></span>
						<span class="label">{t.name}</span>
						{#if t.meme_count}<span class="badge">{t.meme_count}</span>{/if}
					</a>
				{/each}
			{/if}

			<div class="divider"></div>
			{#if lib.ocrPending}
				<div class="ocr-status body-medium" role="status">
					<span>Reading text · {lib.ocrPending} left</span>
					<span class="progress" aria-hidden="true"></span>
				</div>
			{/if}
			<a class="nav-item" class:active={page.url.pathname === '/trash'} href="/trash" onclick={nav}>
				<Icon name="delete" /><span class="label">Trash</span>
			</a>
			<a class="nav-item" class:active={page.url.pathname === '/settings'} href="/settings" onclick={nav}>
				<Icon name="settings" /><span class="label">Settings</span>
			</a>
			<a class="nav-item" href="/api/docs" target="_blank" rel="noreferrer">
				<Icon name="code" /><span class="label">API docs</span>
			</a>
			<button class="nav-item" onclick={logout}>
				<Icon name="logout" /><span class="label">Log out</span>
			</button>
		</nav>
		<div class="content">{@render children()}</div>
	</div>
{/if}

<div class="snackbar" class:visible role="status" aria-live="polite">{lib.message?.text ?? ''}</div>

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
		background: var(--md-sys-color-surface-container-low);
		border-radius: 0 var(--md-sys-shape-corner-large) var(--md-sys-shape-corner-large) 0;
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
		border-radius: var(--md-sys-shape-corner-full);
		background: transparent;
		color: var(--md-sys-color-on-surface-variant);
		font: inherit;
		font-size: 14px;
		font-weight: 500;
		text-decoration: none;
		cursor: pointer;
		text-align: left;
		flex-shrink: 0;
	}
	.nav-item:hover {
		background: color-mix(in srgb, var(--md-sys-color-on-surface) 8%, transparent);
	}
	.nav-item.active {
		background: var(--md-sys-color-secondary-container);
		color: var(--md-sys-color-on-secondary-container);
	}
	.label {
		flex: 1;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.badge {
		font-size: 12px;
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
		color: var(--md-sys-color-on-surface-variant);
	}
	.ocr-status {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 8px 16px 12px;
		color: var(--md-sys-color-on-surface-variant);
	}
	/* M3 indeterminate linear progress indicator. */
	.progress {
		position: relative;
		height: 4px;
		overflow: hidden;
		border-radius: 2px;
		background: var(--md-sys-color-secondary-container);
	}
	.progress::after {
		content: '';
		position: absolute;
		inset: 0 auto 0 0;
		width: 40%;
		border-radius: 2px;
		background: var(--md-sys-color-primary);
		animation: progress 1.6s cubic-bezier(0.4, 0, 0.2, 1) infinite;
	}
	@keyframes progress {
		from {
			transform: translateX(-100%);
		}
		to {
			transform: translateX(250%);
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.progress::after {
			animation: none;
			width: 100%;
			opacity: 0.5;
		}
	}
	.divider {
		height: 1px;
		margin: 8px 16px;
		background: var(--md-sys-color-outline-variant);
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
	.snackbar {
		position: fixed;
		left: 50%;
		bottom: 24px;
		transform: translate(-50%, calc(100% + 32px));
		visibility: hidden;
		max-width: min(560px, calc(100vw - 32px));
		padding: 14px 16px;
		border-radius: var(--md-sys-shape-corner-small);
		background: var(--md-sys-color-on-surface);
		color: var(--md-sys-color-surface);
		font-size: 14px;
		box-shadow: var(--md-sys-elevation-1);
		transition:
			transform 200ms,
			visibility 200ms;
		z-index: 50;
		pointer-events: none;
	}
	.snackbar.visible {
		transform: translate(-50%, 0);
		visibility: visible;
	}
</style>
