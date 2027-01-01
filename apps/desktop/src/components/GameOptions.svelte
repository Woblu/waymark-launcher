<script lang="ts">
  import { Link2 } from '@lucide/svelte';
  import type { GameOption } from '../lib/api';
  import { FROM_MODS, clashes, rowsFor, stored } from '../lib/game-options';
  import type { Row, Section, Words } from '../lib/game-options';
  import KeyButton from './KeyButton.svelte';

  /**
   * The game's settings with the control each one needs. `onset` gets a value the
   * way options.txt stores it. With `onshare`, each row also has a box for
   * whether that setting is shared.
   */
  let {
    options,
    legacy,
    words,
    languages,
    onset,
    onshare,
  }: {
    options: GameOption[];
    legacy: boolean;
    words: Words;
    languages: [string, string][];
    onset: (key: string, value: string) => void;
    onshare?: (key: string, on: boolean) => void;
  } = $props();

  const SECTIONS: { id: Section; label: string }[] = [
    { id: 'video', label: 'Video' },
    { id: 'sound', label: 'Sound' },
    { id: 'controls', label: 'Controls' },
    { id: 'chat', label: 'Chat' },
    { id: 'accessibility', label: 'Accessibility' },
    { id: 'skin', label: 'Skin' },
    { id: 'other', label: 'Other' },
  ];

  let chosen = $state<Section>('video');
  let text = $state('');

  const rows = $derived(rowsFor(options, words));
  const present = $derived(SECTIONS.filter((section) => rows.some((row) => row.section === section.id)));
  const section = $derived(present.some((each) => each.id === chosen) ? chosen : present[0]?.id);
  const taken = $derived(clashes(rows));
  const find = $derived(text.trim().toLowerCase());
  const shown = $derived(find ? rows.filter((row) => row.label.toLowerCase().includes(find) || row.key.toLowerCase().includes(find)) : rows.filter((row) => row.section === section));
  /** Rows under their headings, in order. */
  const groups = $derived.by(() => {
    const found: { title: string; rows: Row[] }[] = [];
    for (const row of shown) {
      const last = found.at(-1);
      if (last && last.title === row.group) last.rows.push(row);
      else found.push({ title: row.group, rows: [row] });
    }
    return found;
  });

  const set = (row: Row, value: string) => onset(row.key, row.quoted ? `"${value}"` : value);
</script>

<div class="tools">
  <input class="field search" type="search" placeholder="Search settings" aria-label="Search settings" bind:value={text} />
</div>
{#if !find}
  <div class="tabs" role="tablist">
    {#each present as each (each.id)}
      <button type="button" role="tab" aria-selected={each.id === section} class:active={each.id === section} onclick={() => (chosen = each.id)}>{each.label}</button>
    {/each}
  </div>
{/if}

{#if find && !shown.length}<p class="muted none">No settings match.</p>{/if}

{#each groups as group, at (at)}
  {#if group.title === FROM_MODS}<h3 class="group-title">From your mods</h3>{:else if group.title}<h3 class="group-title selectable">{group.title}</h3>{/if}
  <div class="group" class:first={!group.title}>
    {#each group.rows as row (row.key)}
      {@const id = `option-${row.key}`}
      {@const same = taken.get(row.key)}
      <div class="option">
        {#if onshare}
          <input type="checkbox" checked={row.shared} aria-label="Share this setting" title="Share this setting" onchange={(event) => onshare?.(row.key, event.currentTarget.checked)} />
        {/if}
        <label class="what" for={id} title={row.key}>
          <span class="selectable">{row.label}</span>
          {#if row.shared && !onshare}<span class="shared" title="Shared with your other instances"><Link2 size={13} aria-hidden="true" /></span>{/if}
          {#if same}<span class="clash small">Also used by <span class="selectable">{same.join(', ')}</span></span>{/if}
        </label>
        <div class="control">
          {#if row.control.kind === 'toggle'}
            <input {id} class="switch" type="checkbox" checked={row.value === 'true'} onchange={(event) => set(row, String(event.currentTarget.checked))} />
          {:else if row.control.kind === 'choice'}
            <select {id} class="field selectable" value={row.value} onchange={(event) => set(row, event.currentTarget.value)}>
              {#each row.control.choices as choice (choice.value)}<option value={choice.value}>{(choice.name && words[choice.name]) || choice.plain}</option>{/each}
            </select>
          {:else if row.control.kind === 'range'}
            {@const control = row.control}
            {@const value = Number(row.value)}
            <input {id} type="range" min={Math.min(control.min, value)} max={Math.max(control.max, value)} step={control.step} {value} oninput={(event) => set(row, stored(control, event.currentTarget.valueAsNumber))} />
            <span class="amount tabular selectable">{control.show(value, words)}</span>
          {:else if row.control.kind === 'key'}
            <KeyButton value={row.value} name={row.label} {legacy} {words} onset={(value) => set(row, value)} />
          {:else if row.control.kind === 'language' && languages.length}
            <select {id} class="field selectable" value={row.value.toLowerCase()} onchange={(event) => set(row, event.currentTarget.value)}>
              {#if !languages.some(([code]) => code === row.value.toLowerCase())}<option value={row.value.toLowerCase()}>{row.value}</option>{/if}
              {#each languages as [code, name] (code)}<option value={code}>{name}</option>{/each}
            </select>
          {:else}
            <input {id} class="field mono" value={row.value} onchange={(event) => set(row, event.currentTarget.value)} />
          {/if}
        </div>
      </div>
    {/each}
  </div>
{/each}

<style>
  .tools { margin-bottom: 6px; }
  .search { max-width: 320px; }
  .tabs { margin-bottom: 12px; }
  .none { padding: 14px 0; }
  .group { padding: 2px 16px; }
  .first { margin-top: 0; }
  .option { display: flex; align-items: center; gap: 12px; min-height: 48px; padding: 6px 0; }
  .option + .option { border-top: 1px solid var(--line); }
  .what { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .shared { display: inline-flex; margin-left: 6px; color: var(--text-3); vertical-align: -2px; }
  .clash { display: block; color: var(--warn); }
  .control { flex: none; display: flex; align-items: center; justify-content: flex-end; gap: 10px; width: 250px; }
  .control input[type='range'] { flex: 1; min-width: 0; }
  .amount { flex: none; min-width: 72px; text-align: right; }
</style>
