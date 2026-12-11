<script lang="ts">
  import { fade, fly, type TransitionConfig } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { lazyCover } from "#lib/actions.ts";
  import { coverKey, type Item, type Line, type Meta } from "#lib/types.ts";
  import MetaPanel from "./MetaPanel.svelte";
  import LyricsPanel from "./LyricsPanel.svelte";
  import GlassScrollbar from "./GlassScrollbar.svelte";

  type CrossfadeFn = (
    node: Element,
    params: { key: unknown },
  ) => () => TransitionConfig;

  let {
    queue,
    selection,
    cursor,
    currentId,
    current,
    inspected,
    cover,
    thumbs,
    showLeft,
    showRight,
    rightTab = $bindable(),
    lyrics,
    synced,
    activeLine,
    lyricsSource,
    lyricsDelay,
    lyricsBusy,
    embedLyricsPref = $bindable(),
    queueListEl = $bindable(),
    lyricsEl = $bindable(),
    send,
    receive,
    onensureThumb,
    onclearQueue,
    onrevealCurrent,
    onremoveSelected,
    ondeselect,
    onlistKey,
    onrowClick,
    onplayItem,
    onopenContext,
    onmoveItems,
    onreorderTo,
    onremoveQueueRow,
    ontargets,
    onopenLibrary,
    onopenEditor,
    onembedLyrics,
    onfindLyrics,
    onnudgeLyrics,
    onsaveDelay,
    oncopyLyrics,
    onexportLyrics,
    onremoveLyrics,
    onseekTo,
  }: {
    queue: Item[];
    selection: Set<number>;
    cursor: number | null;
    currentId: number | null;
    current: Item | null;
    inspected: Item | null;
    cover: string | null;
    thumbs: Record<string, string | null>;
    showLeft: boolean;
    showRight: boolean;
    rightTab: "meta" | "lrc";
    lyrics: Line[];
    synced: boolean;
    activeLine: number;
    lyricsSource: "embedded" | "file" | null;
    lyricsDelay: number;
    lyricsBusy: boolean;
    embedLyricsPref: boolean;
    queueListEl: HTMLUListElement | undefined;
    lyricsEl: HTMLElement | undefined;
    send: CrossfadeFn;
    receive: CrossfadeFn;
    onensureThumb: (t: Meta) => void;
    onclearQueue: () => void;
    onrevealCurrent: () => void;
    onremoveSelected: () => void;
    ondeselect: () => void;
    onlistKey: (e: KeyboardEvent) => void;
    onrowClick: (e: MouseEvent, t: Item) => void;
    onplayItem: (uid: number) => void;
    onopenContext: (e: MouseEvent, t: Item, scope: "library" | "queue") => void;
    onmoveItems: (uids: Set<number>, dir: -1 | 1) => void;
    onreorderTo: (uids: Set<number>, targetIndex: number) => void;
    onremoveQueueRow: (uids: Set<number>) => void;
    ontargets: (t: Item) => Set<number>;
    onopenLibrary: () => void;
    onopenEditor: (items: Item[]) => void;
    onembedLyrics: () => void;
    onfindLyrics: (timedOnly: boolean) => void;
    onnudgeLyrics: (by: number) => void;
    onsaveDelay: () => void;
    oncopyLyrics: () => void;
    onexportLyrics: () => void;
    onremoveLyrics: () => void;
    onseekTo: (t: number) => void;
  } = $props();

  const hasThumb = (t: Meta) => coverKey(t) in thumbs;

  function queueScrubLabel(ratio: number): string {
    const n = queue.length;
    if (!n) return "";
    const idx = Math.min(n - 1, Math.max(0, Math.round(ratio * (n - 1))));
    return `#${idx + 1} / ${n}`;
  }

  // Pointer drag-and-drop queue reordering
  let dragUids = $state<Set<number> | null>(null);
  let dropIdx = $state<number | null>(null);

  function startQueueDrag(e: PointerEvent, t: Item) {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    dragUids = ontargets(t);
    const i = queue.findIndex((x) => x.uid === t.uid);
    dropIdx = i >= 0 ? i : null;

    const onMove = (ev: PointerEvent) => {
      if (!queueListEl) return;
      const rows = [
        ...queueListEl.querySelectorAll<HTMLElement>("li[data-uid]"),
      ];
      let target = rows.length;
      for (let idx = 0; idx < rows.length; idx++) {
        const r = rows[idx].getBoundingClientRect();
        if (ev.clientY < r.top + r.height / 2) {
          target = idx;
          break;
        }
      }
      dropIdx = target;
    };

    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      if (dragUids && dropIdx !== null) {
        onreorderTo(dragUids, dropIdx);
      }
      dragUids = null;
      dropIdx = null;
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  }
</script>

