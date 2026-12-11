<script lang="ts">
  let {
    target,
    controlsId,
    itemCount = 0,
    labelForRatio,
  }: {
    target: HTMLElement | undefined;
    controlsId: string;
    itemCount?: number;
    labelForRatio?: (ratio: number) => string;
  } = $props();

  const MIN_THUMB = 32;

  let railEl: HTMLDivElement | undefined = $state();
  let railH = $state(0);
  let scrollTop = $state(0);
  let scrollHeight = $state(0);
  let clientHeight = $state(0);
  let active = $state(false);
  let dragging = $state(false);
  let hovering = $state(false);
  let hideTimer: ReturnType<typeof setTimeout> | undefined;

  let dragStartY = 0;
  let dragStartScroll = 0;

  const maxScroll = $derived(Math.max(0, scrollHeight - clientHeight));
  const scrollable = $derived(maxScroll > 2);
  const ratio = $derived(maxScroll > 0 ? Math.min(1, Math.max(0, scrollTop / maxScroll)) : 0);
  const thumbPct = $derived(
    scrollHeight > 0 ? Math.min(1, clientHeight / scrollHeight) : 1,
  );
  const trackH = $derived(railH > 0 ? railH : Math.max(0, clientHeight - 20));
  const thumbH = $derived(
    Math.min(trackH, Math.max(MIN_THUMB, Math.round(trackH * thumbPct))),
  );
  const maxThumbTop = $derived(Math.max(0, trackH - thumbH));
  const thumbTop = $derived(
    Math.min(maxThumbTop, Math.max(0, Math.round(ratio * maxThumbTop))),
  );
  const scrubLabel = $derived(
    dragging && labelForRatio ? labelForRatio(ratio) : "",
  );

  function sync() {
    if (!target) return;
    scrollTop = target.scrollTop;
    scrollHeight = target.scrollHeight;
    clientHeight = target.clientHeight;
    if (railEl) railH = railEl.clientHeight;
  }

  function bumpActive() {
    active = true;
    clearTimeout(hideTimer);
    hideTimer = setTimeout(() => {
      if (!dragging && !hovering) active = false;
    }, 1100);
  }

  $effect(() => {
    void itemCount;
    const el = target;
    if (!el) return;
    let rafId = 0;
    const scheduleSync = () => {
      sync();
      if (!rafId) {
        rafId = requestAnimationFrame(() => {
          rafId = 0;
          sync();
        });
      }
    };
    scheduleSync();

    const onScroll = () => {
      sync();
      bumpActive();
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("resize", scheduleSync, { passive: true });

    const ro = new ResizeObserver(scheduleSync);
    ro.observe(el);

    const mo = new MutationObserver(scheduleSync);
    mo.observe(el, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["style"],
    });

    return () => {
      if (rafId) cancelAnimationFrame(rafId);
      el.removeEventListener("scroll", onScroll);
      window.removeEventListener("resize", scheduleSync);
      ro.disconnect();
      mo.disconnect();
      clearTimeout(hideTimer);
    };
  });

  $effect(() => {
    const r = railEl;
    if (!r) {
      railH = 0;
      return;
    }
    const updateRail = () => {
      railH = r.clientHeight;
    };
    updateRail();
    const ro = new ResizeObserver(updateRail);
    ro.observe(r);
    return () => ro.disconnect();
  });

  function scrollToClientY(clientY: number) {
    if (!target || !railEl || maxScroll <= 0) return;
    const rect = railEl.getBoundingClientRect();
    const usable = Math.max(1, rect.height - thumbH);
    const pos = Math.min(usable, Math.max(0, clientY - rect.top - thumbH / 2));
    target.scrollTop = (pos / usable) * maxScroll;
    sync();
  }

  function onTrackDown(e: PointerEvent) {
    if (e.button !== 0 || !target || !railEl || !scrollable) return;
    e.preventDefault();
    e.stopPropagation();
    const isThumb = (e.target as HTMLElement)?.classList.contains("gs-thumb");
    dragging = true;
    active = true;
    clearTimeout(hideTimer);

    if (!isThumb) {
      scrollToClientY(e.clientY);
    }
    dragStartY = e.clientY;
    dragStartScroll = target.scrollTop;
    railEl.setPointerCapture(e.pointerId);
  }

  function onTrackMove(e: PointerEvent) {
    if (!dragging || !target || maxThumbTop <= 0) return;
    const dy = e.clientY - dragStartY;
    const deltaScroll = (dy / maxThumbTop) * maxScroll;
    target.scrollTop = Math.min(maxScroll, Math.max(0, dragStartScroll + deltaScroll));
    sync();
  }

  function onTrackUp(e: PointerEvent) {
    if (!dragging) return;
    dragging = false;
    if (railEl?.hasPointerCapture(e.pointerId)) {
      railEl.releasePointerCapture(e.pointerId);
    }
    bumpActive();
  }
