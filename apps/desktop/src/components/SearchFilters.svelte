<script lang="ts">
  import { Ban, Search } from '@lucide/svelte';
  import type { GameVersion, LoaderKind, SearchCategory } from '../lib/api';
  import { versionList } from '../lib/filters';
  import type { Filters } from '../lib/filters';
  import { loaderName, titleCase } from '../lib/format';

  let {
    filters = $bindable(),
    versions,
    categories,
    usesLoader,
    locked,
    precise,
    sides,
  }: {
    filters: Filters;
    versions: GameVersion[];
    categories: SearchCategory[];
    usesLoader: boolean;
    /** The version and loader come from the instance, so they aren't chosen here. */
    locked: boolean;
    /** Whether this store can leave categories out and look at licenses. */
    precise: boolean;
    /** Whether the kind of content runs on one side or the other. */
    sides: boolean;
  } = $props();

  const LOADERS: LoaderKind[] = ['fabric', 'neoforge', 'forge', 'quilt'];
  const GROUP_NAMES: Record<string, string> = { categories: 'Categories', features: 'Features', resolutions: 'Resolutions', 'performance impact': 'Performance impact', loader: 'Loader' };
  /** Names that a store writes in small letters but that aren't written that way. */
  const NAMES: Record<string, string> = { iris: 'Iris', optifine: 'OptiFine', canvas: 'Canvas', vanilla: 'Vanilla' };
  /** Enough for every version in use, without drawing hundreds of old ones. */
  const SHOWN = 40;

  let findVersion = $state('');
  let snapshots = $state(false);

  const list = $derived(versionList(versions, snapshots, findVersion));
  /** Chosen ones stay in sight whatever the search says. */
  const shown = $derived([...filters.versions, ...list.filter((id) => !filters.versions.includes(id)).slice(0, SHOWN)]);
  const groups = $derived.by(() => {
    const found = new Map<string, SearchCategory[]>();
    for (const category of categories) found.set(category.group, [...(found.get(category.group) ?? []), category]);
    return [...found];
  });

  const flip = <T,>(from: T[], value: T) => (from.includes(value) ? from.filter((other) => other !== value) : [...from, value]);

  function include(id: string) {
    filters = { ...filters, categories: flip(filters.categories, id), excluded: filters.excluded.filter((other) => other !== id) };
  }

  function exclude(id: string) {
    filters = { ...filters, excluded: flip(filters.excluded, id), categories: filters.categories.filter((other) => other !== id) };
  }
</script>

{#if !locked}
  <fieldset>
    <legend class="heading">Minecraft</legend>
    {#if versions.length}
      <label class="search-box find"><Search size={14} /><input class="field" placeholder="Search versions" aria-label="Search versions" bind:value={findVersion} /></label>
      <div class="versions">
        {#each shown as id (id)}
          <label class="check"><input type="checkbox" checked={filters.versions.includes(id)} onchange={() => (filters = { ...filters, versions: flip(filters.versions, id) })} /> <span class="tabular">{id}</span></label>
        {:else}
          <p class="faint small">Nothing found.</p>
        {/each}
      </div>
      <label class="check small"><input type="checkbox" bind:checked={snapshots} /> Show snapshots</label>
    {/if}
  </fieldset>
  {#if usesLoader}
    <fieldset>
      <legend class="heading">Loader</legend>
      {#each LOADERS as name (name)}
        <label class="check"><input type="checkbox" checked={filters.loaders.includes(name)} onchange={() => (filters = { ...filters, loaders: flip(filters.loaders, name) })} /> {loaderName(name)}</label>
      {/each}
    </fieldset>
  {/if}
{/if}
{#if precise && sides}
  <fieldset>
    <legend class="heading">Runs on</legend>
    <label class="check"><input type="radio" name="side" checked={filters.side === ''} onchange={() => (filters = { ...filters, side: '' })} /> Either</label>
    <label class="check"><input type="radio" name="side" checked={filters.side === 'client'} onchange={() => (filters = { ...filters, side: 'client' })} /> Only your game</label>
    <label class="check"><input type="radio" name="side" checked={filters.side === 'server'} onchange={() => (filters = { ...filters, side: 'server' })} /> Only the server</label>
  </fieldset>
{/if}
{#if precise}
  <fieldset>
    <legend class="heading">License</legend>
    <label class="check"><input type="checkbox" checked={filters.openSource} onchange={() => (filters = { ...filters, openSource: !filters.openSource })} /> Open source</label>
  </fieldset>
{/if}
{#each groups as [group, list] (group)}
  <fieldset class="categories">
    <legend class="heading">{GROUP_NAMES[group] ?? titleCase(group)}</legend>
    {#each list as category (category.id)}
      {@const name = NAMES[category.name] ?? titleCase(category.name)}
      {@const out = filters.excluded.includes(category.id)}
      <div class="category" class:out>
        <label class="check">
          <input type="checkbox" checked={filters.categories.includes(category.id)} onchange={() => include(category.id)} />
          <span class="truncate">{name}</span>
        </label>
        {#if precise}
          <button type="button" aria-pressed={out} aria-label="Leave out {name}" title="Leave out" onclick={() => exclude(category.id)}><Ban size={14} /></button>
        {/if}
      </div>
    {/each}
  </fieldset>
{/each}

<style>
  .heading { display: block; margin-bottom: 6px; padding: 0; color: var(--text); font-weight: 600; }
  fieldset { min-width: 0; margin: 0 0 14px; padding: 0; border: 0; }
  .check { display: flex; align-items: center; gap: 9px; min-width: 0; padding: 4px 0; color: var(--text-2); cursor: pointer; }
  .check:hover { color: var(--text); }
  .find { margin-bottom: 4px; }
  .find .field { height: 32px; padding-left: 32px; }
  .versions { max-height: 176px; margin-bottom: 4px; overflow-y: auto; }
  .category { display: flex; align-items: center; gap: 4px; }
  .category .check { flex: 1; }
  .category button { flex: none; display: grid; place-items: center; width: 26px; height: 26px; color: var(--text-3); opacity: 0; }
  .category:hover button, .category button:focus-visible, .out button { opacity: 1; }
  .category button:hover { color: var(--text); }
  .out button, .out button:hover { color: var(--bad); }
  .out .check { color: var(--text-3); text-decoration: line-through; }
</style>
