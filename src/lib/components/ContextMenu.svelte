<script lang="ts">
  import { clickOutside, focusFirst } from "#lib/actions.ts";
  import type { Item, Playlist } from "#lib/types.ts";

  let {
    x,
    y,
    scope,
    picked,
    currentId,
    allFavorited,
    playlists,
    activeTab,
    activePlaylistId,
    onclose,
    onplaySelection,
    onplayAfterCurrent,
    onaddToQueue,
    onplayItem,
    onedit,
    ontoggleFavorite,
    onaddToPlaylist,
    onremove,
  }: {
    x: number;
    y: number;
    scope: "library" | "queue";
    picked: Item[];
    currentId: number | null;
    allFavorited: boolean;
    playlists: Playlist[];
    activeTab: string;
    activePlaylistId: string | null;
    onclose: () => void;
    onplaySelection: () => void;
    onplayAfterCurrent: (items: Item[]) => void;
    onaddToQueue: (items: Item[]) => void;
    onplayItem: (uid: number) => void;
    onedit: (items: Item[]) => void;
    ontoggleFavorite: (items: Item[]) => void;
    onaddToPlaylist: (playlistId: string, items: Item[]) => void;
    onremove: (scope: "library" | "queue", items: Item[]) => void;
  } = $props();

  const onlyCurrentPicked = $derived(
    picked.length === 1 && currentId !== null && picked[0].uid === currentId,
  );

  const removeLabel = $derived(
    scope === "queue"
      ? "Remove from queue"
      : activeTab === "favorites"
        ? "Remove from Favorites"
        : activePlaylistId
          ? "Remove from playlist"
          : "Remove from library",
  );

  function ctxDo(action: (s: "library" | "queue", items: Item[], plId: string | null) => void) {
    // Capture reactive props BEFORE onclose() unmounts/nulls ctx in parent!
    const currentScope = scope;
    const currentPicked = [...picked];
    const currentPl = activePlaylistId;
    onclose();
    action(currentScope, currentPicked, currentPl);
  }

  function ctxKey(e: KeyboardEvent) {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const items = [
      ...(e.currentTarget as HTMLElement).querySelectorAll<HTMLButtonElement>(
        "button:not(:disabled)",
      ),
    ];
    if (!items.length) return;
    const i = items.indexOf(document.activeElement as HTMLButtonElement);
    const step = e.key === "ArrowDown" ? 1 : -1;
    items[(i + step + items.length) % items.length].focus();
  }
</script>

<div
  class="ctx-menu glass"
  role="menu"
  tabindex="-1"
  style:left="{x}px"
  style:top="{y}px"
  use:clickOutside={onclose}
  use:focusFirst
  onkeydown={ctxKey}
>
  <div class="ctx-head">
    {picked.length === 1 ? picked[0].title : `${picked.length} songs`}
  </div>
  {#if scope === "library"}
    <button role="menuitem" onclick={() => ctxDo(() => onplaySelection())}>
      {picked.length > 1 ? "Play selected" : "Play from here"}
    </button>
    <button
      role="menuitem"
      disabled={onlyCurrentPicked}
      onclick={() => ctxDo((_, items) => onplayAfterCurrent(items))}
    >
      Play after current song
    </button>
    <button role="menuitem" onclick={() => ctxDo((_, items) => onaddToQueue(items))}>
      Add to queue
    </button>
  {:else}
    <button
      role="menuitem"
      onclick={() => ctxDo((_, items) => items[0] && onplayItem(items[0].uid))}
    >
      Play
    </button>
    <button
      role="menuitem"
      disabled={onlyCurrentPicked}
      onclick={() => ctxDo((_, items) => onplayAfterCurrent(items))}
    >
      Play after current song
    </button>
  {/if}
  <button
    role="menuitem"
    onclick={() => ctxDo((_, items) => ontoggleFavorite(items))}
  >
    {allFavorited ? "Remove from Favorites" : "Add to Favorites"}
    <span class="hint">{allFavorited ? "♥" : "♡"}</span>
  </button>

  {#if playlists.length}
    <div class="ctx-sep"></div>
    <div class="ctx-head">Add to playlist</div>
    {#each playlists as pl (pl.id)}
      {#if pl.id !== activePlaylistId}
        <button
          role="menuitem"
          onclick={() => ctxDo((_, items) => onaddToPlaylist(pl.id, items))}
        >
          <span class="pl-name">{pl.name}</span>
          <span class="hint">+</span>
        </button>
      {/if}
    {/each}
  {/if}

  <div class="ctx-sep"></div>
  <button role="menuitem" onclick={() => ctxDo((_, items) => onedit(items))}>
    Edit info & cover… <span class="hint">F2</span>
  </button>
  <button
    class="danger"
    role="menuitem"
    onclick={() => ctxDo((s, items) => onremove(s, items))}
  >
    {removeLabel}
    <span class="hint">Del</span>
  </button>
</div>

<style>
  .ctx-menu {
    position: fixed;
    z-index: 40;
    width: 244px;
    max-height: 75vh;
    overflow-y: auto;
    padding: 6px;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 2px;
    border-radius: 14px;
    background: rgba(28, 28, 42, 0.94);
    transform-origin: top left;
    animation: pop-in 0.14s cubic-bezier(0.22, 1, 0.36, 1);
    outline: none;
  }
  .ctx-head {
    padding: 6px 10px 4px;
    font-size: 11px;
    opacity: 0.55;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .ctx-menu button {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    background: none;
    border: 0;
    color: inherit;
    font: inherit;
    font-size: 13px;
    text-align: left;
    padding: 8px 10px;
    border-radius: 10px;
    cursor: pointer;
  }
  .pl-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ctx-menu button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .ctx-menu button:hover:not(:disabled),
  .ctx-menu button:focus-visible:not(:disabled) {
    background: rgba(255, 255, 255, 0.12);
    outline: none;
  }
  .ctx-menu button.danger:hover,
  .ctx-menu button.danger:focus-visible {
    color: #ff8f8f;
  }
  .ctx-menu .hint {
    font-size: 11px;
    opacity: 0.5;
    flex: none;
  }
  .ctx-sep {
    height: 1px;
    margin: 4px 6px;
    background: rgba(255, 255, 255, 0.1);
  }
</style>
