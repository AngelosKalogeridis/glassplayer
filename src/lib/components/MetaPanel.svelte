<script lang="ts">
  import { fileExt, fileName, fmt, type Item } from "#lib/types.ts";

  let {
    inspected,
    currentId,
    onedit,
  }: {
    inspected: Item | null;
    currentId: number | null;
    onedit: (items: Item[]) => void;
  } = $props();
</script>

<div class="meta-panel no-scrollbar">
  {#if inspected}
    <div class="meta-head">
      <p class="caption">
        {inspected.uid === currentId ? "Now playing" : "Selected song"}
      </p>
      <button
        class="pill"
        onclick={() => inspected && onedit([inspected])}
        title="Edit this song’s tags (F2)">Edit info</button
      >
    </div>
    <div class="meta-list">
      <div class="meta-item">
        <span class="label">Title</span>
        <span class="val">{inspected.title}</span>
      </div>
      <div class="meta-item">
        <span class="label">Artist</span>
        <span class="val">{inspected.artist}</span>
      </div>
      <div class="meta-item">
        <span class="label">Album</span>
        <span class="val">{inspected.album}</span>
      </div>
      <div class="meta-grid">
        <div class="meta-item">
          <span class="label">Duration</span>
          <span class="val">{fmt(inspected.duration)}</span>
        </div>
        <div class="meta-item">
          <span class="label">Format</span>
          <span class="val">{fileExt(inspected.path)}</span>
        </div>
        {#if inspected.year}
          <div class="meta-item">
            <span class="label">Year</span>
            <span class="val">{inspected.year}</span>
          </div>
        {/if}
        {#if inspected.track}
          <div class="meta-item">
            <span class="label">Track</span>
            <span class="val">#{inspected.track}</span>
          </div>
        {/if}
        {#if inspected.genre}
          <div class="meta-item">
            <span class="label">Genre</span>
            <span class="val">{inspected.genre}</span>
          </div>
        {/if}
        {#if inspected.bitrate}
          <div class="meta-item">
            <span class="label">Bitrate</span>
            <span class="val">{inspected.bitrate} kbps</span>
          </div>
        {/if}
        {#if inspected.sample_rate}
          <div class="meta-item">
            <span class="label">Sample Rate</span>
            <span class="val">{inspected.sample_rate} Hz</span>
          </div>
        {/if}
      </div>
      <div class="meta-item">
        <span class="label">File Name</span>
        <span class="val mono">{fileName(inspected.path)}</span>
      </div>
      <div class="meta-item">
        <span class="label">Location</span>
        <span class="val mono path">{inspected.path}</span>
      </div>
    </div>
  {:else}
    <p class="empty">Select or play a song to view its metadata.</p>
  {/if}
</div>

<style>
  .meta-panel {
    flex: 1;
    overflow-y: auto;
    overflow-x: hidden;
    display: flex;
    flex-direction: column;
    padding-block: 12px;
    mask-image: linear-gradient(
      to bottom,
      transparent 0,
      #000 12px,
      #000 calc(100% - 12px),
      transparent 100%
    );
  }
  .meta-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 8px;
  }
  .meta-head .caption {
    margin: 0;
  }
  .meta-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .meta-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }
  .meta-item {
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 14px;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  .meta-item .label {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    opacity: 0.55;
  }
  .meta-item .val {
    font-size: 14px;
    font-weight: 500;
    overflow-wrap: anywhere;
  }
  .meta-item .mono {
    font-family: ui-monospace, SFMono-Regular, Consolas, monospace;
    font-size: 12px;
    opacity: 0.85;
  }
  .meta-item .path {
    word-break: break-all;
    opacity: 0.7;
  }
</style>
