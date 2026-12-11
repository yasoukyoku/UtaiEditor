// JavaScript sources keep ESLint's no-undef; typescript-eslint turns it off for TypeScript files only.
export const value = notDeclaredAnywhere; // @expect undef
export const known = [globalThis, Math.PI];
