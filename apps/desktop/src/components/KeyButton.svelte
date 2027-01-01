<script lang="ts">
  import { onDestroy } from 'svelte';
  import { clicked, keyLabel, pressed, unbound } from '../lib/game-options';
  import type { Words } from '../lib/game-options';

  /** Shows a keybind, and takes the next key or mouse button pressed once it's clicked. */
  let { value, name, legacy, words, onset }: { value: string; name: string; legacy: boolean; words: Words; onset: (value: string) => void } = $props();

  let listening = $state(false);
  const label = $derived(keyLabel(value, words));

  function finish(next: string | null) {
    stop();
    if (next !== null && next !== value) onset(next);
  }

  /** Before anything else on the page hears it, so Escape doesn't close a dialog around this. */
  function key(event: KeyboardEvent) {
    event.preventDefault();
    event.stopImmediatePropagation();
    if (event.code === 'Escape') return finish(unbound(legacy));
    const next = pressed(event, legacy);
    if (next) finish(next);
  }

  function mouse(event: MouseEvent) {
    event.preventDefault();
    event.stopImmediatePropagation();
    finish(clicked(event.button, legacy));
    for (const kind of AFTER) window.addEventListener(kind, quiet, true);
    setTimeout(() => {
      for (const kind of AFTER) window.removeEventListener(kind, quiet, true);
    }, 250);
  }

  const quiet = (event: Event) => {
    event.preventDefault();
    event.stopImmediatePropagation();
  };
  /** Pressing a mouse button is followed by a click or a menu, which would start this again. */
  const AFTER = ['mouseup', 'click', 'auxclick', 'contextmenu'];

  function start() {
    if (listening) return;
    listening = true;
    window.addEventListener('keydown', key, true);
    window.addEventListener('mousedown', mouse, true);
    window.addEventListener('blur', stop);
  }

  function stop() {
    if (!listening) return;
    listening = false;
    window.removeEventListener('keydown', key, true);
    window.removeEventListener('mousedown', mouse, true);
    window.removeEventListener('blur', stop);
  }

  onDestroy(stop);
</script>

<button type="button" class="btn key" class:listening aria-label={name} onclick={start}>
  {#if listening}Press a key{:else if label}<span class="selectable">{label}</span>{:else}<span class="faint">Not set</span>{/if}
</button>

<style>
  .key { justify-content: center; width: 100%; min-width: 0; }
  .key span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .listening, .listening:hover:not(:disabled) { background: var(--accent); color: var(--on-accent); }
</style>
