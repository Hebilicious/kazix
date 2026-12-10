import { hardwareGpu } from "./gpu/support.ts";
import { art, phoneCrop, phoneMedia } from "./plate-crop.ts";
import { framingSpan } from "./plate-framing.ts";
import type { PlateFraming } from "./plate-framing.ts";

export interface PlateAssets {
  readonly cleanAvif: string;
  readonly cleanWebp: string;
  readonly data: string;
}

const focusX = 0.5;
const fullRect = [0, 1] as const;
const phoneRect = [phoneCrop.x / art.width, phoneCrop.width / art.width] as const;

/**
 * Mounts Kazix's hybrid hero:
 * 1. Immediate still `<picture>` + multi-plane CSS parallax for Z-sandwiched title and native RGBA `z-mid`/`z-near` layers.
 * 2. Progressive hardware-GPU `LivingPlate` WebGPU/WebGL2 shader for continuous depth parallax and atelier lighting.
 * 3. Zero GPU downloads or motion under `prefers-reduced-motion: reduce`.
 */
export const mountPlate = (root: HTMLElement, signal: AbortSignal, assets: PlateAssets): void => {
  const canvas = root.querySelector("canvas");
  const still = root.querySelector("img");
  const phoneSource = root.querySelector<HTMLSourceElement>("source[data-phone]");
  if (canvas === null || still === null || phoneSource === null) return;

  const titlePlane = root.querySelector<HTMLElement>("[data-plane='title']");
  const midPlane = root.querySelector<HTMLElement>("[data-plane='mid']");
  const nearPlane = root.querySelector<HTMLElement>("[data-plane='near']");

  const wide = window.matchMedia("(min-width: 1200px)");
  const phone = window.matchMedia(phoneMedia);
  const framing = (): PlateFraming => {
    const targetX = wide.matches ? 0.5 : phone.matches ? 0.5 : 0.5;
    return { aspect: art.width / art.height, focusX, targetX, zoom: 1 };
  };

  const phonePlates = new Set(
    phoneSource.srcset.split(",").map((candidate) => new URL(candidate.trim().split(" ")[0] ?? "", document.baseURI).href),
  );
  const plateRect = () => (phonePlates.has(still.currentSrc) ? phoneRect : fullRect);

  let size = { width: 0, height: 0 };
  const place = () => {
    if (size.width === 0 || size.height === 0) return;
    const { span, center } = framingSpan(size.width, size.height, framing());
    const [start, width] = plateRect();
    const spanX = span[0] / width;
    const centerX = (center[0] - start) / width;
    const x = spanX < 1 ? Math.min(1, Math.max(0, (centerX - spanX / 2) / (1 - spanX))) : 0.5;
    const y = span[1] < 1 ? (center[1] - span[1] / 2) / (1 - span[1]) : 0.5;
    root.style.setProperty("--plate-position", `${(x * 100).toFixed(2)}% ${(y * 100).toFixed(2)}%`);
  };

  const resizes = new ResizeObserver(([entry]) => {
    if (entry === undefined) return;
    size = { width: entry.contentRect.width, height: entry.contentRect.height };
    place();
  });
  resizes.observe(root);
  signal.addEventListener("abort", () => resizes.disconnect(), { once: true });
  still.addEventListener("load", place, { signal });

  const reducedMotion =
    window.matchMedia("(prefers-reduced-motion: reduce)").matches ||
    new URLSearchParams(window.location.search).get("reducedMotion") === "1";
  if (reducedMotion) return;

  // Multi-plane CSS pointer parallax for Z-sandwiched title and native RGBA z-near foreground framing.
  if (window.matchMedia("(pointer: fine)").matches && (titlePlane !== null || nearPlane !== null || midPlane !== null)) {
    const target = { x: 0, y: 0 };
    const current = { x: 0, y: 0 };
    let raf = 0;
    const step = () => {
      current.x += (target.x - current.x) * 0.07;
      current.y += (target.y - current.y) * 0.07;
      if (titlePlane !== null) {
        titlePlane.style.transform = `translate3d(${(-current.x * 10).toFixed(2)}px, ${(-current.y * 6).toFixed(2)}px, 0)`;
      }
      if (midPlane !== null) {
        midPlane.style.transform = `translate3d(${(-current.x * 6).toFixed(2)}px, ${(-current.y * 4).toFixed(2)}px, 0)`;
      }
      if (nearPlane !== null) {
        nearPlane.style.transform = `scale(1.06) translate3d(${(-current.x * 24).toFixed(2)}px, ${(-current.y * 14).toFixed(2)}px, 0)`;
      }
      if (Math.abs(target.x - current.x) > 0.002 || Math.abs(target.y - current.y) > 0.002) {
        raf = requestAnimationFrame(step);
      } else {
        raf = 0;
      }
    };
    window.addEventListener(
      "pointermove",
      (event) => {
        target.x = (event.clientX / window.innerWidth) * 2 - 1;
        target.y = (event.clientY / window.innerHeight) * 2 - 1;
        if (raf === 0) raf = requestAnimationFrame(step);
      },
      { passive: true, signal },
    );
    signal.addEventListener("abort", () => cancelAnimationFrame(raf), { once: true });
  }

  let shown = "";
  const sources = () => {
    shown = still.currentSrc;
    const avif = shown.endsWith(".avif");
    return {
      artPad: art.pad,
      plate: shown,
      plateRect: plateRect(),
      clean: avif ? assets.cleanAvif : assets.cleanWebp,
      data: assets.data,
    };
  };

  still
    .decode()
    .catch(() => undefined)
    .then(async () => {
      if (signal.aborted || !(await hardwareGpu())) return undefined;
      const { createPlate } = await import("./plate-renderer.ts");
      return createPlate(canvas, sources(), framing, signal);
    })
    .then(
      (plate) => {
        if (plate === undefined) {
          if (!signal.aborted) canvas.remove();
          return;
        }
        root.classList.add("is-live");
        root.dataset["gpu"] = plate.backend;
        let visible = true;
        const sync = () => (visible && document.visibilityState === "visible" ? plate.start() : plate.stop());
        let swap = Promise.resolve();
        const followStillPlate = () => {
          const source = still.currentSrc;
          const rect = plateRect();
          swap = swap.then(async () => {
            if (source === shown || !still.complete || signal.aborted) return;
            shown = source;
            await plate.setPlate(source, rect);
          });
          swap.catch(() => {
            plate.stop();
            canvas.remove();
            root.classList.remove("is-live");
          });
        };
        still.addEventListener("load", followStillPlate, { signal });
        followStillPlate();
        const visibility = new IntersectionObserver(([entry]) => {
          visible = entry?.isIntersecting ?? false;
          sync();
        });
        visibility.observe(root);
        signal.addEventListener("abort", () => visibility.disconnect(), { once: true });
        document.addEventListener("visibilitychange", sync, { signal });
        document.addEventListener(
          "kazix:surface",
          (event) => {
            plate.setActive(event instanceof CustomEvent && typeof event.detail === "string");
          },
          { signal },
        );
      },
      () => {
        canvas.remove();
      },
    );
};
