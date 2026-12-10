<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";
  import { fileName, type Editor } from "#lib/types.ts";

  let {
    editor,
    onsave,
    onclose,
  }: {
    editor: Editor;
    onsave: () => void;
    onclose: () => void;
  } = $props();

  async function pickCover() {
    const picked = await open({
      multiple: false,
      filters: [
        {
          name: "Images",
          extensions: ["jpg", "jpeg", "png", "webp", "gif"],
        },
      ],
    });
    if (typeof picked === "string") {
      editor.coverPath = picked;
      editor.removeCover = false;
    }
  }

  function clearCover() {
    editor.coverPath = null;
    editor.coverPreview = null;
    editor.removeCover = true;
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div
  class="overlay"
  onclick={(e) => {
    if (e.target === e.currentTarget && !editor.busy) onclose();
  }}
>
  <div
    class="help editor glass"
    role="dialog"
    aria-modal="true"
    aria-labelledby="edit-title"
  >
    <form
      class="edit-form"
      onsubmit={(e) => {
        e.preventDefault();
        onsave();
      }}
    >
      <header>
        <h3 id="edit-title">
          {editor.items.length === 1
            ? "Edit song info"
            : `Edit ${editor.items.length} songs`}
        </h3>
        <button
          type="button"
          class="icon-btn"
          aria-label="Close"
          disabled={editor.busy}
          onclick={onclose}>✕</button
        >
      </header>
      {#if editor.items.length > 1}
        <p class="caption">
          Only the fields you fill in change, on every selected song.
        </p>
      {/if}

      <div class="cover-row">
        <div class="cover-box">
          {#if editor.coverPreview && !editor.removeCover && !editor.coverPath}
            <img src={editor.coverPreview} alt="" />
          {:else if editor.coverPath}
            <div class="cover-picked" title={editor.coverPath}>NEW</div>
          {:else}
            <div class="cover-empty">♪</div>
          {/if}
        </div>
        <div class="cover-info">
          <span class="cover-label">
            {#if editor.coverPath}
              New cover: {fileName(editor.coverPath)}
            {:else if editor.removeCover}
              Cover will be removed
            {:else if editor.coverPreview}
              Embedded artwork
            {:else}
              No cover art
            {/if}
          </span>
          <div class="cover-btns">
            <button
              type="button"
              class="pill"
              disabled={editor.busy}
              onclick={pickCover}>Choose cover…</button
            >
            {#if editor.coverPreview || editor.coverPath || editor.items.length > 1}
              <button
                type="button"
                class="pill danger"
                disabled={editor.busy}
                onclick={clearCover}>Remove</button
              >
            {/if}
          </div>
        </div>
      </div>

      <div class="edit-grid">
        {#if editor.items.length === 1}
          <label class="wide"
            >Title
            <input
              id="edit-first"
              type="text"
              bind:value={editor.form.title}
            /></label
          >
        {/if}
        <label
          >Artist
          <input
            id={editor.items.length > 1 ? "edit-first" : undefined}
            type="text"
            placeholder={editor.items.length > 1 ? "Keep as is" : ""}
            bind:value={editor.form.artist}
          /></label
        >
        <label
          >Album
          <input
            type="text"
            placeholder={editor.items.length > 1 ? "Keep as is" : ""}
            bind:value={editor.form.album}
          /></label
        >
        <label
          >Year
          <input
            type="text"
            inputmode="numeric"
            placeholder={editor.items.length > 1 ? "Keep as is" : ""}
            bind:value={editor.form.year}
          /></label
        >
        {#if editor.items.length === 1}
          <label
            >Track number
            <input
              type="text"
              inputmode="numeric"
              bind:value={editor.form.track}
            /></label
          >
        {/if}
        <label class:wide={editor.items.length === 1}
          >Genre
          <input
            type="text"
            placeholder={editor.items.length > 1 ? "Keep as is" : ""}
            bind:value={editor.form.genre}
          /></label
        >
      </div>
      {#if editor.error}<p class="edit-error">{editor.error}</p>{/if}
      <p class="menu-hint">
        Changes are written into the file’s tags (ID3v2.3 for MP3).
      </p>
      <div class="edit-actions">
        <button
          type="button"
          class="pill"
          disabled={editor.busy}
          onclick={onclose}>Cancel</button
        >
        <button type="submit" class="pill primary" disabled={editor.busy}
          >{editor.busy ? "Saving…" : "Save"}</button
        >
      </div>
    </form>
  </div>
</div>

<style>
  .editor {
    width: min(460px, 92vw);
  }
  .edit-form {
    display: flex;
    flex-direction: column;
  }
  .cover-row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px;
    margin-bottom: 4px;
    border-radius: 14px;
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.08);
  }
  .cover-box {
    width: 56px;
    height: 56px;
    border-radius: 10px;
    overflow: hidden;
    flex: none;
    background: rgba(255, 255, 255, 0.1);
    display: grid;
    place-items: center;
  }
  .cover-box img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .cover-empty {
    font-size: 20px;
    opacity: 0.45;
  }
  .cover-picked {
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.06em;
    color: #b7f5c8;
  }
  .cover-info {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
    flex: 1;
  }
  .cover-label {
    font-size: 12px;
    opacity: 0.8;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .cover-btns {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .edit-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
    margin: 10px 0 4px;
  }
  .edit-grid label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 11px;
    font-weight: 600;
    opacity: 0.85;
  }
  .edit-grid label.wide {
    grid-column: 1 / -1;
  }
  .edit-grid input {
    background: rgba(0, 0, 0, 0.28);
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 10px;
    padding: 8px 10px;
    color: #fff;
    font: inherit;
    font-size: 13px;
    font-weight: 400;
    outline: none;
  }
  .edit-grid input:focus {
    border-color: rgba(255, 255, 255, 0.4);
  }
  .edit-error {
    margin: 6px 0 0;
    font-size: 12px;
    color: #ff9a9a;
  }
  .edit-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 14px;
  }
</style>
