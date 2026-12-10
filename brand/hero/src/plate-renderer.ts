import { createPass } from "./gpu/pass.ts";
import type { Backend } from "./gpu/pass.ts";
import { hardwareGpu } from "./gpu/support.ts";
import { framingSpan } from "./plate-framing.ts";
import type { PlateFraming } from "./plate-framing.ts";
import { plateShader } from "./plate-shader.ts";

export interface PlateSources {
  readonly artPad: number;
  readonly plate: string;
  readonly plateRect: readonly [number, number];
  readonly clean: string;
  readonly data: string;
}

export interface PlateState {
  time?: number;
  camera?: readonly [number, number];
  reveal?: number;
}

export interface PlateHandle {
  readonly backend: Backend;
  readonly render: (state?: PlateState) => void;
  readonly start: () => void;
  readonly stop: () => void;
  readonly setActive: (active: boolean) => void;
  readonly setPlate: (plate: string, plateRect: readonly [number, number]) => Promise<void>;
}

const FOCUS_DEPTH = 0.53;

const loadImage = async (source: string): Promise<ImageBitmap> => {
  const response = await fetch(source);
  if (!response.ok) throw new Error(`${source}: ${response.status}`);
  return createImageBitmap(await response.blob(), { premultiplyAlpha: "none" });
};

export const createPlate = async (
  canvas: HTMLCanvasElement,
  sources: PlateSources,
  framing: () => PlateFraming,
  signal: AbortSignal,
): Promise<PlateHandle | undefined> => {
  if (!(await hardwareGpu())) return undefined;

  let scale = 1;
  const resize = () => {
    const ratio = Math.min(window.devicePixelRatio, 1.75) * scale;
    const width = Math.max(1, Math.round(canvas.clientWidth * ratio));
    const height = Math.max(1, Math.round(canvas.clientHeight * ratio));
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
    }
  };
  resize();

  const [pass, plate, clean, data] = await Promise.all([
    createPass(canvas, plateShader, { alpha: false }),
    loadImage(sources.plate),
    loadImage(sources.clean),
    loadImage(sources.data),
  ]);
  if (pass === undefined) return undefined;
  if (signal.aborted) {
    pass.destroy();
    return undefined;
  }
  let plateRect = sources.plateRect;
  const imageSize = [data.width, data.height] as const;

  for (const [name, image] of [
    ["uClean", clean],
    ["uData", data],
    ["uPlate", plate],
  ] as const) {
    pass.setImage(name, image);
    image.close();
    await pass.idle();
  }

  const pointer = { x: 0, y: 0, active: 0 };
  const eased = { x: 0, y: 0, active: 0 };
  const started = performance.now();
  let frame = 0;
  let running = false;

  let budgetFrames = 0;
  let budgetTime = 0;
  let last = 0;

  const render = (state: PlateState = {}) => {
    resize();
    const { span, center } = framingSpan(canvas.width, canvas.height, framing());
    const elapsed = (performance.now() - started) / 1000;
    const time = state.time ?? elapsed;
    const camera: readonly [number, number] = state.camera ?? [
      eased.x + Math.sin(time * 0.29) * 0.2,
      eased.y + Math.cos(time * 0.21) * 0.1,
    ];
    pass.draw({
      uResolution: [canvas.width, canvas.height],
      uSpan: span,
      uCenter: center,
      uCamera: camera,
      uLight: [eased.x * 1.4, -eased.y * 1.4 + 0.35],
      uTime: time,
      uReveal: state.reveal ?? Math.min(1, elapsed / 2.2),
      uFocus: FOCUS_DEPTH,
      uActive: eased.active,
      uImageSize: imageSize,
      uArtPad: sources.artPad,
      uPlateRect: plateRect,
    });
  };

  const measure = (now: number) => {
    const delta = last === 0 ? 0 : now - last;
    last = now;
    if (delta === 0 || delta > 250) return;
    budgetTime += delta;
    budgetFrames += 1;
    if (budgetFrames < 8) return;
    const average = budgetTime / budgetFrames;
    budgetFrames = 0;
    budgetTime = 0;
    if (average > 26) scale = Math.max(0.45, scale * 0.8);
    else if (average < 18) scale = Math.min(1, scale / 0.8);
  };

  const tick = (now: number) => {
    measure(now);
    eased.x += (pointer.x - eased.x) * 0.05;
    eased.y += (pointer.y - eased.y) * 0.05;
    eased.active += (pointer.active - eased.active) * 0.06;
    render();
    if (running) frame = requestAnimationFrame(tick);
  };

  const fine = window.matchMedia("(pointer: fine)");
  if (fine.matches) {
    window.addEventListener(
      "pointermove",
      (event) => {
        pointer.x = (event.clientX / window.innerWidth) * 2 - 1;
        pointer.y = (event.clientY / window.innerHeight) * 2 - 1;
        pointer.active = 1;
      },
      { passive: true, signal },
    );
    document.addEventListener(
      "pointerleave",
      () => {
        pointer.active = 0;
      },
      { signal },
    );
  }
  signal.addEventListener(
    "abort",
    () => {
      running = false;
      cancelAnimationFrame(frame);
      pass.destroy();
    },
    { once: true },
  );

  render({ reveal: 0 });

  return {
    backend: pass.backend,
    render,
    start: () => {
      if (running) return;
      running = true;
      last = 0;
      frame = requestAnimationFrame(tick);
    },
    stop: () => {
      running = false;
      cancelAnimationFrame(frame);
    },
    setActive: (active) => {
      pointer.active = active ? 1 : 0;
    },
    setPlate: async (source, rect) => {
      const image = await loadImage(source);
      pass.setImage("uPlate", image);
      image.close();
      plateRect = rect;
      await pass.idle();
    },
  };
};
