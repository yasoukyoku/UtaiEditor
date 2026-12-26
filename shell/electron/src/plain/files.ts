// SPDX-License-Identifier: GPL-3.0-or-later
// The addresses of the windows and the files of the UI, served to them under one origin. Nothing outside the folder of
// the UI is served, and no type that could hold audio (ADR-0003 item 7a).

export const SCHEME = "utai-ui";
const ORIGIN = `${SCHEME}://app`;
const PAGE = "/index.html";

const TYPES = new Map([
  ["html", "text/html; charset=utf-8"],
  ["js", "text/javascript; charset=utf-8"],
  ["css", "text/css; charset=utf-8"],
  ["json", "application/json"],
  ["svg", "image/svg+xml"],
  ["png", "image/png"],
  ["webp", "image/webp"],
  ["woff2", "font/woff2"],
]);

/** Names that open a device instead of a file on Windows 10, whatever their extension. */
const DEVICE = /^(?:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i;

/** What a window shows: enough to load its page again when its renderer was lost. */
export interface WindowSpec {
  readonly number: number;
  readonly kind: string;
  /** JSON text. */
  readonly params: string;
}

export function windowId(number: number): string {
  return number === 1 ? "main" : `w${number}`;
}

export function windowAddress({ number, kind, params }: WindowSpec): string {
  return `${ORIGIN}${PAGE}?${new URLSearchParams({ window: windowId(number), kind, params })}`;
}

/** The parts of an address under our origin. `URL.origin` is "null" for a scheme that Node does not know. */
function ours(address: string): URL | null {
  const url = URL.parse(address);
  return url && `${url.protocol}//${url.host}` === ORIGIN ? url : null;
}

/** Whether a document comes from us. Its path says nothing, because a page can change that without a navigation. */
export function isOurs(address: string): boolean {
  return ours(address) !== null;
}

/** A window shows the UI's page and nothing else: no other page, no other origin, no file dropped on it. */
export function mayShow(address: string): boolean {
  return ours(address)?.pathname === PAGE;
}

/**
 * The file behind a request path, as a name in the folder of the UI, with its type. Names are lowercase or mixed ASCII as
 * the build writes them; anything that needs decoding or has a meaning to Windows is refused.
 */
export function locate(path: string): { name: string; type: string } | null {
  if (!path.startsWith("/")) return null;
  const name = path.slice(1);
  const plain = (part: string) =>
    /^[\w.-]+$/.test(part) && !part.startsWith(".") && !part.endsWith(".") && !DEVICE.test(part);
  if (!name.split("/").every(plain)) return null;
  const type = TYPES.get(/\.([^./]+)$/.exec(name)?.[1] ?? "");
  return type === undefined ? null : { name, type };
}

/**
 * Answers a request of a page. `read` fetches a file of the UI by its name, as Electron's `net.fetch` does, and rejects
 * when there is none.
 *
 * A file is answered with the response of `read` itself, untouched but for its headers, all of which are ours. Electron
 * passes the bytes of such a response on in native code. The body of any other one goes through JavaScript, and a thread of
 * the engine copies its buffers while they may already be freed at the end of the process, which then crashes instead of
 * ending with its own code (electron/electron#55988).
 */
export async function serve(
  method: string,
  address: string,
  read: (name: string) => Promise<Response>,
): Promise<Response> {
  if (method !== "GET") return new Response(null, { status: 405 });
  const file = locate(ours(address)?.pathname ?? "");
  const found = file && (await read(file.name).catch(() => null));
  if (!file || !found?.ok) return new Response(null, { status: 404 });
  const { headers } = found;
  for (const name of [...headers.keys()]) headers.delete(name);
  headers.set("content-type", file.type);
  headers.set("x-content-type-options", "nosniff");
  // The files change with the program version only, but the address stays the same.
  headers.set("cache-control", "no-store");
  return found;
}
