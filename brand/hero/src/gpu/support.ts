export const softwareRenderer = /swiftshader|llvmpipe|softpipe|software/i;

export const bufferUsage = { mapRead: 0x1, copyDst: 0x8, uniform: 0x40 } as const;
export const textureUsage = { copySrc: 0x1, copyDst: 0x2, textureBinding: 0x4, renderAttachment: 0x10 } as const;
const mapRead = 0x1;

const drawsPixels = async (device: GPUDevice): Promise<boolean> => {
  const texture = device.createTexture({
    size: [1, 1],
    format: "rgba8unorm",
    usage: textureUsage.renderAttachment | textureUsage.copySrc,
  });
  const buffer = device.createBuffer({ size: 4, usage: bufferUsage.mapRead | bufferUsage.copyDst });
  const encoder = device.createCommandEncoder();
  encoder
    .beginRenderPass({ colorAttachments: [{ view: texture.createView(), loadOp: "clear", clearValue: [1, 0.5, 0, 1], storeOp: "store" }] })
    .end();
  encoder.copyTextureToBuffer({ texture }, { buffer, bytesPerRow: 256 }, [1, 1]);
  device.queue.submit([encoder.finish()]);
  const pixel = await buffer.mapAsync(mapRead).then(
    () => Array.from(new Uint8Array(buffer.getMappedRange())),
    () => [],
  );
  texture.destroy();
  buffer.destroy();
  return pixel[0] === 255 && pixel[1] === 128 && pixel[2] === 0 && pixel[3] === 255;
};

const newDevice = async (): Promise<GPUDevice | undefined> => {
  const gpu: unknown = Reflect.get(navigator, "gpu");
  if (typeof GPU === "undefined" || !(gpu instanceof GPU)) return undefined;
  const adapter = await gpu.requestAdapter({ powerPreference: "low-power" }).catch(() => null);
  if (adapter === null || adapter.info.isFallbackAdapter || softwareRenderer.test(adapter.info.description)) return undefined;
  return adapter.requestDevice().catch(() => undefined);
};

let spare: GPUDevice | undefined;
let webgpu: Promise<boolean> | undefined;

const checkWebgpu = async (): Promise<boolean> => {
  const checked = await newDevice();
  if (checked === undefined) return false;
  if (await drawsPixels(checked)) {
    spare = checked;
    return true;
  }
  checked.destroy();
  return false;
};

export const requestDevice = async (): Promise<GPUDevice | undefined> => {
  if (!(await (webgpu ??= checkWebgpu()))) return undefined;
  const device = spare;
  spare = undefined;
  return device ?? newDevice();
};

const probeWorker = `
let renderer = null;
try {
  const gl = new OffscreenCanvas(1, 1).getContext("webgl2");
  if (gl !== null) {
    const debug = gl.getExtension("WEBGL_debug_renderer_info");
    renderer = String(gl.getParameter(debug === null ? gl.RENDERER : debug.UNMASKED_RENDERER_WEBGL));
    gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
} catch {}
postMessage(renderer);
`;

const rendererOnMainThread = (): string | undefined => {
  const gl = document.createElement("canvas").getContext("webgl2");
  if (gl === null) return undefined;
  const debug = gl.getExtension("WEBGL_debug_renderer_info");
  const renderer = String(gl.getParameter(debug === null ? gl.RENDERER : debug.UNMASKED_RENDERER_WEBGL));
  gl.getExtension("WEBGL_lose_context")?.loseContext();
  return renderer;
};

const rendererInWorker = (): Promise<string | undefined> =>
  new Promise((resolve) => {
    if (typeof Worker === "undefined" || typeof OffscreenCanvas === "undefined") {
      resolve(rendererOnMainThread());
      return;
    }
    const url = URL.createObjectURL(new Blob([probeWorker], { type: "text/javascript" }));
    const worker = new Worker(url);
    const finish = (renderer: string | undefined) => {
      URL.revokeObjectURL(url);
      resolve(renderer);
    };
    worker.addEventListener("message", (event: MessageEvent<unknown>) =>
      finish(typeof event.data === "string" ? event.data : rendererOnMainThread()),
    );
    worker.addEventListener("error", () => finish(rendererOnMainThread()));
  });

let webgl2: Promise<boolean> | undefined;

export const hardwareWebgl2 = (): Promise<boolean> =>
  (webgl2 ??= rendererInWorker().then((renderer) => renderer !== undefined && !softwareRenderer.test(renderer)));

export const hardwareGpu = async (): Promise<boolean> => (await (webgpu ??= checkWebgpu())) || (await hardwareWebgl2());

export const pause = (ms: number): Promise<void> => {
  const scheduler: unknown = Reflect.get(globalThis, "scheduler");
  const postTask: unknown = typeof scheduler === "object" && scheduler !== null ? Reflect.get(scheduler, "postTask") : undefined;
  if (typeof postTask === "function") return Promise.resolve(Reflect.apply(postTask, scheduler, [() => undefined, { delay: ms }])).then(() => undefined);
  return new Promise((resolve) => setTimeout(resolve, ms));
};
