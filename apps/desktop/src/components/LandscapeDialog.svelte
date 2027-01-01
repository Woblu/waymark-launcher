<script lang="ts">
  import { api, pickSavePath } from '../lib/api';
  import type { LibraryEntry } from '../lib/api';
  import { nextStone, stones } from '../lib/art';
  import { drawLandscape, growthOf } from '../lib/landscape';
  import { base64, copyPicture } from '../lib/picture';
  import { app } from '../lib/state.svelte';
  import Modal from './Modal.svelte';

  let { entry, onclose }: { entry: LibraryEntry; onclose: () => void } = $props();

  let named = $state(true);
  let canvas = $state<HTMLCanvasElement>();
  let saving = $state(false);

  const growth = $derived(growthOf(entry));
  const lit = $derived(stones(growth.hours));
  const next = $derived(nextStone(growth.hours));

  $effect(() => {
    const target = canvas;
    const [shown, withName] = [entry, named];
    if (!target) return;
    let current = true;
    drawLandscape(shown, withName).then((drawn) => {
      if (!current) return;
      target.width = drawn.width;
      target.height = drawn.height;
      target.getContext('2d')!.drawImage(drawn, 0, 0);
    });
    return () => (current = false);
  });

  async function png(): Promise<Blob> {
    const drawn = await drawLandscape(entry, named);
    return new Promise((resolve, reject) => drawn.toBlob((blob) => (blob ? resolve(blob) : reject(new Error('The picture could not be drawn.'))), 'image/png'));
  }

  async function save() {
    const target = await pickSavePath(`${entry.name.replace(/[<>:"/\\|?*]/g, '').trim() || 'landscape'}.png`, 'Image', 'png');
    if (!target) return;
    saving = true;
    try {
      await api.savePicture(target, await base64(await png()));
      app.toast('good', 'Picture saved');
      onclose();
    } catch (error) {
      app.fail(error, 'Could not save that picture');
    }
    saving = false;
  }
</script>

<Modal title="Landscape" width={680} {onclose}>
  <canvas bind:this={canvas} width="1920" height="1080" aria-label="The landscape of {entry.name}"></canvas>
  <ul>
    <li>
      <span>{lit === 1 ? '1 stone is lit.' : `${lit} stones are lit.`}</span>
      {#if next !== null}<span>{next <= 1 ? 'The next one lights up within an hour of play.' : `The next one lights up after ${Math.ceil(next)} more hours of play.`}</span>{/if}
    </li>
    <li>The more mods you add, the thicker the forest.</li>
    <li>{growth.dragon ? 'You beat the dragon, so it shines among the stars.' : 'Something appears in the sky once you beat the dragon.'}</li>
  </ul>
  <div class="foot">
    <label class="check"><input type="checkbox" bind:checked={named} /> Show the name on the picture</label>
    <button class="btn" onclick={() => copyPicture(png())}>Copy</button>
    <button class="btn primary" disabled={saving} onclick={save}>{saving ? 'Saving' : 'Save picture'}</button>
  </div>
</Modal>

<style>
  canvas { display: block; width: 100%; height: auto; image-rendering: auto; }
  ul { display: flex; flex-direction: column; gap: 4px; margin: 14px 0 18px; padding: 0; color: var(--text-2); list-style: none; }
  .foot { display: flex; align-items: center; gap: 8px; }
  .check { flex: 1; }
</style>
