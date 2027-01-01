<script lang="ts">
  // What a version of a shared instance adds, updates and removes.
  import type { SharedChange } from '../lib/api';

  let { changes, configs = 0, plain = false }: { changes: SharedChange[]; configs?: number; plain?: boolean } = $props();

  const LABELS = { added: 'Added', updated: 'Updated', removed: 'Removed' };
</script>

<ul class="changes">
  {#each changes as change, index (index)}
    <li>
      {#if !plain}<span class="kind {change.change}">{LABELS[change.change]}</span>{/if}
      <span class="selectable what truncate">{change.name}</span>
      {#if change.unknown}<span class="unknown">Not on a store</span>{/if}
      <span class="selectable version truncate">{change.change === 'updated' && change.from && change.to && change.from !== change.to ? `${change.from} → ${change.to}` : (change.to ?? change.from ?? '')}</span>
    </li>
  {/each}
  {#if configs}<li class="faint">{configs === 1 ? '1 settings file' : `${configs} settings files`}</li>{/if}
</ul>

<style>
  .changes { margin: 10px 0 12px; padding: 4px 12px; max-height: 260px; overflow: auto; background: var(--control); font-size: var(--text-s); list-style: none; }
  li { display: flex; align-items: baseline; gap: 10px; padding: 5px 0; }
  .kind { flex: none; min-width: 74px; font-weight: 600; }
  .added { color: var(--good); }
  .updated { color: var(--info); }
  .removed { color: var(--bad); }
  .what { flex: 1; min-width: 0; }
  .unknown { flex: none; color: var(--warn); font-size: var(--text-xs); }
  .version { max-width: 45%; color: var(--text-3); font-size: var(--text-xs); }
</style>