</script>

{#if scrollable}
  <div
    class="gs-rail"
    class:visible={active || hovering || dragging}
    class:dragging
    bind:this={railEl}
    role="scrollbar"
    aria-controls={controlsId}
    aria-orientation="vertical"
    aria-valuemin="0"
    aria-valuemax="100"
    aria-valuenow={Math.round(ratio * 100)}
    tabindex="-1"
    onpointerenter={() => {
      hovering = true;
      active = true;
      clearTimeout(hideTimer);
    }}
    onpointerleave={() => {
      hovering = false;
      if (!dragging) bumpActive();
    }}
    onpointerdown={onTrackDown}
    onpointermove={onTrackMove}
    onpointerup={onTrackUp}
    onpointercancel={onTrackUp}
  >
    <div class="gs-track"></div>
    <div
      class="gs-thumb"
      style:height="{thumbH}px"
      style:transform="translateY({thumbTop}px)"
    ></div>
    {#if dragging && scrubLabel}
      <div
        class="gs-badge"
        style:top="{thumbTop + thumbH / 2}px"
      >
        {scrubLabel}
      </div>
    {/if}
  </div>
{/if}

<style>
  .gs-rail {
    position: absolute;
    top: 10px;
    bottom: 10px;
    right: 2px;
    width: 14px;
    z-index: 6;
    cursor: pointer;
    touch-action: none;
    user-select: none;
    opacity: 0.28;
    transition: opacity 0.22s ease;
  }
  .gs-rail.visible {
    opacity: 1;
  }
  .gs-track {
    position: absolute;
    top: 0;
    bottom: 0;
    right: 3px;
    width: 4px;
    border-radius: 99px;
    background: rgba(255, 255, 255, 0.08);
    transition:
      width 0.16s ease,
      background 0.16s ease;
  }
  .gs-rail:hover .gs-track,
  .gs-rail.dragging .gs-track {
    width: 7px;
    background: rgba(255, 255, 255, 0.15);
  }
  .gs-thumb {
    position: absolute;
    top: 0;
    right: 3px;
    width: 4px;
    border-radius: 99px;
    background: rgba(255, 255, 255, 0.42);
    box-shadow: 0 2px 10px rgba(0, 0, 0, 0.35);
    will-change: transform;
    transition:
      width 0.16s ease,
      background 0.16s ease,
      box-shadow 0.16s ease;
  }
  .gs-rail:hover .gs-thumb,
  .gs-rail.dragging .gs-thumb {
    width: 7px;
    background: rgba(255, 255, 255, 0.85);
    box-shadow:
      0 0 12px rgba(255, 255, 255, 0.4),
      0 2px 10px rgba(0, 0, 0, 0.45);
  }
  .gs-rail.dragging {
    cursor: grabbing;
  }
  .gs-badge {
    position: absolute;
    right: 18px;
    transform: translateY(-50%);
    padding: 4px 10px;
    border-radius: 10px;
    font-size: 12px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    color: #fff;
    background: rgba(20, 20, 34, 0.86);
    border: 1px solid rgba(255, 255, 255, 0.2);
    backdrop-filter: blur(14px);
    -webkit-backdrop-filter: blur(14px);
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.35);
    pointer-events: none;
  }
</style>
