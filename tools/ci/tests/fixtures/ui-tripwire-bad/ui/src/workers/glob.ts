import "../tripwire";

export const plugins = import.meta.glob("../plugins/*.ts", { eager: true });
