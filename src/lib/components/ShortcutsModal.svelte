<script lang="ts">
  import { autofocus } from "#lib/actions.ts";
  import { SHORTCUT_GROUPS } from "#lib/types.ts";

  let { onclose }: { onclose: () => void } = $props();
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div
  class="overlay"
  onclick={(e) => {
    if (e.target === e.currentTarget) onclose();
  }}
>
  <div
    class="help glass"
    role="dialog"
    aria-modal="true"
    aria-labelledby="help-title"
    tabindex="-1"
    use:autofocus
  >
    <header>
      <h3 id="help-title">Keyboard shortcuts</h3>
      <button class="icon-btn" aria-label="Close" onclick={onclose}>✕</button>
    </header>
    <div class="help-body no-scrollbar">
      {#each SHORTCUT_GROUPS as g}
        <section>
          <h4>{g.title}</h4>
          <dl>
            {#each g.items as it}
              <div class="srow">
                <dd>{it.what}</dd>
                <dt>
                  {#each it.keys as combo, ci}
                    {#if ci > 0}<span class="or">/</span>{/if}
                    {#each combo.split("+") as k, ki}
                      {#if ki > 0}<span class="or">+</span>{/if}<kbd>{k}</kbd>
                    {/each}
                  {/each}
                </dt>
              </div>
            {/each}
          </dl>
        </section>
      {/each}
    </div>
  </div>
</div>

<style>
  .help-body {
    overflow-y: auto;
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 20px 32px;
  }
  .help-body h4 {
    margin: 0 0 6px;
    font-size: 12px;
    font-weight: 600;
    opacity: 0.55;
  }
  .help-body dl {
    margin: 0;
  }
  .srow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 5px 0;
    font-size: 13px;
  }
  .srow dd {
    margin: 0;
    opacity: 0.85;
    min-width: 0;
  }
  .srow dt {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 4px;
    flex: none;
  }
  .or {
    opacity: 0.45;
    font-size: 11px;
  }
  kbd {
    font:
      600 11px/1 "Segoe UI Variable",
      "Segoe UI",
      system-ui,
      sans-serif;
    padding: 4px 7px;
    border-radius: 8px;
    background: rgba(255, 255, 255, 0.14);
    border: 1px solid rgba(255, 255, 255, 0.2);
    border-bottom-width: 2px;
  }
  @media (max-width: 640px) {
    .help-body {
      grid-template-columns: 1fr;
    }
  }
</style>
