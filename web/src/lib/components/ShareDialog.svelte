<script lang="ts">
	// Public links to one meme's image (POST /memes/{id}/share). Every link expires; active
	// ones are listed with copy and revoke.
	import { api, errorText } from '#lib/api/client.js';
	import type { components } from '#lib/api/schema.js';
	import { icons } from '#lib/icons.js';
	import { lib } from '#lib/library.svelte.js';
	import { Button, Dialog, Icon, SelectOutlined } from 'm3-svelte';

	type Share = components['schemas']['Share'];

	let { memeId, title, open = $bindable() }: { memeId: string; title: string; open: boolean } = $props();

	const durations = [
		{ text: '1 hour', value: String(3600) },
		{ text: '1 day', value: String(86400) },
		{ text: '7 days', value: String(7 * 86400) },
		{ text: '30 days', value: String(30 * 86400) }
	];
	let expiresIn = $state(String(7 * 86400));
	let links = $state<Share[]>([]);
	let busy = $state(false);
	const canShare = typeof navigator !== 'undefined' && 'share' in navigator;

	$effect(() => {
		if (open) load();
	});

	async function load() {
		const { data } = await api.GET('/api/v1/shares', { params: { query: { meme_id: memeId } } });
		links = data ?? [];
	}

	/** The link to hand out: absolute, even when the server only knows the path. */
	const absolute = (url: string) => (url.startsWith('/') ? location.origin + url : url);

	async function copy(url: string) {
		try {
			await navigator.clipboard.writeText(absolute(url));
			lib.toast('Link copied');
		} catch {
			lib.toast(absolute(url));
		}
	}

	async function create() {
		busy = true;
		const { data, error } = await api.POST('/api/v1/memes/{id}/share', {
			params: { path: { id: memeId } },
			body: { expires_in: Number(expiresIn) }
		});
		busy = false;
		if (error || !data) return lib.toast(errorText(error));
		await load();
		if (canShare) {
			// The system share sheet (Android): pick the app to send the link to.
			navigator.share({ title, url: absolute(data.url) }).catch(() => copy(data.url));
		} else {
			copy(data.url);
		}
	}

	async function revoke(token: string) {
		const { error } = await api.DELETE('/api/v1/shares/{token}', { params: { path: { token } } });
		if (error) return lib.toast(errorText(error));
		lib.toast('Link revoked');
		load();
	}

	function left(at: number) {
		const s = at - Date.now() / 1000;
		if (s < 3600) return `${Math.max(1, Math.round(s / 60))} min`;
		if (s < 86400 * 2) return `${Math.round(s / 3600)} h`;
		return `${Math.round(s / 86400)} days`;
	}
</script>

<Dialog headline="Share a link" icon={icons.share} bind:open>
	<div class="share">
		<p class="body-medium muted">Anyone with the link can see this image until it expires. Nothing else is shared.</p>
		<div class="new">
			<SelectOutlined label="Works for" options={durations} bind:value={expiresIn} />
			<Button variant="filled" iconType="left" disabled={busy} onclick={create}><Icon icon={icons.link} />Create link</Button>
		</div>
		{#if links.length}
			<ul>
				{#each links as s (s.token)}
					<li>
						<div class="link">
							<span class="body-medium url">{absolute(s.url)}</span>
							<span class="body-small muted">Expires in {left(s.expires_at)}</span>
						</div>
						<Button variant="text" iconType="full" aria-label="Copy link" title="Copy link" onclick={() => copy(s.url)}><Icon icon={icons.copy} /></Button>
						<Button variant="text" iconType="full" aria-label="Revoke link" title="Revoke" onclick={() => revoke(s.token)}><Icon icon={icons.delete} /></Button>
					</li>
				{/each}
			</ul>
		{/if}
	</div>
	{#snippet buttons()}
		<Button variant="text" onclick={() => (open = false)}>Done</Button>
	{/snippet}
</Dialog>

<style>
	.share {
		display: flex;
		flex-direction: column;
		gap: 12px;
		width: min(480px, 80vw);
		--m3v-background: var(--m3c-surface-container-high);
	}
	p {
		margin: 0;
	}
	.new {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	li {
		display: flex;
		align-items: center;
		gap: 4px;
	}
	.link {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}
	.url {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
