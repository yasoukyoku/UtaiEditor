declare const gpu: string;
declare const registry: Record<string, { ctor?: unknown }>;

export async function startGpu() {
  const gl = gpu === "on" ? (await import("./workers/gl.ts?worker")).default : undefined;
  const vk = registry["vk"]?.ctor ?? (await import("./workers/vk.ts?worker")).default;
  return [gl, vk];
}
