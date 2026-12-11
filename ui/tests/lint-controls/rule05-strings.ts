// Rule 5: media tags in string content.
export const a = "<audio src=x>"; // @expect rule5
export const b = `<VIDEO autoplay>`; // @expect rule5
export const c = `x ${1} < source>`; // @expect rule5
export const d = "a < b and audio";
