// Rule 17: IME-safe Enter. Lines without an expectation marker must not be reported.
import type { KeyboardEvent as ReactKeyboardEvent, SyntheticEvent } from "react";
import React, { useCallback } from "react";

declare function submit(): void;
declare const box: HTMLElement;

// Positive: React handlers.
export function BadReact() {
  const late = useCallback((e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Enter" && !e.nativeEvent.isComposing && e.keyCode !== 229) submit(); // @expect rule17
  }, []);
  return (
    <div>
      <div onKeyDown={(e) => { if (e.key === "Enter") submit(); }} /> {/* @expect rule17 */}
      <div
        onKeyDownCapture={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === "Enter") submit(); // @expect rule17
        }}
      />
      <div
        onKeyPress={(e) => {
          // isComposing of the synthetic event does not exist; it does not count.
          if ((e as unknown as KeyboardEvent).isComposing || e.keyCode === 229) return;
          if (e.code === "NumpadEnter") submit(); // @expect rule17
        }}
      />
      <div onKeyDown={late} />
    </div>
  );
}

// Positive: native handlers.
box.addEventListener("keydown", (e) => {
  if (e.keyCode === 13) submit(); // @expect rule17
});
box.onkeypress = (e) => {
  if (e.nativeEvent?.isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") submit(); // @expect rule17
};
export function typedNative(e: KeyboardEvent) {
  switch (e.key) {
    case "Enter": // @expect rule17
      submit();
  }
}
export const typedReact = (e: React.KeyboardEvent<HTMLInputElement>) => {
  if (e.isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") submit(); // @expect rule17
};

// Positive: a handler typed through an aliased React type and attached in another file, a bare addEventListener,
// and a handler passed as an object property.
export function aliasTyped(e: ReactKeyboardEvent<HTMLInputElement>) {
  if (e.key === "Enter") submit(); // @expect rule17
}
addEventListener("keydown", (e) => {
  if (e.key === "Enter") submit(); // @expect rule17
});
export const viaFactory = React.createElement("div", {
  onKeyDown: (e) => {
    if (e.key === "Enter") submit(); // @expect rule17
  },
});

// Negative: guarded handlers.
export function GoodReact() {
  const onKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === "Enter") submit();
  };
  return (
    <div>
      <div onKeyDown={onKeyDown} />
      <div
        onKeyPressCapture={({ nativeEvent, keyCode, key }) => {
          if (nativeEvent.isComposing || keyCode === 229) return;
          if (key === "Enter") submit();
        }}
      />
      <div onKeyDown={(e) => { if (e.key === "Escape") submit(); }} />
    </div>
  );
}
box.addEventListener("keydown", (e) => {
  if (e.isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") submit();
});
box.addEventListener("keypress", ({ isComposing, which, key }) => {
  if (isComposing || which === 229) return;
  if (key === "Enter") submit();
});
box.addEventListener("click", () => submit());
// Negative: React's generic event that carries the DOM keyboard event is React's; the flag is read from nativeEvent.
export function synthetic(e: SyntheticEvent<HTMLDivElement, KeyboardEvent>) {
  if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229) return;
  if (e.nativeEvent.key === "Enter") submit();
}
// Positive: the same event without the guard.
export function syntheticUnguarded(e: SyntheticEvent<HTMLDivElement, KeyboardEvent>) {
  if (e.nativeEvent.key === "Enter") submit(); // @expect rule17
}
// Negative: a DOM handler type inside a React generic keeps the DOM's flag.
export const handlerRef: React.MutableRefObject<(e: KeyboardEvent) => void> = React.useRef((e) => {
  if (e.isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") submit();
});
export function syntheticNamespace(e: React.SyntheticEvent<HTMLDivElement, KeyboardEvent>) {
  if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229) return;
  if (e.nativeEvent.key === "Enter") submit();
}
