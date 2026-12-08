<script lang="ts">
	import { goto } from '$app/navigation';
	import { api, errorText } from '#lib/api/client.js';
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
			<div class="field">
				<label for="password">Password</label>
				<!-- svelte-ignore a11y_autofocus -->
				<input
					id="password"
					type="password"
					autocomplete={setup ? 'new-password' : 'current-password'}
					minlength={setup ? 8 : undefined}
					required
					autofocus
					bind:value={password}
				/>
				{#if setup}<span class="supporting">At least 8 characters.</span>{/if}
			</div>
			{#if error}<div class="error-banner" role="alert">{error}</div>{/if}
			<button class="btn btn-filled" type="submit" disabled={busy}>
				{setup ? 'Set password' : 'Log in'}
			</button>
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
		border-radius: var(--md-sys-shape-corner-extra-large);
		background: var(--md-sys-color-surface-container-low);
		box-shadow: var(--md-sys-elevation-1);
	}
	.muted {
		color: var(--md-sys-color-on-surface-variant);
	}
	button {
		align-self: flex-end;
	}
</style>
