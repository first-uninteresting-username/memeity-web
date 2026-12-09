<script lang="ts">
	// The layer stack, top layer first (like every image editor), with visibility and lock
	// toggles and up/down buttons.
	import type { Editor, Layer } from '#lib/editor.svelte.js';
	import { icons } from '#lib/icons.js';
	import { Button, Icon } from 'm3-svelte';

	let { ed }: { ed: Editor } = $props();

	const layers = $derived([...(ed.doc?.layers ?? [])].reverse());
	const count = $derived(ed.doc?.layers.length ?? 0);
	const index = (l: Layer) => ed.doc!.layers.findIndex((x) => x.id === l.id);

	const kindIcon = {
		image: icons.image,
		text: icons.text,
		shape: icons.shape,
		drawing: icons.draw,
		svg: icons.code
	} as const;
</script>

<ul class="layers" aria-label="Layers">
	{#each layers as l (l.id)}
		<li class:selected={ed.selected === l.id} class:hidden={!l.visible}>
			<button class="pick m3-layer" onclick={() => (ed.selected = l.locked ? null : l.id)} aria-pressed={ed.selected === l.id}>
				<Icon icon={kindIcon[l.type as keyof typeof kindIcon] ?? icons.layers} />
				<span class="name">{l.name || l.type}</span>
			</button>
			<Button
				variant="text"
				iconType="full"
				aria-label={l.visible ? `Hide ${l.name}` : `Show ${l.name}`}
				title={l.visible ? 'Hide' : 'Show'}
				onclick={() => ed.patchLayer(l.id, { visible: !l.visible })}
			>
				<Icon icon={l.visible ? icons.visible : icons.hidden} />
			</Button>
			<Button
				variant="text"
				iconType="full"
				aria-label={l.locked ? `Unlock ${l.name}` : `Lock ${l.name}`}
				title={l.locked ? 'Unlock' : 'Lock'}
				onclick={() => {
					if (!l.locked && ed.selected === l.id) ed.selected = null;
					ed.patchLayer(l.id, { locked: !l.locked });
				}}
			>
				<Icon icon={l.locked ? icons.lock : icons.unlock} />
			</Button>
			<Button
				variant="text"
				iconType="full"
				aria-label="Move {l.name} up"
				title="Move up"
				disabled={index(l) === count - 1}
				onclick={() => ed.moveLayer(l.id, index(l) + 1)}
			>
				<Icon icon={icons.up} />
			</Button>
			<Button
				variant="text"
				iconType="full"
				aria-label="Move {l.name} down"
				title="Move down"
				disabled={index(l) === 0}
				onclick={() => ed.moveLayer(l.id, index(l) - 1)}
			>
				<Icon icon={icons.down} />
			</Button>
		</li>
	{:else}
		<li class="empty body-medium muted">No layers yet. Add one above.</li>
	{/each}
</ul>

<style>
	.layers {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
	}
	li {
		display: flex;
		align-items: center;
		border-radius: var(--m3-shape-medium);
	}
	li.selected {
		background: var(--m3c-secondary-container);
		color: var(--m3c-on-secondary-container);
	}
	li.hidden .name {
		opacity: 0.5;
	}
	.pick {
		flex: 1;
		min-width: 0;
		display: flex;
		align-items: center;
		gap: 12px;
		height: 48px;
		padding: 0 12px;
		border: 0;
		border-radius: var(--m3-shape-medium);
		background: transparent;
		color: inherit;
		cursor: pointer;
		text-align: left;
		@apply --m3-label-large;
	}
	.name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.empty {
		padding: 12px;
	}
</style>
