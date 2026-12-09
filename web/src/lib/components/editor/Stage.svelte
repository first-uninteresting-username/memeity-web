<script lang="ts">
	// The canvas: the server's compiled SVG inline (the same markup that renders the export),
	// with an overlay for selection handles and drawing. Dragging moves the layer locally and
	// sends one PATCH on release; the server's SVG then replaces the preview.
	import type { Editor, Transform } from '#lib/editor.svelte.js';

	let { ed }: { ed: Editor } = $props();

	let host: HTMLDivElement;
	let frame = $state<SVGGElement>();

	const canvas = $derived(ed.doc!.canvas);
	const out = $derived(canvas.rotation % 180 === 90 ? [canvas.height, canvas.width] : [canvas.width, canvas.height]);
	// Same rotation as the compiled SVG, so the overlay works in canvas coordinates.
	const rotate = $derived(
		({
			90: `translate(${canvas.height} 0) rotate(90)`,
			180: `translate(${canvas.width} ${canvas.height}) rotate(180)`,
			270: `translate(0 ${canvas.width}) rotate(270)`
		} as Record<number, string>)[canvas.rotation] ?? ''
	);

	// Screen pixels → canvas units, for handle sizes.
	let shown = $state(1);
	$effect(() => {
		const ro = new ResizeObserver(() => (shown = host.clientWidth || 1));
		ro.observe(host);
		return () => ro.disconnect();
	});
	const k = $derived(out[0] / shown);

	// While dragging, the box being edited (shown in the overlay before the server confirms).
	let live = $state<Transform | null>(null);
	const sel = $derived(ed.layer);
	const box = $derived(live ?? (sel && !sel.locked ? sel.transform : null) ?? null);

	function point(e: PointerEvent) {
		const m = frame!.getScreenCTM()!.inverse();
		const p = new DOMPoint(e.clientX, e.clientY).matrixTransform(m);
		return { x: p.x, y: p.y };
	}

	const rad = (deg: number) => (deg * Math.PI) / 180;
	function rot(x: number, y: number, deg: number) {
		const c = Math.cos(rad(deg));
		const s = Math.sin(rad(deg));
		return { x: x * c - y * s, y: x * s + y * c };
	}

	/** Applies a box to the layer's group in the inline SVG (position and rotation only). */
	function preview(id: string, t: Transform) {
		const g = host.querySelector(`.doc [data-layer="${CSS.escape(id)}"]`);
		if (!g) return;
		let tr = `translate(${t.x} ${t.y})`;
		if (t.rotation) tr += ` rotate(${t.rotation} ${t.width / 2} ${t.height / 2})`;
		g.setAttribute('transform', tr);
	}

	type Drag = { mode: 'move' | 'resize' | 'rotate'; start: { x: number; y: number }; t0: Transform; sx: number; sy: number; moved: boolean };
	let drag: Drag | null = null;

	function begin(e: PointerEvent, mode: Drag['mode'], sx = 0, sy = 0) {
		if (!sel?.transform) return;
		e.stopPropagation();
		e.preventDefault();
		(e.currentTarget as Element).setPointerCapture?.(e.pointerId);
		drag = { mode, start: point(e), t0: { ...sel.transform }, sx, sy, moved: false };
		live = { ...sel.transform };
	}

	// Clicking a layer in the picture selects it and starts moving it.
	function onDown(e: PointerEvent) {
		if (ed.tool !== 'select') return startStroke(e);
		const target = (e.target as Element).closest('[data-layer]');
		const id = target?.getAttribute('data-layer');
		const layer = ed.doc!.layers.find((l) => l.id === id);
		if (!layer || layer.locked) {
			ed.selected = null;
			return;
		}
		ed.selected = layer.id;
		host.setPointerCapture(e.pointerId);
		drag = { mode: 'move', start: point(e), t0: { ...layer.transform! }, sx: 0, sy: 0, moved: false };
		live = { ...layer.transform! };
	}

	function onMove(e: PointerEvent) {
		if (stroke) return extendStroke(e);
		if (!drag || !sel) return;
		const p = point(e);
		const dx = p.x - drag.start.x;
		const dy = p.y - drag.start.y;
		if (Math.hypot(dx, dy) > 2 * k) drag.moved = true;
		const t0 = drag.t0;
		let t: Transform = { ...t0 };
		if (drag.mode === 'move') {
			t.x = t0.x + dx;
			t.y = t0.y + dy;
		} else if (drag.mode === 'rotate') {
			const cx = t0.x + t0.width / 2;
			const cy = t0.y + t0.height / 2;
			let a = (Math.atan2(p.y - cy, p.x - cx) * 180) / Math.PI + 90;
			const snap = Math.round(a / 15) * 15;
			if (Math.abs(a - snap) < 4) a = snap;
			t.rotation = Math.round(((a % 360) + 540) % 360 - 180);
		} else {
			// Resize from a corner; the opposite corner stays where it is on screen.
			const d = rot(dx, dy, -t0.rotation);
			let w = Math.max(8 * k, t0.width + drag.sx * d.x);
			let h = Math.max(8 * k, t0.height + drag.sy * d.y);
			const keepAspect = sel.type === 'image' || sel.type === 'svg';
			if (keepAspect) h = (w * t0.height) / t0.width;
			if (sel.type === 'text') h = t0.height;
			const c0 = { x: t0.x + t0.width / 2, y: t0.y + t0.height / 2 };
			const f = rot((-drag.sx * t0.width) / 2, (-drag.sy * t0.height) / 2, t0.rotation);
			const fixed = { x: c0.x + f.x, y: c0.y + f.y };
			const nf = rot((-drag.sx * w) / 2, (-drag.sy * h) / 2, t0.rotation);
			const c = { x: fixed.x - nf.x, y: fixed.y - nf.y };
			t = { ...t0, width: w, height: h, x: c.x - w / 2, y: c.y - h / 2 };
		}
		live = t;
		if (drag.mode !== 'resize') preview(sel.id, t);
	}

	function onUp() {
		if (stroke) return endStroke();
		if (!drag || !sel || !live) {
			drag = null;
			return;
		}
		const t = live;
		const changed = drag.moved;
		drag = null;
		if (!changed) {
			live = null;
			return;
		}
		const round = (v: number) => Math.round(v * 10) / 10;
		ed.patchLayer(sel.id, {
			transform: { x: round(t.x), y: round(t.y), width: round(t.width), height: round(t.height), rotation: round(t.rotation) }
		}).then(() => (live = null));
	}

	// --- Drawing ---------------------------------------------------------------------------
	let stroke = $state<{ x: number; y: number }[] | null>(null);

	function startStroke(e: PointerEvent) {
		e.preventDefault();
		host.setPointerCapture(e.pointerId);
		stroke = [point(e)];
	}

	function extendStroke(e: PointerEvent) {
		const p = point(e);
		const last = stroke![stroke!.length - 1];
		if (Math.hypot(p.x - last.x, p.y - last.y) >= 2 * k) stroke = [...stroke!, p];
	}

	async function endStroke() {
		const pts = stroke!;
		stroke = null;
		const eraser = ed.tool === 'eraser';
		let target = sel?.type === 'drawing' ? sel : undefined;
		if (!target && eraser) {
			// Erase in the topmost drawing.
			target = [...ed.doc!.layers].reverse().find((l) => l.type === 'drawing');
			if (!target) return;
		}
		const width = eraser ? ed.pen.width * 3 : ed.pen.width;
		if (!target) {
			const id = await ed.addLayer({
				type: 'drawing',
				name: 'Drawing',
				strokes: [{ points: pts.map((p) => [p.x, p.y]), color: ed.pen.color, width }]
			});
			if (id) ed.tool = 'pen';
			ed.selected = id;
			return;
		}
		// Points in the drawing's own coordinates (its view, scaled into its box).
		const t = target.transform!;
		const view = (target as { view?: number[] | null }).view ?? [t.width, t.height];
		const local = pts.map((p) => {
			const c = { x: t.x + t.width / 2, y: t.y + t.height / 2 };
			const r = rot(p.x - c.x, p.y - c.y, -t.rotation);
			return [((r.x + t.width / 2) * view[0]) / t.width, ((r.y + t.height / 2) * view[1]) / t.height];
		});
		const d = target as unknown as { strokes: unknown[]; erase: unknown[] };
		await ed.patchLayer(
			target.id,
			eraser ? { erase: [...d.erase, { points: local, width }] } : { strokes: [...d.strokes, { points: local, color: ed.pen.color, width }] }
		);
	}

	const handle = $derived(9 * k);
