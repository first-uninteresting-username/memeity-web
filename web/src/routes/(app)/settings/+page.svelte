<script lang="ts">
	import { api, errorText } from '#lib/api/client.js';
	import type { components } from '#lib/api/schema.js';
	import TopBar from '#lib/components/TopBar.svelte';
	import { lib } from '#lib/library.svelte.js';
	import { Button, Dialog, Divider, ListItem, SelectOutlined, TextFieldOutlined } from 'm3-svelte';
	import { onMount } from 'svelte';

	type Settings = components['schemas']['Settings'];
	type Token = components['schemas']['ApiToken'];
	type Share = components['schemas']['Share'];
	type Report = components['schemas']['ImportReport'];

	let settings = $state<Settings | null>(null);
	let tokens = $state<Token[]>([]);
	let tokenName = $state('');
	let created = $state<string | null>(null);
	let rescanning = $state(false);
	let revoking = $state<Token | null>(null);
	let revokeOpen = $state(false);
	let shares = $state<Share[]>([]);
	let importing = $state(false);
	let report = $state<Report | null>(null);
	let importFile: HTMLInputElement;

	const sorts = [
		{ text: 'Newest first', value: 'newest' },
		{ text: 'Oldest first', value: 'oldest' },
		{ text: 'Most copied', value: 'most_copied' },
		{ text: 'Title', value: 'title' },
		{ text: 'Shuffled', value: 'random' }
	];

	onMount(async () => {
		const [s, t, sh] = await Promise.all([
			api.GET('/api/v1/settings'),
			api.GET('/api/v1/auth/tokens'),
			api.GET('/api/v1/shares')
		]);
		settings = s.data ?? null;
		tokens = t.data ?? [];
		shares = sh.data ?? [];
	});

	async function importZip(e: Event) {
		const input = e.target as HTMLInputElement;
		const f = input.files?.[0];
		input.value = '';
		if (!f) return;
		importing = true;
		report = null;
		const form = new FormData();
		form.append('file', f, f.name);
		const { data, error } = await api.POST('/api/v1/import', { body: {} as never, bodySerializer: () => form });
		importing = false;
		if (error || !data) return lib.toast(errorText(error));
		report = data;
		lib.changed();
		await lib.refresh();
	}

	async function revokeShare(token: string) {
		const { error } = await api.DELETE('/api/v1/shares/{token}', { params: { path: { token } } });
		if (error) return lib.toast(errorText(error));
		shares = shares.filter((s) => s.token !== token);
	}

	const absolute = (url: string) => (url.startsWith('/') ? location.origin + url : url);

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

	async function revoke() {
		const t = revoking;
		revokeOpen = false;
		if (!t) return;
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

<TopBar><h1 class="title-large">Settings</h1></TopBar>

<main>
	{#if settings}
		<section>
			<h2 class="title-medium">Library</h2>
			<div class="setting">
				<span>Order of the library</span>
				<SelectOutlined
					label="Default order"
					options={sorts}
					value={settings.default_sort}
					onchange={(e) => update({ default_sort: (e.target as HTMLSelectElement).value as Settings['default_sort'] })}
				/>
			</div>
			<div class="setting">
				<span>Keep deleted memes for</span>
				<div class="days">
					<TextFieldOutlined
						label="Days"
						type="number"
						min="1"
						max="3650"
						value={String(settings.trash_retention_days)}
						onchange={(e) => update({ trash_retention_days: Number((e.target as HTMLInputElement).value) })}
					/>
				</div>
			</div>
			<div class="setting">
				<span>Check the library folder for changes made outside memeity</span>
				<Button variant="tonal" disabled={rescanning} onclick={rescan}>{rescanning ? 'Scanning…' : 'Rescan'}</Button>
			</div>
		</section>
	{/if}

	<section>
		<h2 class="title-medium">Export and import</h2>
		<p class="body-medium muted">
			An export is one zip with every meme (in its folders), tags, text, notes, editor documents and templates. The trash
			isn’t included. Importing one adds what’s missing; memes you already have stay as they are.
		</p>
		<div class="row">
			<Button variant="tonal" href="/api/v1/export" download>Export library</Button>
			<Button variant="outlined" disabled={importing} onclick={() => importFile.click()}>
				{importing ? 'Importing…' : 'Import an export'}
			</Button>
		</div>
		{#if report}
			<div class="created" role="status">
				<p class="body-medium">
					Imported {report.memes_created} new memes ({report.memes_existing} you already had), {report.folders_created} folders,
					{report.tags_created} tags, {report.templates} templates and {report.documents} documents.
				</p>
				{#if report.errors.length}
					<p class="body-medium">Not imported:</p>
					<ul class="errors">
						{#each report.errors as e, i (i)}<li class="body-small">{e}</li>{/each}
					</ul>
				{/if}
			</div>
		{/if}
		<input bind:this={importFile} class="visually-hidden" type="file" accept=".zip,application/zip" onchange={importZip} />
	</section>

	<section>
		<h2 class="title-medium">Share links</h2>
		{#if shares.length}
			<ul>
				{#each shares as s (s.token)}
					<ListItem headline={absolute(s.url)} supporting="Expires {new Date(s.expires_at * 1000).toLocaleString()}">
						{#snippet trailing()}
							<Button variant="text" onclick={() => revokeShare(s.token)}>Revoke</Button>
						{/snippet}
					</ListItem>
					<Divider />
				{/each}
			</ul>
		{:else}
			<p class="body-medium muted">No active links. Share a meme from its details.</p>
		{/if}
	</section>

	<section>
		<h2 class="title-medium">API tokens</h2>
		<p class="body-medium muted">
			For scripts and agents: send <code>Authorization: Bearer &lt;token&gt;</code>. Tokens have full access.
			See the <a href="/api/docs">API docs</a>.
		</p>
		<form class="row" onsubmit={createToken}>
			<div class="grow">
				<TextFieldOutlined label="Token name, e.g. laptop scripts" bind:value={tokenName} required />
			</div>
			<Button variant="filled" disabled={!tokenName.trim()}>Create</Button>
		</form>
		{#if created}
			<div class="created" role="status">
				<p class="body-medium">Copy this token now. It won’t be shown again.</p>
				<code>{created}</code>
				<div>
					<Button variant="text" onclick={() => navigator.clipboard.writeText(created ?? '').then(() => lib.toast('Copied'))}>Copy token</Button>
				</div>
			</div>
		{/if}
		<ul>
			{#each tokens as t (t.id)}
				<ListItem headline={t.name} supporting="Created {date(t.created_at)} · last used {date(t.last_used_at)}">
					{#snippet trailing()}
						<Button variant="text" onclick={() => ((revoking = t), (revokeOpen = true))}>Revoke</Button>
					{/snippet}
				</ListItem>
				<Divider />
			{/each}
		</ul>
	</section>
</main>

<Dialog headline="Revoke “{revoking?.name}”?" bind:open={revokeOpen}>
	Scripts using this token stop working.
	{#snippet buttons()}
		<Button variant="text" onclick={() => (revokeOpen = false)}>Cancel</Button>
		<Button variant="text" onclick={revoke}>Revoke</Button>
	{/snippet}
</Dialog>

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
	.setting {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 16px;
		min-height: 56px;
		@apply --m3-body-medium;
	}
	.days {
		width: 120px;
		display: flex;
		flex-direction: column;
	}
	.days > :global(.m3-container) {
		min-width: 0;
	}
	.row {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.grow {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}
	.created {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 12px 16px;
		border-radius: var(--m3-shape-medium);
		background: var(--m3c-primary-container);
		color: var(--m3c-on-primary-container);
	}
	.created p {
		margin: 0;
	}
	code {
		word-break: break-all;
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	ul :global(.headline) {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	ul :global(.body) {
		min-width: 0;
	}
	.errors {
		list-style: disc;
		padding-left: 20px;
	}
</style>
