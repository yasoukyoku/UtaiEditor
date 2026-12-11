// Rule 17 with React's types imported by name: KeyboardEvent without a type argument, KeyboardEventHandler, a
// namespace import and a type alias, and the destructured forms of the native flag. Lines without an expectation
// marker must not be reported.
import { useCallback, type KeyboardEvent, type KeyboardEventHandler } from "react";
import * as R from "react";
import type { KeyboardEvent as SharedKey } from "./events";

declare function submit(): void;
type LyricKey = KeyboardEvent<HTMLDivElement>;

// Positive: React handlers typed by their parameter or their context, checked where they are defined.
export function castGuard(e: KeyboardEvent) {
  if ((e as unknown as { isComposing: boolean }).isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") submit(); // @expect rule17
}
export const annotated: KeyboardEventHandler<HTMLInputElement> = (e) => {
  if (e.key === "Enter") submit(); // @expect rule17
};
export const checked = ((e) => {
  if (e.key === "Enter") submit(); // @expect rule17
}) satisfies KeyboardEventHandler<HTMLInputElement>;
export function namespaced(e: R.KeyboardEvent<HTMLDivElement>) {
  if (e.key === "Enter") submit(); // @expect rule17
}
export function aliased(e: LyricKey) {
  if (e.key === "Enter") submit(); // @expect rule17
}
export function useHandler() {
  return useCallback<KeyboardEventHandler<HTMLInputElement>>((e) => {
    if (e.key === "Enter") submit(); // @expect rule17
  }, []);
}

// Negative: guarded React handlers. Box attaches a handler declared below it; the order does not matter.
export function Box() {
  return <div onKeyDown={onLyricKey} onKeyDownCapture={later} />;
}
export function onLyricKey(e: KeyboardEvent) {
  if (e.nativeEvent.isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") submit();
}
function later(e: KeyboardEvent) {
  const { nativeEvent: native } = e;
  if (native.isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") submit();
}
export function Destructured() {
  return (
    <div
      onKeyDown={(e) => {
        const { isComposing } = e.nativeEvent;
        if (isComposing || e.keyCode === 229) return;
        if (e.key === "Enter") submit();
      }}
      onKeyPress={(e) => {
        const native = e.nativeEvent;
        if (native.isComposing || e.keyCode === 229) return;
        if (e.key === "Enter") submit();
      }}
      onKeyPressCapture={({ nativeEvent: { isComposing }, keyCode, key }) => {
        if (isComposing || keyCode === 229) return;
        if (key === "Enter") submit();
      }}
    />
  );
}

// Negative: a type from another module cannot be resolved here, so either form of the flag counts.
export function shared(e: SharedKey) {
  if (e.isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") submit();
}