</script>

<div
	class="stage"
	class:drawing={ed.tool !== 'select'}
	bind:this={host}
	style:aspect-ratio="{out[0]} / {out[1]}"
	onpointerdown={onDown}
	onpointermove={onMove}
	onpointerup={onUp}
	onpointercancel={onUp}
	role="application"
	aria-label="Canvas"
>
	<div class="doc">{@html ed.svg}</div>
	<svg class="overlay" viewBox="0 0 {out[0]} {out[1]}" aria-hidden="true">
		<g bind:this={frame} transform={rotate}>
			{#if box && ed.tool === 'select'}
				<g transform="translate({box.x} {box.y}) rotate({box.rotation} {box.width / 2} {box.height / 2})">
					<rect class="outline" width={box.width} height={box.height} stroke-width={1.5 * k} />
					<line class="outline" x1={box.width / 2} y1="0" x2={box.width / 2} y2={-28 * k} stroke-width={1.5 * k} />
					<circle role="presentation" class="handle rotate" cx={box.width / 2} cy={-28 * k} r={handle} onpointerdown={(e) => begin(e, 'rotate')} />
					{#each [[-1, -1], [1, -1], [-1, 1], [1, 1]] as [sx, sy] (`${sx}${sy}`)}
						<rect
							role="presentation"
							class="handle"
							style:cursor={sx === sy ? 'nwse-resize' : 'nesw-resize'}
							x={((sx + 1) / 2) * box.width - handle}
							y={((sy + 1) / 2) * box.height - handle}
							width={2 * handle}
							height={2 * handle}
							rx={handle / 3}
							onpointerdown={(e) => begin(e, 'resize', sx, sy)}
						/>
					{/each}
				</g>
			{/if}
			{#if stroke}
				<polyline
					points={stroke.map((p) => `${p.x},${p.y}`).join(' ')}
					fill="none"
					stroke={ed.tool === 'eraser' ? 'rgb(0 0 0 / 0.25)' : ed.pen.color}
					stroke-width={ed.tool === 'eraser' ? ed.pen.width * 3 : ed.pen.width}
					stroke-linecap="round"
					stroke-linejoin="round"
				/>
			{/if}
		</g>
	</svg>
</div>

<style>
	.stage {
		position: relative;
		width: 100%;
		max-height: 100%;
		touch-action: none;
		user-select: none;
		/* Checkerboard shows transparency. */
		background: repeating-conic-gradient(var(--m3c-surface-container-high) 0 25%, var(--m3c-surface-container-lowest) 0 50%) 0 0 / 20px 20px;
		box-shadow: var(--m3-elevation-1);
	}
	.stage.drawing {
		cursor: crosshair;
	}
	.doc,
	.doc :global(svg),
	.overlay {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
		display: block;
	}
	.overlay {
		pointer-events: none;
		overflow: visible;
	}
	.outline {
		fill: none;
		stroke: var(--m3c-primary);
		vector-effect: non-scaling-stroke;
	}
	.handle {
		fill: var(--m3c-surface);
		stroke: var(--m3c-primary);
		stroke-width: 2;
		vector-effect: non-scaling-stroke;
		pointer-events: all;
		cursor: grab;
	}
	.rotate {
		cursor: alias;
	}
</style>
