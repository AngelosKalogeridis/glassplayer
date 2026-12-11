<script lang="ts">
  import { fade, type TransitionConfig } from "svelte/transition";
  import { fmt, type Item } from "#lib/types.ts";

  function fadeChrome(
    _node: Element,
    { duration = 110, delay = 0 }: { duration?: number; delay?: number } = {},
  ): TransitionConfig {
    return {
      duration,
      delay,
      css: (t) =>
        `background: rgba(255, 255, 255, ${(0.08 * t).toFixed(3)}); border-color: rgba(255, 255, 255, ${(0.14 * t).toFixed(3)}); pointer-events: none;`,
    };
  }

  type CrossfadeFn = (
    node: Element,
    params: { key: unknown },
  ) => () => TransitionConfig;

  let {
    view = $bindable(),
    current,
    cover,
    shown,
    progress,
    dragging,
    dragPos,
    hoverPos,
    showRemaining = $bindable(),
    showLeft,
    showRight,
    rightTab,
    playing,
    shuffle,
    repeat,
    volume = $bindable(),
    volHover = $bindable(),
    volDrag = $bindable(),
    volFlash,
    trackEl = $bindable(),
    send,
    receive,
    onseekDown,
    onseekMove,
    onseekLeave,
    onseekUp,
    onseekKey,
    ontoggleLeft,
    ontoggleRight,
    ontoggleShuffle,
    onprev,
    ontoggle,
    onnext,
    oncycleRepeat,
    onopenHelp,
    onflashVol,
  }: {
    view: "home" | "room";
    current: Item | null;
    cover: string | null;
    shown: number;
    progress: number;
    dragging: boolean;
    dragPos: number;
    hoverPos: number | null;
    showRemaining: boolean;
    showLeft: boolean;
    showRight: boolean;
    rightTab: "meta" | "lrc";
    playing: boolean;
    shuffle: boolean;
    repeat: "off" | "all" | "one";
    volume: number;
    volHover: boolean;
    volDrag: boolean;
    volFlash: boolean;
    trackEl: HTMLDivElement | undefined;
    send: CrossfadeFn;
    receive: CrossfadeFn;
    onseekDown: (e: PointerEvent) => void;
    onseekMove: (e: PointerEvent) => void;
    onseekLeave: () => void;
    onseekUp: () => void;
    onseekKey: (e: KeyboardEvent) => void;
    ontoggleLeft: () => void;
    ontoggleRight: (tab: "meta" | "lrc") => void;
    ontoggleShuffle: () => void;
    onprev: () => void;
    ontoggle: () => void;
    onnext: () => void;
    oncycleRepeat: () => void;
    onopenHelp: () => void;
    onflashVol: () => void;
  } = $props();
</script>

