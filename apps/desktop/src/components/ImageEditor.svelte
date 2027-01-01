<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { ArrowUpRight, Circle, Copy, Crop, Grid2x2, Highlighter, Minus, MousePointer2, Pencil, Redo2, Square, Trash2, Type, Undo2, X } from '@lucide/svelte';
  import { between, bounds, draw, finish, fontFor, letterHeight, moved, straight, strokeFor, touches, within } from '../lib/annotate';
  import type { Box, Edit, Mark, Point, Shape } from '../lib/annotate';
  import { copyPicture } from '../lib/picture';
  import { app } from '../lib/state.svelte';

  let { source, onsave, onclose }: { source: string; onsave: (png: Blob) => Promise<void>; onclose: () => void } = $props();

  type Tool = 'move' | 'crop' | 'pen' | 'marker' | Shape | 'text' | 'hide';
  const TOOLS: { id: Tool; label: string; icon: typeof Crop }[] = [
    { id: 'move', label: 'Move', icon: MousePointer2 },
    { id: 'crop', label: 'Crop', icon: Crop },
    { id: 'pen', label: 'Draw', icon: Pencil },
    { id: 'marker', label: 'Highlight', icon: Highlighter },
    { id: 'arrow', label: 'Arrow', icon: ArrowUpRight },
    { id: 'line', label: 'Line', icon: Minus },
    { id: 'box', label: 'Rectangle', icon: Square },
    { id: 'oval', label: 'Oval', icon: Circle },
    { id: 'text', label: 'Text', icon: Type },
    { id: 'hide', label: 'Pixelate', icon: Grid2x2 },
  ];
  const COLORS = ['#ef4444', '#f59e0b', '#fde047', '#4ade80', '#38bdf8', '#c084fc', '#ffffff', '#111111'];
  /** A crop's corners and edges, as how far along each side they sit. */
  const HANDLES = [[0, 0], [0.5, 0], [1, 0], [1, 0.5], [1, 1], [0.5, 1], [0, 1], [0, 0.5]] as const;
  const CURSORS = ['nwse', 'ns', 'nesw', 'ew', 'nwse', 'ns', 'nesw', 'ew'];

  let picture = $state.raw<HTMLImageElement | null>(null);
  let failed = $state(false);
  let tool = $state<Tool>('pen');
  let color = $state(COLORS[0]);
  let setting = $state(4);
  let edit = $state.raw<Edit>({ marks: [], crop: null });
  let past = $state.raw<Edit[]>([]);
  let ahead = $state.raw<Edit[]>([]);
  /** The mark being drawn, before it's part of the edit. */
  let fresh = $state.raw<Mark | null>(null);
  let chosen = $state<number | null>(null);
  let typing = $state<{ at: Point; text: string; replaces: number | null } | null>(null);
  let leaving = $state(false);
  let busy = $state(false);

  let canvas = $state<HTMLCanvasElement>();
  let sheet = $state<HTMLDivElement>();
  let box = $state({ width: 0, height: 0 });

  const size = $derived(picture ? { width: picture.naturalWidth, height: picture.naturalHeight } : { width: 1, height: 1 });
  const stroke = $derived(strokeFor(setting, size));
  /** What's on screen: all of the picture while cropping, and the part that's kept otherwise. */
  const view = $derived<Box>(tool === 'crop' || !edit.crop ? { x: 0, y: 0, ...size } : edit.crop);
  const scale = $derived(Math.min(box.width / view.width, box.height / view.height) || 1);
  const changed = $derived(edit.marks.length > 0 || edit.crop !== null);

  // Read before anything here takes focus, so closing can put it back.
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  onMount(() => {
    const image = new Image();
    // Without this a canvas can show the picture but not save it.
    image.crossOrigin = 'anonymous';
    image.onload = () => (picture = image);
    image.onerror = () => (failed = true);
    image.src = source;
    sheet?.focus();
    return () => {
      if (opener?.isConnected) opener.focus();
    };
  });

  function commit(next: Edit) {
    past = [...past, edit];
    ahead = [];
    edit = next;
  }

  function undo() {
    const last = past.at(-1);
    if (!last) return;
    ahead = [...ahead, edit];
    past = past.slice(0, -1);
    edit = last;
    chosen = null;
  }

  function redo() {
    const next = ahead.at(-1);
    if (!next) return;
    past = [...past, edit];
    ahead = ahead.slice(0, -1);
    edit = next;
    chosen = null;
  }

  function pick(next: Tool) {
    finishTyping();
    tool = next;
    chosen = null;
  }

  function recolor(next: string) {
    color = next;
    const mark = chosen === null ? null : edit.marks[chosen];
    if (mark && mark.kind !== 'hide' && mark.color !== next) commit({ ...edit, marks: edit.marks.with(chosen!, { ...mark, color: next }) });
  }

  function removeChosen() {
    if (chosen === null) return;
    commit({ ...edit, marks: edit.marks.toSpliced(chosen, 1) });
    chosen = null;
  }

  // Everything on screen is drawn again after any change. Pictures are a few
  // megapixels and this only runs when something moved, so there's no need for layers.
  $effect(() => {
    if (!picture || !canvas) return;
    const dense = window.devicePixelRatio || 1;
    canvas.width = Math.max(1, Math.round(view.width * scale * dense));
    canvas.height = Math.max(1, Math.round(view.height * scale * dense));
    const context = canvas.getContext('2d')!;
    context.setTransform(scale * dense, 0, 0, scale * dense, -view.x * scale * dense, -view.y * scale * dense);
    context.imageSmoothingQuality = 'high';
    context.drawImage(picture, 0, 0);
    const marks = typing?.replaces != null ? edit.marks.toSpliced(typing.replaces, 1) : edit.marks;
    for (const mark of fresh ? [...marks, fresh] : marks) draw(context, mark, picture, size);
  });

  const at = (event: PointerEvent | MouseEvent): Point => {
    const area = canvas!.getBoundingClientRect();
    return { x: view.x + (event.clientX - area.left) / scale, y: view.y + (event.clientY - area.top) / scale };
  };

  const under = (point: Point) => edit.marks.findLastIndex((mark) => touches(mark, point, 6 / scale));

  type Drag = { kind: 'draw' } | { kind: 'move'; from: Point; index: number; mark: Mark; was: Edit } | { kind: 'crop'; from: Point; start: Box; handle: number | null; was: Edit };
  let drag: Drag | null = null;

  function down(event: PointerEvent, handle: number | null = null) {
    if (event.button !== 0 || !picture) return;
    event.preventDefault();
    if (typing) finishTyping();
    else press(event, handle);
    sheet?.focus({ preventScroll: true });
  }

  function press(event: PointerEvent, handle: number | null) {
    const point = at(event);
    if (tool === 'text') {
      const hit = under(point);
      const mark = edit.marks[hit];
      if (mark?.kind === 'text') {
        color = mark.color;
        setTimeout(() => startTyping(mark.at, mark.text, hit));
      } else setTimeout(() => startTyping({ x: point.x, y: point.y - letterHeight(stroke) / 2 }, '', null));
      return;
    }
    canvas!.setPointerCapture(event.pointerId);
    if (tool === 'move') {
      const hit = under(point);
      chosen = hit < 0 ? null : hit;
      if (hit >= 0) drag = { kind: 'move', from: point, index: hit, mark: edit.marks[hit], was: edit };
    } else if (tool === 'crop') {
      drag = { kind: 'crop', from: point, start: edit.crop ?? { x: 0, y: 0, ...size }, handle, was: edit };
    } else {
      drag = { kind: 'draw' };
      if (tool === 'pen' || tool === 'marker') fresh = { kind: tool, color, size: stroke, points: [point] };
      else if (tool === 'hide') fresh = { kind: 'hide', size: stroke, from: point, to: point };
      else fresh = { kind: tool, color, size: stroke, from: point, to: point };
    }
  }

  function moveTo(event: PointerEvent) {
    if (!drag) return;
    const point = at(event);
    if (drag.kind === 'draw' && fresh) {
      const mark = fresh;
      if (mark.kind === 'pen' || mark.kind === 'marker') fresh = { ...mark, points: [...mark.points, point] };
      else if (mark.kind !== 'text') {
        fresh = { ...mark, to: event.shiftKey ? straight(mark.kind, mark.from, point) : point };
      }
    } else if (drag.kind === 'move') {
      edit = { ...edit, marks: edit.marks.with(drag.index, moved(drag.mark, point.x - drag.from.x, point.y - drag.from.y)) };
    } else if (drag.kind === 'crop') {
      edit = { ...edit, crop: within(resized(drag, point), size) };
    }
  }

  function resized({ from, start, handle }: { from: Point; start: Box; handle: number | null }, point: Point): Box {
    const inside = edit.crop && point && handle === null && from.x > start.x && from.y > start.y && from.x < start.x + start.width && from.y < start.y + start.height;
    if (handle === null) {
      const whole = start.width === size.width && start.height === size.height;
      if (!inside || whole) return between(clamp(from), clamp(point));
      const x = Math.min(Math.max(start.x + point.x - from.x, 0), size.width - start.width);
      const y = Math.min(Math.max(start.y + point.y - from.y, 0), size.height - start.height);
      return { ...start, x, y };
    }
    const [along, down] = HANDLES[handle];
    const corner = clamp(point);
    const near = { x: along === 0 ? corner.x : start.x, y: down === 0 ? corner.y : start.y };
    const far = { x: along === 1 ? corner.x : start.x + start.width, y: down === 1 ? corner.y : start.y + start.height };
    return between(near, far);
  }

  const clamp = (point: Point): Point => ({ x: Math.min(Math.max(point.x, 0), size.width), y: Math.min(Math.max(point.y, 0), size.height) });

  function up() {
    const ended = drag;
    drag = null;
    if (!ended) return;
    if (ended.kind === 'draw') {
      const mark = fresh;
      fresh = null;
      if (!mark) return;
      const { width, height } = bounds(mark);
      // A click with a shape tool leaves nothing. With the pen it leaves a dot.
      if (mark.kind !== 'pen' && Math.max(width, height) * scale < 3) return;
      commit({ ...edit, marks: [...edit.marks, mark] });
    } else if (edit !== ended.was) {
      let next = edit;
      const { crop } = next;
      if (crop && ended.kind === 'crop') {
        const tiny = crop.width * scale < 8 || crop.height * scale < 8;
        if (tiny) next = ended.was;
        else if (crop.width === size.width && crop.height === size.height) next = { ...next, crop: null };
      }
      edit = ended.was;
      if (next !== ended.was) commit(next);
    }
  }

  let field = $state<HTMLTextAreaElement>();
  async function startTyping(place: Point, text: string, replaces: number | null) {
    typing = { at: place, text, replaces };
    await tick();
    field?.focus();
    field?.select();
  }

  function finishTyping() {
    if (!typing) return;
    const { at: place, text, replaces } = typing;
    typing = null;
    const old = replaces === null ? null : edit.marks[replaces];
    const words = text.trimEnd();
    if (old && !words) return commit({ ...edit, marks: edit.marks.toSpliced(replaces!, 1) });
    if (!words) return;
    const mark: Mark = { kind: 'text', color, size: old ? old.size : stroke, at: place, text: words };
    if (old && JSON.stringify(old) === JSON.stringify(mark)) return;
    commit({ ...edit, marks: old ? edit.marks.with(replaces!, mark) : [...edit.marks, mark] });
  }

  const typedSize = $derived(typing?.replaces != null ? edit.marks[typing.replaces].size : stroke);

  function close() {
    finishTyping();
    if (changed && !leaving) leaving = true;
    else onclose();
  }

  function onkeydown(event: KeyboardEvent) {
    const inField = event.target instanceof HTMLTextAreaElement;
    const held = event.ctrlKey || event.metaKey;
    if (event.key === 'Escape') {
      if (typing) finishTyping();
      else if (leaving) leaving = false;
      else close();
    } else if (inField) {
      if (event.key === 'Enter' && !event.shiftKey) finishTyping();
      else return void event.stopPropagation();
    } else if (held && event.key.toLowerCase() === 'z') (event.shiftKey ? redo : undo)();
    else if (held && event.key.toLowerCase() === 'y') redo();
    else if (held && event.key.toLowerCase() === 's') save();
    else if (held && event.key.toLowerCase() === 'c') copy();
    else if ((event.key === 'Delete' || event.key === 'Backspace') && chosen !== null) removeChosen();
    else if (chosen !== null && event.key.startsWith('Arrow')) {
      const step = event.shiftKey ? 10 : 1;
      const [dx, dy] = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[event.key] ?? [0, 0];
      commit({ ...edit, marks: edit.marks.with(chosen, moved(edit.marks[chosen], dx, dy)) });
    } else return;
    event.preventDefault();
    event.stopPropagation();
  }

  const rendered = () =>
    new Promise<Blob>((resolve, reject) => finish(picture!, size, edit).toBlob((blob) => (blob ? resolve(blob) : reject(new Error('The picture is too big to save.'))), 'image/png'));

  async function save() {
    finishTyping();
    if (!picture || busy || !changed) return;
    busy = true;
    try {
      await onsave(await rendered());
    } catch (error) {
      app.fail(error, 'Could not save that picture');
    }
    busy = false;
  }

  async function copy() {
    finishTyping();
    if (picture) await copyPicture(rendered());
  }

  const place = (area: Box) => `left: ${(area.x - view.x) * scale}px; top: ${(area.y - view.y) * scale}px; width: ${area.width * scale}px; height: ${area.height * scale}px;`;
  const outline = $derived.by(() => {
    if (chosen === null || !edit.marks[chosen]) return '';
    const area = bounds(edit.marks[chosen]);
    const pad = edit.marks[chosen].size / 2 + 4 / scale;
    return place({ x: area.x - pad, y: area.y - pad, width: area.width + pad * 2, height: area.height + pad * 2 });
  });
  const cropping = $derived(edit.crop ?? { x: 0, y: 0, ...size });

  $effect(() => {
    if (changed) return;
    untrack(() => (leaving = false));
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="editor" role="dialog" aria-modal="true" aria-label="Screenshot editor" tabindex="-1" bind:this={sheet} {onkeydown}>
  <div class="bar">
    <div class="tools" role="toolbar" aria-label="Tools">
      {#each TOOLS as each (each.id)}
        <button class="tool" class:on={tool === each.id} aria-pressed={tool === each.id} aria-label={each.label} title={each.label} onclick={() => pick(each.id)}><each.icon size={17} /></button>
      {/each}
    </div>
    <span class="spacer"></span>
    <button class="tool" aria-label="Undo" title="Undo" disabled={!past.length} onclick={undo}><Undo2 size={17} /></button>
    <button class="tool" aria-label="Redo" title="Redo" disabled={!ahead.length} onclick={redo}><Redo2 size={17} /></button>
    <button class="btn" disabled={!picture} onclick={copy}><Copy size={15} /> Copy</button>
    <button class="btn primary" disabled={!changed || busy} onclick={save}>Save a copy</button>
    <button class="btn icon" aria-label="Close" onclick={close}><X size={16} /></button>
  </div>

  <div class="bar settings">
    {#if tool === 'crop'}
      <span class="muted small">Drag over the part to keep.</span>
      {#if edit.crop}
        <span class="small tabular selectable">{edit.crop.width} × {edit.crop.height}</span>
        <button class="btn" onclick={() => commit({ ...edit, crop: null })}>Reset crop</button>
      {/if}
    {:else}
      {#if tool !== 'hide'}
        <div class="colors" role="group" aria-label="Color">
          {#each COLORS as each (each)}
            <button class="color" class:on={color === each} style:background={each} aria-label={each} aria-pressed={color === each} onclick={() => recolor(each)}></button>
          {/each}
          <input type="color" aria-label="Another color" title="Another color" value={color} onchange={(event) => recolor(event.currentTarget.value)} />
        </div>
      {/if}
      {#if tool !== 'move'}
        <label class="size"><span class="muted small">Size</span><input type="range" min="1" max="12" step="1" bind:value={setting} /></label>
      {/if}
      {#if tool === 'move'}
        {#if chosen !== null}<button class="btn" onclick={removeChosen}><Trash2 size={15} /> Remove</button>{:else}<span class="muted small">Click something you added to move it.</span>{/if}
      {/if}
    {/if}
  </div>

  {#if leaving}
    <div class="notice leaving">
      <span>Leave without saving?</span>
      <button class="btn" onclick={() => (leaving = false)}>Keep editing</button>
      <button class="btn danger" onclick={onclose}>Leave</button>
    </div>
  {/if}

  <div class="stage">
    <div class="room" bind:clientWidth={box.width} bind:clientHeight={box.height}>
      {#if failed}
        <p class="muted">Could not open that picture</p>
      {:else if picture}
        <div class="sheet" style:width="{view.width * scale}px" style:height="{view.height * scale}px">
          <canvas
            bind:this={canvas}
            data-tool={tool}
            onpointerdown={(event) => down(event)}
            onpointermove={moveTo}
            onpointerup={up}
            onpointercancel={up}
          ></canvas>
          {#if outline}<div class="outline" style={outline}></div>{/if}
          {#if tool === 'crop'}
            <div class="crop" style={place(cropping)}>
              {#each HANDLES as [along, down_], index (index)}
                <!-- svelte-ignore a11y_no_static_element_interactions -->
                <div class="handle" style:left="{along * 100}%" style:top="{down_ * 100}%" style:cursor="{CURSORS[index]}-resize" onpointerdown={(event) => down(event, index)}></div>
              {/each}
            </div>
          {/if}
          {#if typing}
            <textarea
              bind:this={field}
              bind:value={typing.text}
              rows={typing.text.split('\n').length}
              aria-label="Text"
              spellcheck="false"
              style:left="{(typing.at.x - view.x) * scale}px"
              style:top="{(typing.at.y - view.y) * scale}px"
              style:font={fontFor(typedSize * scale)}
              style:line-height="{letterHeight(typedSize) * scale}px"
              style:color={color}
              onblur={finishTyping}
            ></textarea>
          {/if}
        </div>
      {/if}
    </div>
  </div>
</div>

<style>
  .editor { position: fixed; inset: var(--titlebar) 0 0; z-index: 20; display: flex; flex-direction: column; background: var(--bg); }
  .editor:focus { outline: none; }
  .bar { flex: none; display: flex; align-items: center; gap: 6px; padding: 10px 14px; background: var(--panel); }
  .settings { gap: 16px; min-height: 48px; padding: 6px 14px; border-top: 1px solid var(--line); }
  .spacer { flex: 1; }
  .tools { display: flex; gap: 2px; }
  .tool { display: grid; place-items: center; width: 36px; height: 36px; clip-path: var(--stepped); color: var(--text-2); }
  .tool:hover:not(:disabled) { background: var(--control); color: var(--text); }
  .tool:disabled { color: var(--text-3); opacity: 0.6; }
  .tool.on { background: var(--accent); color: var(--on-accent); }
  .tool:focus-visible { outline-offset: -3px; }
  .colors { display: flex; align-items: center; gap: 6px; }
  .color, .colors input { width: 24px; height: 24px; padding: 0; border: 0; box-shadow: inset 0 0 0 1px rgb(128 128 128 / 60%); }
  .colors input { margin-left: 4px; background: none; cursor: pointer; }
  .color.on { outline: 2px solid var(--text); outline-offset: 2px; }
  .size { display: flex; align-items: center; gap: 10px; }
  .leaving { flex: none; margin: 10px 14px 0; }
  .stage { flex: 1; min-height: 0; padding: 18px; }
  .room { display: grid; place-items: center; width: 100%; height: 100%; overflow: hidden; }
  .sheet { position: relative; overflow: hidden; }
  canvas { display: block; width: 100%; height: 100%; touch-action: none; cursor: crosshair; }
  canvas[data-tool='move'] { cursor: default; }
  canvas[data-tool='text'] { cursor: text; }
  .outline { position: absolute; border: 2px dashed var(--accent); pointer-events: none; }
  .crop { position: absolute; box-shadow: 0 0 0 2px #fff, 0 0 0 9999px rgb(0 0 0 / 60%); pointer-events: none; }
  .handle { position: absolute; width: 16px; height: 16px; margin: -8px; border: 2px solid #111; background: #fff; pointer-events: auto; touch-action: none; }
  textarea { position: absolute; min-width: 40px; field-sizing: content; padding: 0; overflow: hidden; border: 0; outline: 1px dashed var(--accent); outline-offset: 3px; background: none; white-space: pre; resize: none; text-shadow: 0 0 3px #000; }
</style>
