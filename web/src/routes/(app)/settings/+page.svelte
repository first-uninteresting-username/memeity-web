<script lang="ts">
	import { api, errorText } from '#lib/api/client.js';
	import type { components } from '#lib/api/schema.js';
	import Icon from '#lib/components/Icon.svelte';
	import { lib } from '#lib/library.svelte.js';
	import { onMount } from 'svelte';

	type Settings = components['schemas']['Settings'];
	type Token = components['schemas']['ApiToken'];

	let settings = $state<Settings | null>(null);
	let tokens = $state<Token[]>([]);
	let tokenName = $state('');
	let created = $state<string | null>(null);
	let rescanning = $state(false);

	onMount(async () => {
		const [s, t] = await Promise.all([api.GET('/api/v1/settings'), api.GET('/api/v1/auth/tokens')]);
		settings = s.data ?? null;
		tokens = t.data ?? [];
	});

	async function update(patch: components['schemas']['SettingsPatch']) {
		const { data, error } = await api.PATCH('/api/v1/settings', { body: patch });
		if (error || !data) return lib.toast(errorText(error));
		settings = data;
		lib.toast('Saved');
		lib.changed();
	}

	async function createToken(e: SubmitEvent) {
		e.preventDefault();
		const { data, error } = await api.POST('/api/v1/auth/tokens', { body: { name: tokenName } });
		if (error || !data) return lib.toast(errorText(error));
		created = data.token;
		tokenName = '';
		tokens = [data, ...tokens];
	}

	async function revoke(t: Token) {
		if (!confirm(`Revoke “${t.name}”? Scripts using it stop working.`)) return;
		const { error } = await api.DELETE('/api/v1/auth/tokens/{id}', { params: { path: { id: t.id } } });
		if (error) return lib.toast(errorText(error));
		tokens = tokens.filter((x) => x.id !== t.id);
	}

	async function rescan() {
		rescanning = true;
		const { data, error } = await api.POST('/api/v1/library/rescan');
		rescanning = false;
		if (error || !data) return lib.toast(errorText(error));
		lib.toast(`Rescanned: ${data.added} added, ${data.moved} moved, ${data.missing} missing`);
		lib.changed();
	}

	const date = (s: number | null | undefined) => (s ? new Date(s * 1000).toLocaleDateString() : 'never');
</script>

<header class="top-bar">
	<button class="icon-btn menu-btn" aria-label="Menu" onclick={() => (lib.drawerOpen = true)}><Icon name="menu" /></button>
	<h1 class="title-large">Settings</h1>
</header>

<main>
	{#if settings}
		<section>
			<h2 class="title-medium">Library</h2>
			<label class="setting">
				<span>Default order</span>
				<select class="select" value={settings.default_sort} onchange={(e) => update({ default_sort: (e.target as HTMLSelectElement).value as Settings['default_sort'] })}>
					<option value="newest">Newest first</option>
					<option value="oldest">Oldest first</option>
					<option value="most_copied">Most copied</option>
					<option value="title">Title</option>
				</select>
			</label>
			<label class="setting">
				<span>Keep deleted memes for (days)</span>
				<input
					class="select"
					type="number"
					min="1"
					max="3650"
					value={settings.trash_retention_days}
					onchange={(e) => update({ trash_retention_days: Number((e.target as HTMLInputElement).value) })}
				/>
			</label>
			<div class="setting">
				<span>Check the library folder for changes made outside memeity</span>
				<button class="btn btn-tonal" disabled={rescanning} onclick={rescan}>{rescanning ? 'Scanning…' : 'Rescan'}</button>
			</div>
		</section>
	{/if}

	<section>
		<h2 class="title-medium">API tokens</h2>
		<p class="body-medium muted">
			For scripts and agents: send <code>Authorization: Bearer &lt;token&gt;</code>. Tokens have full access.
			See the <a href="/api/docs">API docs</a>.
		</p>
		<form class="row" onsubmit={createToken}>
			<input class="select grow" aria-label="Token name" placeholder="Name, e.g. laptop scripts" bind:value={tokenName} required />
			<button class="btn btn-filled" disabled={!tokenName.trim()}>Create</button>
		</form>
		{#if created}
			<div class="created" role="status">
				<p class="body-medium">Copy this token now. It won’t be shown again.</p>
				<code>{created}</code>
				<button class="btn btn-text" onclick={() => navigator.clipboard.writeText(created ?? '').then(() => lib.toast('Copied'))}>Copy token</button>
			</div>
		{/if}
		<ul>
			{#each tokens as t (t.id)}
				<li>
					<div class="grow">
						<div class="title-medium">{t.name}</div>
						<div class="body-medium muted">Created {date(t.created_at)} · last used {date(t.last_used_at)}</div>
					</div>
					<button class="btn btn-text" onclick={() => revoke(t)}>Revoke</button>
				</li>
			{/each}
		</ul>
	</section>
</main>

<style>
	main {
		padding: 0 16px 32px;
		max-width: 720px;
		display: flex;
		flex-direction: column;
		gap: 32px;
	}
	section {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}
	h2 {
		margin: 0;
	}
	.muted {
		color: var(--md-sys-color-on-surface-variant);
		margin: 0;
	}
	.setting {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 16px;
		min-height: 56px;
		font-size: 14px;
	}
	.setting input {
		width: 96px;
	}
	.row {
		display: flex;
		gap: 8px;
	}
	.grow {
		flex: 1;
		min-width: 0;
	}
	.created {
		padding: 12px 16px;
		border-radius: var(--md-sys-shape-corner-medium);
		background: var(--md-sys-color-primary-container);
		color: var(--md-sys-color-on-primary-container);
	}
	.created p {
		margin: 0 0 8px;
	}
	code {
		word-break: break-all;
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	li {
		display: flex;
		align-items: center;
		gap: 8px;
		min-height: 64px;
		border-bottom: 1px solid var(--md-sys-color-outline-variant);
	}
	a {
		color: var(--md-sys-color-primary);
	}
</style>