<div
  class="layout"
  in:fly={{ y: 16, duration: 220, easing: cubicOut }}
  out:fade={{ duration: 130 }}
>
  <!-- Left Sidepanel: Queue -->
  <aside
    class="glass side left-panel"
    class:collapsed={!showLeft}
    inert={!showLeft}
    aria-hidden={!showLeft}
  >
    <div class="panel-inner">
      <div class="side-header">
        <h2>
          Queue {#if queue.length}<span class="count">{queue.length}</span>{/if}
        </h2>
        <div class="header-tools">
          <button
            class="pill"
            onclick={onclearQueue}
            disabled={!queue.length}
            title="Empty the queue (the library is kept)">Clear</button
          >
          <button
            class="icon-btn"
            title="Show playing song"
            aria-label="Show playing song"
            disabled={currentId === null}
            onclick={onrevealCurrent}
          >
            <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"
              ><rect
                x="2"
                y="7"
                width="2.6"
                height="7"
                rx="1.3"
                fill="currentColor"
              /><rect
                x="6.7"
                y="2"
                width="2.6"
                height="12"
                rx="1.3"
                fill="currentColor"
              /><rect
                x="11.4"
                y="5"
                width="2.6"
                height="9"
                rx="1.3"
                fill="currentColor"
              /></svg
            >
          </button>
        </div>
      </div>

      {#if selection.size > 1}
        <div class="selbar">
          <span>{selection.size} selected</span>
          <div>
            <button class="pill danger" onclick={onremoveSelected}
              >Remove</button
            >
            <button class="pill" onclick={ondeselect}>Deselect</button>
          </div>
        </div>
      {/if}

      <div class="list-wrap">
        <ul
          id="queue-list"
          class="queue-list no-scrollbar"
          class:reordering={dragUids !== null}
          role="listbox"
          aria-multiselectable="true"
          aria-label="Queue"
          tabindex="0"
          bind:this={queueListEl}
          onkeydown={onlistKey}
        >
        {#each queue as t, i (t.uid)}
          <li
            class:active={t.uid === currentId}
            class:selected={selection.has(t.uid)}
            class:cursor={t.uid === cursor}
            class:dragging-row={dragUids?.has(t.uid) ?? false}
            class:drop-before={dropIdx === i}
            class:drop-after={dropIdx === queue.length && i === queue.length - 1}
            data-uid={t.uid}
            use:lazyCover={{
              track: t,
              hasCover: hasThumb,
              load: onensureThumb,
            }}
          >
            <!-- svelte-ignore a11y_click_events_have_key_events, a11y_interactive_supports_focus -->
            <div
              class="row"
              role="option"
              aria-selected={selection.has(t.uid)}
              onclick={(e) => onrowClick(e, t)}
              ondblclick={() => onplayItem(t.uid)}
              oncontextmenu={(e) => onopenContext(e, t, "queue")}
            >
              <span
                class="drag-handle"
                title="Drag to reorder"
                aria-hidden="true"
                onpointerdown={(e) => startQueueDrag(e, t)}>⋮⋮</span
              >
              {#if thumbs[coverKey(t)]}<img
                  src={thumbs[coverKey(t)]}
                  alt=""
                />{:else}<div class="ph"></div>{/if}
              <span class="meta-text">
                <b>{t.title}</b>
                <small>{t.artist}</small>
              </span>
              <div class="row-actions">
                <button
                  class="mini-btn"
                  title="Play"
                  onclick={(e) => {
                    e.stopPropagation();
                    onplayItem(t.uid);
                  }}>▶</button
                >
                <button
                  class="mini-btn"
                  title="Move up (Alt+↑)"
                  disabled={i === 0}
                  onclick={(e) => {
                    e.stopPropagation();
                    onmoveItems(ontargets(t), -1);
                  }}>↑</button
                >
                <button
                  class="mini-btn"
                  title="Move down (Alt+↓)"
                  disabled={i === queue.length - 1}
                  onclick={(e) => {
                    e.stopPropagation();
                    onmoveItems(ontargets(t), 1);
                  }}>↓</button
                >
                <button
                  class="mini-btn danger"
                  title="Remove from queue (Del)"
                  aria-label="Remove from queue"
                  onclick={(e) => {
                    e.stopPropagation();
                    onremoveQueueRow(ontargets(t));
                  }}>✕</button
                >
              </div>
            </div>
          </li>
        {:else}
          <li class="queue-empty">
            <p class="empty">
              The queue is empty.<br />Play a song from the Library, or add
              songs with +.
            </p>
            <button class="pill" onclick={onopenLibrary}>Open Library</button>
          </li>
        {/each}
        </ul>
        <GlassScrollbar
          target={queueListEl}
          controlsId="queue-list"
          itemCount={queue.length}
          labelForRatio={queueScrubLabel}
        />
      </div>
    </div>
  </aside>

  <!-- Center Stage: Now Playing (Hero Cover Target) -->
  <section class="stage">
    <div
      class="hero-art-slot"
      in:receive={{ key: "hero-cover" }}
      out:send={{ key: "hero-cover" }}
    >
      {#if cover}
        <img class="art" src={cover} alt="Album cover" />
      {:else}
        <div class="art glass"></div>
      {/if}
    </div>

    <h1 title={current?.title ?? ""}>
      {current?.title ?? "Nothing playing"}
    </h1>
    <p title={current ? `${current.artist} – ${current.album}` : ""}>
      {current
        ? `${current.artist} – ${current.album}`
        : "Add some music to begin"}
    </p>
  </section>

  <!-- Right Sidepanel: Metadata & LRC Tabs -->
  <aside
    class="glass side right-panel"
    class:collapsed={!showRight}
    inert={!showRight}
    aria-hidden={!showRight}
  >
    <div class="panel-inner">
      <div class="right-header">
        <div class="tabs" role="tablist">
          <button
            role="tab"
            class="tab"
            class:active={rightTab === "meta"}
            aria-selected={rightTab === "meta"}
            onclick={() => (rightTab = "meta")}
          >
            Info
          </button>
          <button
            role="tab"
            class="tab"
            class:active={rightTab === "lrc"}
            aria-selected={rightTab === "lrc"}
            onclick={() => (rightTab = "lrc")}
          >
            Lyrics
          </button>
        </div>
      </div>

      {#if rightTab === "meta"}
        <MetaPanel {inspected} {currentId} onedit={onopenEditor} />
      {:else}
        <LyricsPanel
          {current}
          {lyrics}
          {synced}
          {activeLine}
          {lyricsSource}
          {lyricsDelay}
          {lyricsBusy}
          bind:embedLyricsPref
          bind:lyricsEl
          onembed={onembedLyrics}
          onfind={onfindLyrics}
          onnudge={onnudgeLyrics}
          onsaveDelay={onsaveDelay}
          oncopy={oncopyLyrics}
          onexport={onexportLyrics}
          onremove={onremoveLyrics}
          onseek={onseekTo}
        />
      {/if}
    </div>
  </aside>
</div>

<style>
  .layout {
    height: 100%;
    min-height: 0;
    display: flex;
    gap: 14px;
    overflow: visible;
  }
  .side {
    display: flex;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    box-sizing: border-box;
    overflow: hidden;
    transition:
      width 0.34s cubic-bezier(0.22, 1, 0.36, 1),
      flex-basis 0.34s cubic-bezier(0.22, 1, 0.36, 1),
      margin 0.34s cubic-bezier(0.22, 1, 0.36, 1),
      opacity 0.26s ease,
      transform 0.34s cubic-bezier(0.22, 1, 0.36, 1),
      border-width 0.34s ease;
  }
  .panel-inner {
    padding: 16px;
    display: flex;
    flex-direction: column;
    height: 100%;
    box-sizing: border-box;
    min-height: 0;
  }
  .left-panel {
    flex: 0 0 300px;
    width: 300px;
  }
  .left-panel .panel-inner {
    width: 300px;
  }
  .left-panel.collapsed {
    flex: 0 0 0px;
    width: 0px;
    margin-right: -14px;
    opacity: 0;
    transform: translateX(-40px);
    border-width: 0px;
    pointer-events: none;
  }
  .right-panel {
    flex: 0 0 340px;
    width: 340px;
  }
  .right-panel .panel-inner {
    width: 340px;
  }
  .right-panel.collapsed {
    flex: 0 0 0px;
    width: 0px;
    margin-left: -14px;
    opacity: 0;
    transform: translateX(40px);
    border-width: 0px;
    pointer-events: none;
  }
  .side-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 10px;
  }
  .header-tools {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .right-header {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 12px;
  }
  h2 {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
    opacity: 0.75;
  }
  .selbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 8px;
    padding: 6px 8px 6px 12px;
    font-size: 12px;
    background: rgba(255, 255, 255, 0.1);
    border-radius: 14px;
  }
  .selbar div {
    display: flex;
    gap: 6px;
  }
  .list-wrap {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .queue-list {
    list-style: none;
    padding: 0;
    padding-block: 12px;
    padding-right: 14px;
    margin: 0;
    overflow-y: auto;
    overflow-x: hidden;
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    position: relative;
    outline: none;
    mask-image: linear-gradient(
      to bottom,
      transparent 0,
      #000 12px,
      #000 calc(100% - 12px),
      transparent 100%
    );
  }
  .queue-list.reordering {
    cursor: grabbing;
  }
  .queue-list li {
    position: relative;
  }
  .queue-list li.dragging-row {
    opacity: 0.45;
  }
  .queue-list li.drop-before::before {
    content: "";
    position: absolute;
    left: 8px;
    right: 8px;
    top: -1px;
    height: 2px;
    border-radius: 2px;
    background: #fff;
    box-shadow: 0 0 8px rgba(255, 255, 255, 0.8);
    z-index: 2;
  }
  .queue-list li.drop-after::after {
    content: "";
    position: absolute;
    left: 8px;
    right: 8px;
    bottom: -1px;
    height: 2px;
    border-radius: 2px;
    background: #fff;
    box-shadow: 0 0 8px rgba(255, 255, 255, 0.8);
    z-index: 2;
  }
  .row {
    display: flex;
    gap: 8px;
    align-items: center;
    width: 100%;
    padding: 8px 8px 8px 4px;
    border-radius: 14px;
    cursor: pointer;
    box-sizing: border-box;
    border: 1px solid transparent;
    user-select: none;
  }
  .drag-handle {
    font-size: 11px;
    letter-spacing: -2px;
    opacity: 0.25;
    cursor: grab;
    padding: 6px 4px;
    flex: none;
    user-select: none;
  }
  .row:hover .drag-handle {
    opacity: 0.7;
  }
  .drag-handle:active {
    cursor: grabbing;
  }
  .row:hover {
    background: rgba(255, 255, 255, 0.08);
  }
  .queue-list li.active .row {
    background: rgba(255, 255, 255, 0.18);
    box-shadow: inset 3px 0 0 #fff;
  }
  .queue-list li.selected .row {
    border-color: transparent;
    background: rgba(255, 255, 255, 0.14);
  }
  .queue-list li.active.selected .row {
    background: rgba(255, 255, 255, 0.26);
  }
  .queue-list li.cursor .row {
    border-color: rgba(255, 255, 255, 0.4);
  }
  .queue-list li img {
    width: 40px;
    height: 40px;
    border-radius: 10px;
    object-fit: cover;
    background: rgba(255, 255, 255, 0.12);
    flex: none;
  }
  .row:hover :global(.row-actions),
  .queue-list li.cursor :global(.row-actions) {
    display: flex;
  }
  .queue-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    padding: 28px 8px;
  }
  .stage {
    position: relative;
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    text-align: center;
    padding: 12px;
    overflow: visible;
  }
  .hero-art-slot {
    width: min(100%, 40vh, 340px);
    aspect-ratio: 1;
    flex-shrink: 1;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    will-change: transform, opacity;
  }
  .art {
    width: 100%;
    height: 100%;
    object-fit: cover;
    border-radius: 24px;
    box-shadow: 0 30px 80px rgba(0, 0, 0, 0.5);
  }
  .stage h1 {
    margin: 18px 0 6px;
    font-size: clamp(18px, 2.2vw, 26px);
    line-height: 1.25;
    max-width: 100%;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    word-break: break-word;
  }
  .stage p {
    margin: 0;
    opacity: 0.7;
    max-width: 100%;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .tabs {
    flex: 1;
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
    background: rgba(0, 0, 0, 0.2);
    padding: 4px;
    border-radius: 14px;
  }
  .tab {
    background: transparent;
    border: none;
    padding: 6px 10px;
    border-radius: 11px;
    font-size: 13px;
    font-weight: 600;
    opacity: 0.65;
    cursor: pointer;
    transition:
      background 0.15s,
      opacity 0.15s;
  }
  .tab:hover {
    opacity: 0.9;
  }
  .tab.active {
    background: rgba(255, 255, 255, 0.16);
    opacity: 1;
  }
  @media (max-width: 999px) {
    .left-panel,
    .left-panel .panel-inner {
      width: 280px;
    }
    .left-panel:not(.collapsed) {
      flex-basis: 280px;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .side {
      transition: none;
    }
  }
</style>
