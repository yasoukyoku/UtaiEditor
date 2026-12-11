import "./tripwire";

// Vite reads each of these as an eager glob and moves its imports above the tripwire import.
export const a = import.meta/**/.glob("./plugins/*.ts", { eager: true });
export const b = (import.meta).glob("./plugins/*.ts", { eager: true });
export const c = import /* x */ . /* y */ meta.glob("./plugins/*.ts", { eager: true });
export const d = import.meta. // z
  glob("./plugins/*.ts", { eager: true });
export const e = import.meta.\u0067lob("./plugins/*.ts", { eager: true });
