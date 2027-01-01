<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { ChevronLeft, ChevronRight, Play } from '@lucide/svelte';
  import Art from '../components/Art.svelte';
  import { api } from '../lib/api';
  import type { GameVersion } from '../lib/api';
  import { day } from '../lib/format';
  import { app } from '../lib/state.svelte';
  import { during, featured, sceneOf, stops, versionName } from '../lib/time-machine';

  let versions = $state<GameVersion[]>([]);
  let year = $state(app.timeYear);
  let snapshots = $state(false);
  /** Picked from the year's list instead of its best known version. */
  let chosen = $state<string | null>(null);
  let years = $state<HTMLElement>();

  const all = $derived(stops(versions));
  const stop = $derived(all.find((each) => each.year === year) ?? all[0]);
  const version = $derived(versions.find((each) => each.id === chosen) ?? featured(stop, versions));
  const known = $derived(version?.id === featured(stop, versions)?.id);
  const list = $derived(during(versions, stop.year, snapshots));
  const running = $derived(version && app.traveller(version)?.running);

  onMount(async () => {
    const [found, settings] = await Promise.allSettled([api.minecraftVersions(), api.settings()]);
    if (settings.status === 'fulfilled') snapshots = settings.value.showSnapshots ?? false;
    if (found.status === 'fulfilled') versions = found.value.versions;
    else app.fail(found.reason, 'Could not load Minecraft versions');
  });

  async function goTo(next: number, focus = false) {
    if (!all.some((each) => each.year === next)) return;
    year = app.timeYear = next;
    chosen = null;
    await tick();
    const button = years?.querySelector<HTMLElement>('[aria-current]');
    button?.scrollIntoView({ block: 'nearest', inline: 'center', behavior: 'smooth' });
    if (focus) button?.focus();
  }

  function onkeydown(event: KeyboardEvent) {
    const step = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0;
    if (!step) return;
    event.preventDefault();
    goTo(year + step, true);
  }
</script>

<div class="page">
  <div class="scene hero">
    {#key stop.year}<div class="art"><Art seed={`The year ${stop.year}`} width={480} height={190} growth={sceneOf(stop.year)} /></div>{/key}
    <div class="over">
      <p class="year tabular">{stop.year}</p>
      {#if version}
        <h1>{versionName(version)}</h1>
        <p class="about">{known ? stop.about : `Released ${day(version.released)}`}</p>
        <div class="go">
          {#if running}
            <button class="btn" onclick={() => app.stop(app.traveller(version)!.id)}>Stop</button>
          {:else}
            <button class="btn primary play" disabled={app.travelling !== null} onclick={() => app.travel(version)}>
              <Play size={16} fill="currentColor" /> {app.travelling === version.id ? 'Getting it ready' : `Play ${versionName(version)}`}
            </button>
          {/if}
          {#if known}<span class="muted">Released {day(version.released)}</span>{/if}
        </div>
      {/if}
    </div>
  </div>

  <div class="timeline">
    <button class="btn quiet icon" aria-label="A year back" title="A year back" disabled={stop.year === all[0].year} onclick={() => goTo(year - 1)}><ChevronLeft size={18} /></button>
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <ol bind:this={years} aria-label="Years" {onkeydown}>
      {#each all as each (each.year)}
        <li>
          <button class="tabular" class:here={each.year === stop.year} aria-current={each.year === stop.year ? 'true' : undefined} tabindex={each.year === stop.year ? 0 : -1} onclick={() => goTo(each.year)}>
            <span class="dot"></span>{each.year}
          </button>
        </li>
      {/each}
    </ol>
    <button class="btn quiet icon" aria-label="A year on" title="A year on" disabled={stop.year === all.at(-1)?.year} onclick={() => goTo(year + 1)}><ChevronRight size={18} /></button>
  </div>

  <div class="content">
    <div class="head">
      <h2>{`Everything from ${stop.year}`}</h2>
      <span class="faint tabular">{list.length}</span>
      <span class="spacer"></span>
      <label class="check"><input type="checkbox" bind:checked={snapshots} /> Show snapshots</label>
    </div>
    <ul class="versions">
      {#each list as each (each.id)}
        <li><button class="version" class:here={each.id === version?.id} aria-pressed={each.id === version?.id} title={day(each.released)} onclick={() => (chosen = each.id)}>{versionName(each)}</button></li>
      {/each}
    </ul>
    <p class="faint small">Each version you play becomes an instance in your library, in a folder called Time machine, with worlds of its own.</p>
  </div>
</div>

<style>
  .page { height: 100%; overflow-y: auto; }
  .hero { height: clamp(260px, 46vh, 420px); }
  .art { position: absolute; inset: 0; animation: arrive 450ms ease-out; }
  @keyframes arrive { from { opacity: 0; transform: scale(1.03); } }
  @media (prefers-reduced-motion: reduce) { .art { animation: none; } }
  .over { position: absolute; z-index: 1; right: var(--gutter); bottom: 18px; left: var(--gutter); }
  .year { color: var(--text); font-size: 60px; font-weight: 800; line-height: 1; letter-spacing: -0.02em; }
  h1 { margin-top: 6px; }
  .about { max-width: 60ch; margin-top: 4px; color: var(--text-2); font-size: var(--text-m); }
  .go { display: flex; align-items: center; gap: 14px; margin-top: 14px; }
  .play { height: 44px; padding: 0 18px; font-size: var(--text-m); }

  .timeline { display: flex; align-items: center; gap: 6px; padding: 8px calc(var(--gutter) - 8px); border-bottom: 1px solid var(--line); }
  ol { flex: 1; display: flex; overflow-x: auto; scrollbar-width: none; }
  li { flex: none; }
  ol li { flex: 1 0 56px; }
  ol button { position: relative; display: flex; flex-direction: column; align-items: center; gap: 7px; width: 100%; padding: 8px 4px; color: var(--text-3); font-size: var(--text-s); }
  ol li:not(:first-child) button::before { content: ''; position: absolute; top: 12px; right: 50%; width: 100%; height: 2px; background: var(--control); }
  .dot { position: relative; z-index: 1; width: 10px; height: 10px; background: var(--control-hover, var(--text-3)); }
  ol button:hover { color: var(--text); }
  ol button.here { color: var(--text); font-weight: 700; }
  .here .dot { background: var(--accent); outline: 3px solid var(--bg); }

  .content { padding: 18px var(--gutter) 28px; }
  .head { display: flex; align-items: center; gap: 10px; }
  .spacer { flex: 1; }
  .check { display: flex; align-items: center; gap: 8px; color: var(--text-2); font-size: var(--text-s); }
  .versions { display: flex; flex-wrap: wrap; gap: 6px; margin: 12px 0 16px; }
  .version { height: 32px; padding: 0 12px; background: var(--panel); color: var(--text-2); font-size: var(--text-s); clip-path: var(--stepped); }
  .version:hover { background: var(--raised); color: var(--text); }
  .version.here { background: var(--control); color: var(--text); font-weight: 600; }
</style>
