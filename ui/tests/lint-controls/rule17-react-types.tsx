// Rule 17 with React's types imported by name: KeyboardEvent without a type argument, KeyboardEventHandler, a
// namespace import and a type alias, and the destructured forms of the native flag. Lines without an expectation
// marker must not be reported.
import { useCallback, type KeyboardEvent, type KeyboardEventHandler } from "react";
import * as R from "react";
import type { KeyboardEvent as SharedKey } from "./events";
import { Key } from "./keys";

declare function submit(): void;
declare const box: HTMLElement;
declare const widget: { onKeyDown: unknown; onKeyUp: unknown; onkeyup: unknown };
declare const eventName: string;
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

// Positive: an attachment decides the event over the type. This function's type comes from another module, but it
// is attached as a React prop, where the native flag alone is not enough.
function sharedOwn(e: SharedKey) {
  if (e.isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") submit(); // @expect rule17
}
export function SharedBox() {
  return <div onKeyDown={sharedOwn} />;
}

// Positive: more ways to type a handler.
export const typedByFunction: (e: KeyboardEvent<HTMLInputElement>) => void = (e) => {
  if (e.key === "Enter") submit(); // @expect rule17
};
export const typedByAs = ((e) => {
  if (e.key === "Enter") submit(); // @expect rule17
}) as KeyboardEventHandler<HTMLInputElement>;
export function useWrapped() {
  const handler: KeyboardEventHandler<HTMLInputElement> = useCallback((e) => {
    if (e.key === "Enter") submit(); // @expect rule17
  }, []);
  return handler;
}
export function unionTyped(e: KeyboardEvent<HTMLInputElement> | KeyboardEvent<HTMLTextAreaElement>) {
  if (e.key === "Enter") submit(); // @expect rule17
}
export function readonlyTyped(e: Readonly<KeyboardEvent<HTMLDivElement>>) {
  if (e.key === "Enter") submit(); // @expect rule17
}
// The global React namespace of @types/react (this file binds no name React): React's event, so its own flag is not
// enough.
export function globalNamespace(e: React.KeyboardEvent<HTMLDivElement>) {
  if ((e as unknown as { isComposing: boolean }).isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") submit(); // @expect rule17
}
export function withThis(this: HTMLElement, e: KeyboardEvent<HTMLElement>) {
  if (e.key === "Enter") submit(); // @expect rule17
}
export const thisTyped: (this: HTMLElement, e: KeyboardEvent<HTMLElement>) => void = function (e) {
  if (e.key === "Enter") submit(); // @expect rule17
};
export function Named() {
  const h = (e: { key: string }) => {
    if (e.key === "Enter") submit(); // @expect rule17
  };
  return <div onKeyDown={h} />;
}
export function defaultsUnguarded({ key = "" }: KeyboardEvent) {
  if (key === "Enter") submit(); // @expect rule17
}

// Positive: native attachments and other spellings of the comparison.
export const nativeProps = {
  onkeydown: (e: Event) => {
    if ((e as unknown as { key: string }).key === "Enter") submit(); // @expect rule17
  },
};
box.addEventListener("keypress", (e) => {
  if (e.charCode === 13) submit(); // @expect rule17
});
box.addEventListener("keydown", (e) => {
  if (e.key == "Enter") submit(); // @expect rule17
});
box.addEventListener("keydown", (e) => {
  if ("Enter" === e.key) submit(); // @expect rule17
});

// Positive: Enter through a constant or an enum member of this file, or a member named Enter of another module.
const ENTER = "Enter";
const ENTER_CODE = 13;
enum Keys {
  Enter = "Enter",
  Escape = "Escape",
}
export function byConstant(e: KeyboardEvent) {
  if (e.key === ENTER) submit(); // @expect rule17
}
export function byCodeConstant(e: KeyboardEvent) {
  if (e.keyCode === ENTER_CODE) submit(); // @expect rule17
}
export function byEnum(e: KeyboardEvent) {
  switch (e.key) {
    case Keys.Enter: // @expect rule17
      submit();
      break;
    case Keys.Escape:
      break;
  }
}
export function byForeignEnum(e: KeyboardEvent) {
  if (e.key === Key.Enter) submit(); // @expect rule17
}

// Negative: an unattached function typed with another module's type accepts either flag.
export function sharedNative(e: SharedKey) {
  if (e.nativeEvent.isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") submit();
}
// Negative: the flag through destructuring defaults, and copied into a local.
export function defaults({ key = "", keyCode = 0, nativeEvent: { isComposing = false } }: KeyboardEvent) {
  if (isComposing || keyCode === 229) return;
  if (key === "Enter") submit();
}
export function copied(e: KeyboardEvent) {
  const composing = e.nativeEvent.isComposing;
  if (composing || e.keyCode === 229) return;
  if (e.key === "Enter") submit();
}
// Negative: types that are not keyboard events or handlers.
export function init(e: KeyboardEventInit) {
  if (e.key === "Enter") submit();
}
export function fieldProps(p: { onKeyDown: KeyboardEventHandler<HTMLDivElement>; key: string }) {
  if (p.key === "Enter") submit();
}
// Negative: a prop passed through, by parameter or by destructuring, is checked where it is defined; the guarded
// native listener of the same component is not checked as a React handler.
export function PassThrough({ onKeyDown }: { onKeyDown: KeyboardEventHandler<HTMLDivElement> }) {
  box.addEventListener("keydown", (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === "Enter") submit();
  });
  return <div onKeyDown={onKeyDown} />;
}
export function Destructures(props: { onKeyPress: KeyboardEventHandler<HTMLDivElement> }) {
  const { onKeyPress } = props;
  box.addEventListener("keypress", (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === "Enter") submit();
  });
  return <div onKeyPress={onKeyPress} />;
}
// Negative: a hook that takes a native listener and returns props; the destructured prop is not the listener.
declare function useKeys(listener: (e: globalThis.KeyboardEvent) => void): {
  onKeyDown: KeyboardEventHandler<HTMLDivElement>;
};
export function HookProps() {
  const { onKeyDown } = useKeys((e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === "Enter") submit();
  });
  return <div onKeyDown={onKeyDown} />;
}
// Negative: typed keyboard handlers attached only to keyup are not checked by their type.
function keyUp(e: KeyboardEvent) {
  if (e.key === "Enter") submit();
}
function keyUpNative(e: Readonly<globalThis.KeyboardEvent>) {
  if (e.key === "Enter") submit();
}
export function Up() {
  box.addEventListener("keyup", keyUpNative);
  return <div onKeyUp={keyUp} />;
}
// Positive: a component's own prop of another name may deliver a keyboard event, and so may an object key of
// another name; a camelCase .onKeyDown assignment is not another event. Each function is checked by its type.
declare function LyricBox(props: { onInputKeyDown: KeyboardEventHandler<HTMLDivElement> }): null;
function lyricKey(e: KeyboardEvent<HTMLDivElement>) {
  if (e.key === "Enter") submit(); // @expect rule17
}
export function Lyric() {
  return <LyricBox onInputKeyDown={lyricKey} />;
}
function keyboardEnter(e: KeyboardEvent) {
  if (e.key === "Enter") submit(); // @expect rule17
}
export const lyricProps = { onKeyboardEnter: keyboardEnter };
function widgetKey(e: globalThis.KeyboardEvent) {
  if (e.key === "Enter") submit(); // @expect rule17
}
widget.onKeyDown = widgetKey;
// Positive: a camelCase member is a custom property, not the DOM's onkeyup.
function widgetKeyUp(e: globalThis.KeyboardEvent) {
  if (e.key === "Enter") submit(); // @expect rule17
}
widget.onKeyUp = widgetKeyUp;
// Positive: an event type that is not a literal could be keydown.
function anyEvent(e: globalThis.KeyboardEvent) {
  if (e.key === "Enter") submit(); // @expect rule17
}
box.addEventListener(eventName, anyEvent);
// Positive: an event type that is not a known DOM event could carry a keyboard event.
function customEvent(e: globalThis.KeyboardEvent) {
  if (e.key === "Enter") submit(); // @expect rule17
}
box.addEventListener("lyric-commit", customEvent);
// Positive: a function attached to keydown and to keyup is a keydown handler.
function bothKeys(e: KeyboardEvent) {
  if (e.key === "Enter") submit(); // @expect rule17
}
export function Both() {
  return <div onKeyDown={bothKeys} onKeyUp={bothKeys} />;
}
// Positive: an enum member initialised with "Enter", whatever its name.
enum Action {
  Submit = "Enter",
}
export function byEnumValue(e: KeyboardEvent) {
  if (e.key === Action.Submit) submit(); // @expect rule17
}
// Negative: keyup through an object key, a lower-case assignment and a component's onKeyUp prop.
function keyUpKey(e: KeyboardEvent) {
  if (e.key === "Enter") submit();
}
export const keyUpProps = { onKeyUp: keyUpKey };
function keyUpAssigned(e: globalThis.KeyboardEvent) {
  if (e.key === "Enter") submit();
}
widget.onkeyup = keyUpAssigned;
declare function Kit(props: { onKeyUp: KeyboardEventHandler<HTMLDivElement> }): null;
function kitKeyUp(e: KeyboardEvent) {
  if (e.key === "Enter") submit();
}
export function KitUp() {
  return <Kit onKeyUp={kitKeyUp} />;
}
function keyUpCapture(e: KeyboardEvent) {
  if (e.key === "Enter") submit();
}
export function UpCapture() {
  return <div onKeyUpCapture={keyUpCapture} />;
}
// Negative: an event whose own name ends in "capture".
function gotCapture(e: KeyboardEvent) {
  if (e.key === "Enter") submit();
}
export function PointerCapture() {
  return <div onGotPointerCapture={gotCapture} />;
}
// Negative: 229 through a const of the file.
const IME = 229;
export function imeConstant(e: KeyboardEvent) {
  if (e.nativeEvent.isComposing || e.keyCode === IME) return;
  if (e.key === "Enter") submit();
}
// Negative: names that refer to each other resolve to nothing, without looping.
export const loopA: KeyboardEventHandler<HTMLDivElement> = loopB;
export const loopB: KeyboardEventHandler<HTMLDivElement> = loopA;
export function Loop() {
  return <div onKeyDown={loopA} />;
}
