import type { Meta } from "./types";

export function clickOutside(node: HTMLElement, cb: () => void) {
  let callback = cb;
  const handler = (e: PointerEvent) => {
    if (!node.contains(e.target as Node)) callback();
  };
  window.addEventListener("pointerdown", handler, true);
  return {
    update(nextCb: () => void) {
      callback = nextCb;
    },
    destroy: () => window.removeEventListener("pointerdown", handler, true),
  };
}

export const autofocus = (node: HTMLElement) => {
  node.focus();
};

export const focusFirst = (node: HTMLElement) => {
  node.querySelector("button")?.focus();
};

// Single shared IntersectionObserver for all library & queue rows (instead of 1 per row).
const lazyCallbacks = new WeakMap<Element, () => void>();
let sharedObserver: IntersectionObserver | null = null;

function getSharedObserver(): IntersectionObserver {
  if (!sharedObserver) {
    sharedObserver = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) {
            const cb = lazyCallbacks.get(entry.target);
            if (cb) {
              cb();
              sharedObserver?.unobserve(entry.target);
            }
          }
        }
      },
      {
        root: null,
        rootMargin: "140px 0px",
      },
    );
  }
  return sharedObserver;
}

export type LazyCoverParams = {
  track: Meta;
  hasCover: (t: Meta) => boolean;
  load: (t: Meta) => void;
};

export function lazyCover(node: HTMLElement, params: LazyCoverParams) {
  let current = params;
  const obs = getSharedObserver();

  const arm = () => {
    if (current.hasCover(current.track)) {
      obs.unobserve(node);
      return;
    }
    lazyCallbacks.set(node, () => current.load(current.track));
    obs.observe(node);
  };

  arm();

  return {
    update(next: LazyCoverParams) {
      current = next;
      arm();
    },
    destroy() {
      lazyCallbacks.delete(node);
      obs.unobserve(node);
    },
  };
}
