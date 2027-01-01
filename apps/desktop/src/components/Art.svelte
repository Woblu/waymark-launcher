<script lang="ts">
  import { artUrl } from '../lib/art';
  import type { Growth } from '../lib/art';

  /** An instance's own landscape gets `growth`. Everything else is drawn whole. */
  let { seed, width = 520, height = 92, growth }: { seed: string; width?: number; height?: number; growth?: Growth } = $props();

  const src = $derived(artUrl(seed, width, height, growth));
</script>

<img {src} {width} {height} alt="" draggable="false" />

<style>
  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
    object-position: 76% 100%;
    image-rendering: pixelated;
  }
</style>
