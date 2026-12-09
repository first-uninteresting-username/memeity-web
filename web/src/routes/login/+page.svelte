<script lang="ts">
	import { goto } from '$app/navigation';
	import { api, errorText } from '#lib/api/client.js';
	import { Button, TextFieldOutlined } from 'm3-svelte';
	import { onMount } from 'svelte';

	let setup = $state(false);
	let ready = $state(false);
	let password = $state('');
	let busy = $state(false);
	let error = $state('');

	onMount(async () => {
		const { data } = await api.GET('/api/v1/auth/session');
		if (data?.authenticated) return goto('/');
		setup = data?.setup_required ?? false;
		ready = true;
	});

	async function submit(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		error = '';
		const body = { password };
		const { error: err } = setup
			? await api.POST('/api/v1/auth/setup', { body })
			: await api.POST('/api/v1/auth/login', { body });
		busy = false;
		if (err) {
			error = errorText(err);
			return;
		}
		goto('/');
	}
</script>

<main>
	{#if ready}
		<form class="card" onsubmit={submit}>
			<h1 class="headline-small">memeity</h1>
			<p class="body-medium muted">
				{setup ? 'Welcome! Choose the password for this instance.' : 'Enter your password.'}
			</p>
			<!-- Lets password managers store the login; there is only one user. -->
			<input type="text" name="username" autocomplete="username" value="memeity" hidden readonly />
			<!-- svelte-ignore a11y_autofocus -->
			<TextFieldOutlined
				label="Password"
				type="password"
				autocomplete={setup ? 'new-password' : 'current-password'}
				minlength={setup ? 8 : undefined}
				required
				autofocus
				error={!!error}
				bind:value={password}
			/>
			{#if setup}<span class="body-small muted hint">At least 8 characters.</span>{/if}
			{#if error}<p class="error-banner" role="alert">{error}</p>{/if}
			<div class="actions">
				<Button variant="filled" disabled={busy}>{setup ? 'Set password' : 'Log in'}</Button>
			</div>
		</form>
	{/if}
</main>

<style>
	main {
		min-height: 100dvh;
		display: grid;
		place-items: center;
		padding: 16px;
	}
	.card {
		width: min(100%, 400px);
		display: flex;
		flex-direction: column;
		gap: 16px;
		padding: 24px;
		border-radius: var(--m3-shape-extra-large);
		background: var(--m3c-surface-container-low);
		--m3v-background: var(--m3c-surface-container-low);
		box-shadow: var(--m3-elevation-1);
	}
	.hint {
		margin-top: -8px;
		padding-left: 16px;
	}
	.actions {
		display: flex;
		justify-content: flex-end;
	}
</style>
