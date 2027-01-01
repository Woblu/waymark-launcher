<script lang="ts">
  import { Copy, FolderOpen, Pencil, Trash2 } from '@lucide/svelte';
  import ImageEditor from '../components/ImageEditor.svelte';
  import Lightbox from '../components/Lightbox.svelte';
  import { api, localImage, openFolder, showFile } from '../lib/api';
  import type { Screenshot, Shot } from '../lib/api';
  import { month, timeAgo } from '../lib/format';
  import { base64, copyPicture, loadPicture } from '../lib/picture';
  import { app } from '../lib/state.svelte';

  const SHOWN = 60;

  let all = $state<Screenshot[]>([]);
  let loaded = $state(false);
  let instance = $state('');
  let limit = $state(SHOWN);
  let viewing = $state<number | null>(null);
  let editing = $state<Screenshot | null>(null);

  const source = (shot: Screenshot) => localImage(`screenshot/${shot.instance}/${shot.file}`) ?? '';
  const filtered = $derived(instance ? all.filter((shot) => shot.instance === instance) : all);
  const shown = $derived(filtered.slice(0, limit));
  /** The pictures on screen under the month they were taken in, each with its place in the whole list. */
  const months = $derived.by(() => {
    const found: { name: string; shots: { shot: Screenshot; index: number }[] }[] = [];
    shown.forEach((shot, index) => {
      const name = month(shot.modified * 1000);
      if (found.at(-1)?.name !== name) found.push({ name, shots: [] });
      found.at(-1)!.shots.push({ shot, index });
    });
    return found;
  });
  const instances = $derived([...new Map(all.map((shot) => [shot.instance, shot.instanceName])).entries()]);
  const shots = $derived(filtered.map((shot): Shot => ({ url: source(shot), full: source(shot), title: shot.file })));

  $effect(() => {
    app.contentTick;
    api.screenshots().then(
      (found) => {
        all = found;
        loaded = true;
      },
      (error) => app.fail(error, 'Could not read your screenshots'),
    );
  });

  async function remove(shot: Screenshot) {
    try {
      const item = await api.deleteScreenshot(shot.instance, shot.file);
      app.contentTick++;
      app.toast('good', 'Screenshot deleted', undefined, { label: 'Undo', run: () => app.restore(item.id) });
    } catch (error) {
      app.fail(error, 'Could not delete that screenshot');
    }
  }

  function edit(shot: Screenshot) {
    viewing = null;
    editing = shot;
  }

  async function keep(png: Blob) {
    const shot = editing!;
    await api.saveEditedScreenshot(shot.instance, shot.file, await base64(png));
    editing = null;
    app.contentTick++;
    app.toast('good', 'Saved a copy');
  }

  async function reveal(shot: Screenshot) {
    try {
      await showFile(`${await api.gameDirectory(shot.instance)}/screenshots/${shot.file}`);
    } catch (error) {
      app.fail(error, 'Could not open that folder');
    }
  }

  async function removeOpen(shot: Screenshot) {
    if (filtered.length === 1) viewing = null;
    await remove(shot);
  }

  async function openShots() {
    const id = instance || all[0]?.instance;
    if (id) await openFolder(`${await api.gameDirectory(id)}/screenshots`);
  }
</script>

<div class="page">
  <div class="head">
    <h1>Screenshots</h1>
    <span class="faint tabular">{filtered.length}</span>
    <span class="spacer"></span>
    {#if instances.length > 1}
      <select class="field which" aria-label="Instance" bind:value={instance}>
        <option value="">All instances</option>
        {#each instances as [id, name] (id)}<option value={id}>{name}</option>{/each}
      </select>
    {/if}
    <button class="btn" disabled={!all.length} onclick={openShots}><FolderOpen size={16} /> Open folder</button>
  </div>

  {#if loaded && !all.length}
    <div class="blank">
      <h2>No screenshots yet</h2>
      <p class="muted">Press F2 in the game to take a screenshot, and it shows up here.</p>
    </div>
  {/if}

  {#each months as group (group.name)}
    <h2 class="month">{group.name}</h2>
    <ul>
    {#each group.shots as { shot, index } (shot.instance + shot.file)}
      <li>
        <!-- Full pictures, so they load only near the screen, decode off the main thread and keep a set size meanwhile. -->
        <button class="picture focus-inset" aria-label="View {shot.file}" onclick={() => (viewing = index)}>
          <img src={source(shot)} alt="" width="480" height="270" loading="lazy" decoding="async" />
        </button>
        <div class="quick">
          <button class="focus-inset" aria-label="Edit {shot.file}" title="Edit" onclick={() => edit(shot)}><Pencil size={14} /></button>
          <button class="remove focus-inset" aria-label="Delete {shot.file}" title="Delete" onclick={() => remove(shot)}><Trash2 size={14} /></button>
        </div>
        <p class="truncate small">{shot.instanceName}{" "}<span class="faint">· {timeAgo(new Date(shot.modified * 1000).toISOString())}</span></p>
      </li>
    {/each}
    </ul>
  {/each}

  {#if filtered.length > limit}
    <div class="more"><button class="btn" onclick={() => (limit += SHOWN)}>Show more</button></div>
  {/if}
</div>

{#snippet actions(index: number)}
  {@const shot = filtered[index]}
  <button class="btn" onclick={() => edit(shot)}><Pencil size={15} /> Edit</button>
  <button class="btn" onclick={() => copyPicture(loadPicture(source(shot)))}><Copy size={15} /> Copy</button>
  <button class="btn" onclick={() => reveal(shot)}><FolderOpen size={15} /> Show in folder</button>
  <button class="btn icon" aria-label="Delete" title="Delete" onclick={() => removeOpen(shot)}><Trash2 size={15} /></button>
{/snippet}

{#if viewing !== null && shots.length}<Lightbox {shots} start={viewing} onclose={() => (viewing = null)} {actions} />{/if}
{#if editing}<ImageEditor source={source(editing)} onsave={keep} onclose={() => (editing = null)} />{/if}

<style>
  .page { height: 100%; overflow-y: auto; padding: 20px var(--gutter) var(--gutter); }
  .head { display: flex; align-items: center; gap: 10px; margin-bottom: 16px; }
  .spacer { flex: 1; }
  .which { width: 200px; }
  ul { display: grid; grid-template-columns: repeat(auto-fill, minmax(260px, 1fr)); gap: 14px; }
  li { position: relative; min-width: 0; content-visibility: auto; contain-intrinsic-size: auto 190px; }
  .picture { display: block; width: 100%; aspect-ratio: 16 / 9; overflow: hidden; background: var(--panel); clip-path: var(--stepped); cursor: zoom-in; }
  .picture img { display: block; width: 100%; height: 100%; object-fit: cover; }
  .month { margin: 20px 0 10px; color: var(--text-2); font-size: var(--text-s); font-weight: 600; }
  .month:first-of-type { margin-top: 0; }
  .quick { position: absolute; top: 8px; right: 8px; display: flex; gap: 4px; opacity: 0; }
  li:hover .quick, .quick:focus-within { opacity: 1; }
  .quick button { display: grid; place-items: center; width: 30px; height: 30px; background: var(--control); clip-path: var(--stepped); color: var(--text-2); }
  .quick button:hover { color: var(--text); }
  .quick .remove:hover { color: var(--bad); }
  p { margin-top: 6px; }
  .more { padding-top: 14px; }
</style>
