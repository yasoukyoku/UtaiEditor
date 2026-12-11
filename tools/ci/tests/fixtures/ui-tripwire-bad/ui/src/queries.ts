import Typed from "./workers/query-b.ts?type=module&worker";
import Either from "./ambiguous/w?worker";

export async function start(name: string) {
  const { default: A } = await import(`./workers/query-a.ts?worker`);
  const { default: Named } = await import(`./workers/${name}.ts?worker`);
  return [new A(), new Named(), new Typed(), new Either()];
}