<footer class="glass bar">
  <div class="seek-row">
    <span class="time">{fmt(shown)}</span>
    <div
      class="seek"
      class:dragging
      bind:this={trackEl}
      role="slider"
      tabindex="0"
      aria-label="Seek"
      aria-valuemin="0"
      aria-valuemax={current?.duration ?? 0}
      aria-valuenow={shown}
      onpointerdown={onseekDown}
      onpointermove={onseekMove}
      onpointerleave={onseekLeave}
      onpointerup={onseekUp}
      onpointercancel={onseekUp}
      onkeydown={onseekKey}
    >
      <div class="rail">
        <div
          class="fill"
          style:transform="scaleX({Math.max(0, Math.min(1, progress / 100))})"
        ></div>
      </div>
      <div
        class="thumb-track"
        style:transform="translateX({progress}%)"
        aria-hidden="true"
      >
        <div class="thumb"></div>
      </div>
      {#if current && (dragging || hoverPos !== null)}
        {@const tp = dragging ? dragPos : (hoverPos ?? 0)}
        {@const pct = current.duration > 0 ? (tp / current.duration) * 100 : 0}
        <div class="tip" style:left="clamp(36px, {pct}%, calc(100% - 36px))">
          {fmt(tp)} <span class="sep">·</span>
          {Math.round(pct)}%
        </div>
      {/if}
    </div>
    <button
      class="time time-btn"
      onclick={() => (showRemaining = !showRemaining)}
      title={showRemaining
        ? "Time left. Click to show the total length (T)"
        : "Total length. Click to show the time left (T)"}
      aria-label="Switch between total length and time left"
      aria-pressed={showRemaining}
    >
      {#if !current}0:00{:else if showRemaining}-{fmt(
          Math.ceil(Math.max(0, current.duration - shown)),
        )}{:else}{fmt(current.duration)}{/if}
    </button>
  </div>

  <div class="bottom-row">
    <!-- Bottom-left slot -->
    <div class="left-slot">
      {#if view === "home"}
        <button
          class="mini-now-playing"
          in:fadeChrome={{ duration: 150, delay: 70 }}
          out:fadeChrome={{ duration: 85 }}
          onclick={() => (view = "room")}
          title="Open Now Playing Room"
        >
          <div
            class="mini-art-slot"
            in:receive={{ key: "hero-cover" }}
            out:send={{ key: "hero-cover" }}
          >
            {#if cover}
              <img src={cover} alt="" />
            {:else}
              <div class="mini-ph">♪</div>
            {/if}
          </div>
          <div
            class="mini-meta"
            in:fade={{ duration: 140, delay: 70 }}
            out:fade={{ duration: 80 }}
          >
            <b>{current?.title ?? "Nothing playing"}</b>
            <small>{current ? current.artist : "Open room"}</small>
          </div>
        </button>
      {:else}
        <div
          class="panel-toggles"
          in:fade={{ duration: 150, delay: 80 }}
          out:fade={{ duration: 85 }}
        >
          <button
            class="pill"
            onclick={() => (view = "home")}
            title="Return to Library (Esc)"
          >
            ← Library
          </button>
          <button
            class="pill"
            class:on={showLeft}
            aria-pressed={showLeft}
            onclick={ontoggleLeft}
            title="Queue (Ctrl+B)"
          >
            Queue
          </button>
          <button
            class="pill"
            class:on={showRight && rightTab === "meta"}
            aria-pressed={showRight && rightTab === "meta"}
            onclick={() => ontoggleRight("meta")}
            title="Song info (Ctrl+I)"
          >
            Info
          </button>
          <button
            class="pill"
            class:on={showRight && rightTab === "lrc"}
            aria-pressed={showRight && rightTab === "lrc"}
            onclick={() => ontoggleRight("lrc")}
            title="Lyrics (Ctrl+L)"
          >
            Lyrics
          </button>
        </div>
      {/if}
    </div>

    <!-- Center playback controls -->
    <div class="controls">
      <button
        class="ghost mode-btn"
        class:active={shuffle}
        onclick={ontoggleShuffle}
        aria-label="Shuffle"
        aria-pressed={shuffle}
        title={shuffle ? "Shuffle: on (S)" : "Shuffle: off (S)"}
      >
        <svg
          viewBox="0 0 24 24"
          width="18"
          height="18"
          fill="none"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
          ><path d="M16 3h5v5" /><path d="M4 20 21 3" /><path
            d="M21 16v5h-5"
          /><path d="m15 15 6 6" /><path d="m4 4 5 5" /></svg
        >
      </button>
      <button
        class="ghost"
        onclick={onprev}
        aria-label="Previous"
        title="Previous (Ctrl+←)"
      >
        <svg
          viewBox="0 0 24 24"
          width="20"
          height="20"
          fill="currentColor"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
          ><path d="M19 20 9 12l10-8z" /><path d="M5 19V5" fill="none" /></svg
        >
      </button>
      <button
        class="play"
        onclick={ontoggle}
        aria-label={playing ? "Pause" : "Play"}
        title={playing ? "Pause (Space)" : "Play (Space)"}
      >
        {#if playing}
          <svg
            viewBox="0 0 24 24"
            width="20"
            height="20"
            fill="currentColor"
            aria-hidden="true"
            ><rect x="6" y="4" width="4" height="16" rx="1.2" /><rect
              x="14"
              y="4"
              width="4"
              height="16"
              rx="1.2"
            /></svg
          >
        {:else}
          <svg
            viewBox="0 0 24 24"
            width="20"
            height="20"
            fill="currentColor"
            stroke="currentColor"
            stroke-width="2"
            stroke-linejoin="round"
            aria-hidden="true"><path d="M7 4v16l13-8z" /></svg
          >
        {/if}
      </button>
      <button
        class="ghost"
        onclick={onnext}
        aria-label="Next"
        title="Next (Ctrl+→)"
      >
        <svg
          viewBox="0 0 24 24"
          width="20"
          height="20"
          fill="currentColor"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
          ><path d="m5 4 10 8-10 8z" /><path d="M19 5v14" fill="none" /></svg
        >
      </button>
      <button
        class="ghost mode-btn"
        class:active={repeat !== "off"}
        onclick={oncycleRepeat}
        aria-label="Repeat"
        title={repeat === "off"
          ? "Repeat: off (R)"
          : repeat === "all"
            ? "Repeat: all (R)"
            : "Repeat: one (R)"}
      >
        <svg
          viewBox="0 0 24 24"
          width="18"
          height="18"
          fill="none"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
          ><path d="m17 2 4 4-4 4" /><path
            d="M3 11v-1a4 4 0 0 1 4-4h14"
          /><path d="m7 22-4-4 4-4" /><path
            d="M21 13v1a4 4 0 0 1-4 4H3"
          />{#if repeat === "one"}<path d="M11 10h1v4" />{/if}</svg
        >
      </button>
    </div>

    <!-- Right: help, volume -->
    <div class="volume-wrap">
      <button
        class="pill round"
        onclick={onopenHelp}
        title="Keyboard shortcuts (?)"
        aria-label="Keyboard shortcuts"
      >
        ?
      </button>
      <div
        class="slider-box"
        role="presentation"
        onpointerenter={() => (volHover = true)}
        onpointerleave={() => (volHover = false)}
      >
        {#if volHover || volDrag || volFlash}
          <div class="tip" style:left="calc(8px + (100% - 16px) * {volume})">
            {Math.round(volume * 100)}%
          </div>
        {/if}
        <input
          type="range"
          min="0"
          max="1"
          step="0.01"
          bind:value={volume}
          aria-label="Volume"
          onpointerdown={() => (volDrag = true)}
          oninput={onflashVol}
        />
      </div>
    </div>
  </div>
</footer>

<style>
  .bar {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 20px;
    flex-shrink: 0;
  }
  .seek-row {
    display: grid;
    grid-template-columns: auto 1fr auto;
    align-items: center;
    gap: 12px;
  }
  .bottom-row {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    min-height: 50px;
  }
  .left-slot {
    display: grid;
    align-items: center;
    justify-items: start;
    min-width: 0;
  }
  .left-slot > * {
    grid-area: 1 / 1;
  }
  .mini-now-playing {
    background: rgba(255, 255, 255, 0.08);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 14px;
    padding: 5px 14px 5px 6px;
    display: flex;
    align-items: center;
    gap: 10px;
    cursor: pointer;
    max-width: 280px;
    min-width: 0;
    text-align: left;
    transition:
      background 0.18s,
      border-color 0.18s,
      transform 0.18s;
  }
  .mini-now-playing:hover {
    background: rgba(255, 255, 255, 0.16);
    border-color: rgba(255, 255, 255, 0.28);
    transform: translateY(-1px);
  }
  .mini-art-slot {
    width: 40px;
    height: 40px;
    border-radius: 10px;
    overflow: hidden;
    flex: none;
    background: rgba(255, 255, 255, 0.12);
    box-shadow: 0 4px 12px rgba(0, 0, 0, 0.3);
    will-change: transform, opacity;
  }
  .mini-art-slot img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .mini-ph {
    width: 100%;
    height: 100%;
    display: grid;
    place-items: center;
    font-size: 16px;
    opacity: 0.45;
  }
  .mini-meta {
    display: flex;
    flex-direction: column;
    min-width: 0;
    gap: 1px;
  }
  .mini-meta b,
  .mini-meta small {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .mini-meta b {
    font-size: 13px;
    font-weight: 600;
  }
  .mini-meta small {
    font-size: 11px;
    opacity: 0.6;
  }
  .panel-toggles {
    display: flex;
    gap: 6px;
    align-items: center;
    flex-wrap: wrap;
  }
  .volume-wrap {
    justify-self: end;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .slider-box {
    position: relative;
    display: flex;
    align-items: center;
  }
  .time {
    font-variant-numeric: tabular-nums;
    font-size: 12px;
    opacity: 0.75;
    min-width: 34px;
  }
  .time-btn {
    background: none;
    border: 0;
    color: inherit;
    font-family: inherit;
    padding: 2px 6px;
    margin: 0 -6px 0 0;
    min-width: 50px;
    text-align: right;
    border-radius: 8px;
    cursor: pointer;
  }
  .time-btn:hover {
    opacity: 1;
    background: rgba(255, 255, 255, 0.1);
  }
  .seek {
    position: relative;
    height: 18px;
    display: flex;
    align-items: center;
    cursor: pointer;
    touch-action: none;
    outline-offset: 2px;
  }
  .rail {
    width: 100%;
    height: 5px;
    background: rgba(255, 255, 255, 0.2);
    border-radius: 99px;
    overflow: hidden;
    transition: height 0.12s;
  }
  .seek:hover .rail,
  .seek.dragging .rail {
    height: 8px;
  }
  .fill {
    width: 100%;
    height: 100%;
    background: #fff;
    border-radius: 99px;
    transform-origin: left center;
  }
  .thumb-track {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }
  .thumb {
    position: absolute;
    top: 50%;
    left: 0;
    width: 14px;
    height: 14px;
    margin: -7px 0 0 -7px;
    border-radius: 50%;
    background: #fff;
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.4);
    opacity: 0;
    transition: opacity 0.12s;
    pointer-events: none;
  }
  .seek:hover .thumb,
  .seek.dragging .thumb,
  .seek:focus-visible .thumb {
    opacity: 1;
  }
  .controls {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
  }
  .ghost {
    background: none;
    border: none;
    font-size: 18px;
    font-variant-emoji: text;
    cursor: pointer;
    padding: 6px 10px;
    border-radius: 10px;
    opacity: 0.8;
    min-width: 38px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .ghost:hover {
    opacity: 1;
    background: rgba(255, 255, 255, 0.12);
  }
  .mode-btn {
    font-size: 18px;
    opacity: 0.45;
  }
  .mode-btn.active {
    opacity: 1;
    background: rgba(255, 255, 255, 0.18);
  }
  .play {
    width: 44px;
    height: 44px;
    border-radius: 50%;
    border: none;
    background: #fff;
    color: #111;
    font-size: 18px;
    font-variant-emoji: text;
    cursor: pointer;
    display: grid;
    place-items: center;
  }
  input[type="range"] {
    accent-color: #fff;
    width: 120px;
  }
</style>
