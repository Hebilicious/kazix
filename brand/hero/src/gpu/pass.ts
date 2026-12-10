import type { ShaderSource } from "./shader.ts";
import { hardwareWebgl2, requestDevice } from "./support.ts";
import { createWebgl2Pass } from "./webgl2-pass.ts";

export type Backend = "webgpu" | "webgl2";

export type UniformValues = Readonly<Record<string, number | readonly [number, number]>>;

export interface PassOptions {
  readonly alpha: boolean;
}

export interface Pass {
  readonly backend: Backend;
  readonly setImage: (name: string, image: ImageBitmap) => void;
  readonly draw: (values: UniformValues) => void;
  readonly idle: () => Promise<void>;
  readonly destroy: () => void;
}

export const createPass = async (canvas: HTMLCanvasElement, source: ShaderSource, options: PassOptions): Promise<Pass | undefined> => {
  const device = await requestDevice();
  if (device !== undefined) {
    const { createWebgpuPass } = await import("./webgpu-pass.ts");
    const pass = await createWebgpuPass(canvas, source, options, device).catch(() => undefined);
    if (pass !== undefined) return pass;
    device.destroy();
  }
  if (!(await hardwareWebgl2())) return undefined;
  return createWebgl2Pass(canvas, source, options);
};
