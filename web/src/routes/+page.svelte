<script lang="ts">
	import { goto } from '$app/navigation';
	import { api } from '#lib/api/client.js';
	import type { components } from '#lib/api/schema.js';
	import { onMount } from 'svelte';

	let info = $state<components['schemas']['Info'] | null>(null);

	onMount(async () => {
		const { data: session } = await api.GET('/api/v1/auth/session');
		if (!session?.authenticated) return goto('/login');
		const { data } = await api.GET('/api/v1/info');
		info = data ?? null;
	});

	async function logout() {
		await api.POST('/api/v1/auth/logout');
		goto('/login');
	}
</script>

{#if info}
	<header>
		<h1 class="title-large">memeity</h1>
		<button class="btn btn-text" onclick={logout}>Log out</button>
	</header>
	<main>
		<section class="empty">
			<p class="title-medium">Your library is empty</p>
			<p class="body-medium muted">Uploading and browsing memes arrive in the next milestone.</p>
		</section>
		<p class="body-medium muted">
			memeity {info.version} · API {info.api_version} ·
			<a href="/api/docs">API docs</a>
		</p>
	</main>
{/if}

<style>
	header {
		display: flex;
		align-items: center;
		justify-content: space-between;
		height: 64px;
		padding: 0 8px 0 16px;
		background: var(--md-sys-color-surface-container);
	}
	main {
		max-width: 960px;
		margin: 0 auto;
		padding: 16px;
		display: flex;
		flex-direction: column;
		gap: 16px;
	}
	.empty {
		padding: 48px 16px;
		text-align: center;
		border: 1px dashed var(--md-sys-color-outline-variant);
		border-radius: var(--md-sys-shape-corner-large);
	}
	.muted {
		color: var(--md-sys-color-on-surface-variant);
	}
	a {
		color: var(--md-sys-color-primary);
	}
</style>
