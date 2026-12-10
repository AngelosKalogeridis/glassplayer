<script lang="ts">
  import type { Item, Line } from "#lib/types.ts";

  let {
    current,
    lyrics,
    synced,
    activeLine,
    lyricsSource,
    lyricsDelay,
    lyricsBusy,
    embedLyricsPref = $bindable(),
    lyricsEl = $bindable(),
    onembed,
    onfind,
    onnudge,
    onsaveDelay,
    oncopy,
    onexport,
    onremove,
    onseek,
  }: {
    current: Item | null;
    lyrics: Line[];
    synced: boolean;
    activeLine: number;
    lyricsSource: "embedded" | "file" | null;
    lyricsDelay: number;
    lyricsBusy: boolean;
    embedLyricsPref: boolean;
    lyricsEl: HTMLElement | undefined;
    onembed: () => void;
    onfind: (timedOnly: boolean) => void;
    onnudge: (by: number) => void;
    onsaveDelay: () => void;
    oncopy: () => void;
    onexport: () => void;
    onremove: () => void;
    onseek: (t: number) => void;
  } = $props();
</script>

{#if lyrics.length}
  <p class="caption lyrics-status">
    {synced ? "Synced lyrics" : "Plain lyrics (no timing)"}
    {#if lyricsSource === "embedded"}
      · in the song file
    {:else if lyricsSource === "file"}
      · from a .lrc file
      <button class="link-btn" onclick={onembed} disabled={lyricsBusy}
        >Move into song</button
      >
    {/if}
    {#if !synced}
      <button class="link-btn" onclick={() => onfind(true)} disabled={lyricsBusy}
        >{lyricsBusy ? "Searching…" : "Look for timed lyrics"}</button
      >
    {/if}
  </p>
  <div class="lyrics-tools">
    {#if synced}
      <span class="nudge" title="Shift the lyrics if they run early or late">
        <button
          class="nudge-btn"
          onclick={() => onnudge(-0.5)}
          aria-label="Show lyrics earlier">−</button
        >
        <span>{lyricsDelay > 0 ? "+" : ""}{lyricsDelay.toFixed(1)} s</span>
        <button
          class="nudge-btn"
          onclick={() => onnudge(0.5)}
          aria-label="Show lyrics later">+</button
        >
      </span>
      {#if lyricsDelay !== 0}
        <button
          class="pill"
          onclick={onsaveDelay}
          disabled={lyricsBusy}
          title="Write this shift into the lyrics for good">Save timing</button
        >
      {/if}
    {/if}
    {#if lyricsSource}
      <button
        class="link-btn"
        onclick={oncopy}
        disabled={lyricsBusy}
        title="Copy lyrics to clipboard">Copy</button
      >
      <button
        class="link-btn"
        onclick={onexport}
        disabled={lyricsBusy}
        title="Extract lyrics as a .lrc or .txt file">Extract…</button
      >
      <button
        class="link-btn danger"
        onclick={onremove}
        disabled={lyricsBusy}>Remove</button
      >
    {/if}
  </div>
{/if}

<div class="lyrics no-scrollbar" bind:this={lyricsEl}>
  {#each lyrics as l, i}
    {#if synced}
      <button
        class="line"
        class:active={i === activeLine}
        data-i={i}
        onclick={() => onseek((l.t ?? 0) + lyricsDelay)}
        >{l.text || "♪"}</button
      >
    {:else}
      <p class="plain">{l.text}</p>
    {/if}
  {:else}
    <div class="empty lyrics-empty">
      <p>
        {current ? "No lyrics found for this song." : "Lyrics appear here."}
      </p>
      {#if current}
        <button
          class="pill"
          onclick={() => onfind(false)}
          disabled={lyricsBusy}
        >
          {lyricsBusy ? "Searching…" : "Find lyrics online"}
        </button>
        <label class="check">
          <input type="checkbox" bind:checked={embedLyricsPref} />
          <span>Embed in the song file (permanent)</span>
        </label>
        <small>
          Embedding writes the lyrics into the song’s own tags for good. Without
          it they are kept as a .lrc file next to the song, which you can delete
          or embed later.
        </small>
      {/if}
    </div>
  {/each}
</div>

<style>
  .lyrics {
    position: relative;
    flex: 1;
    min-width: 0;
    overflow-y: auto;
    overflow-x: hidden;
    padding: 20vh 6px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    mask-image: linear-gradient(transparent, #000 12%, #000 88%, transparent);
  }
  .line {
    background: none;
    border: none;
    text-align: left;
    cursor: pointer;
    font-size: 18px;
    font-weight: 600;
    line-height: 1.4;
    padding: 6px 8px;
    border-radius: 10px;
    opacity: 0.35;
    width: 100%;
    box-sizing: border-box;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    word-break: break-word;
    transition:
      opacity 0.2s,
      background 0.2s;
  }
  .line:hover {
    opacity: 0.7;
    background: rgba(255, 255, 255, 0.05);
  }
  .line.active {
    opacity: 1;
    background: rgba(255, 255, 255, 0.1);
  }
  .plain {
    margin: 0;
    font-size: 15px;
    line-height: 1.6;
    opacity: 0.85;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    word-break: break-word;
  }
  .lyrics-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
  }
  .lyrics-empty p {
    margin: 0;
  }
  .lyrics-empty small {
    max-width: 240px;
    font-size: 11px;
    line-height: 1.5;
    opacity: 0.6;
  }
  .lyrics-status {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .nudge {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-variant-numeric: tabular-nums;
  }
  .nudge-btn {
    width: 22px;
    height: 22px;
    padding: 0;
    line-height: 1;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.2);
    background: rgba(255, 255, 255, 0.08);
    color: inherit;
    cursor: pointer;
  }
  .nudge-btn:hover {
    background: rgba(255, 255, 255, 0.2);
  }
  .lyrics-tools {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    margin: 0 0 8px;
    font-size: 12px;
  }
</style>
