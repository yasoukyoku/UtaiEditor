// SPDX-License-Identifier: GPL-3.0-or-later
// The test fixture of the shell gates (docs/dev/drill-kit.md, "Fixture page"). It does on purpose what no page of the
// product may do, so that a gate can be seen to notice it. It has no tripwire, which would replace the audio API that
// the tone needs. tools/ci/check_test_fixture.py keeps it out of the product.
import { connectShell } from "../../../../ui/src/bridge/connectShell";
import { mountLyric } from "../../../../ui/test-pages/lyric/mountLyric";
import { pictureOn } from "./picture";

const element = (id: string) => {
  const found = document.getElementById(id);
  if (found === null) throw new Error(`#${id} is missing from index.html`);
  return found;
};

if (document.querySelector('meta[name="utai-test-fixture"]') === null) {
  throw new Error("this script belongs to the page of the test fixture");
}

const shell = connectShell();
const canvas = document.querySelector<HTMLCanvasElement>("canvas#picture");
if (canvas === null) throw new Error("#picture is missing from index.html");
const showPicture = pictureOn(canvas, element("picture-state"), element("root"));
for (const ground of ["normal", "black", "frozen"] as const) {
  element(`picture-${ground}`).addEventListener("click", () => showPicture(ground));
}
element("picture-open").addEventListener("click", () => {
  void shell?.bridge.windows.open({ kind: "picture", params: {} });
});

if (shell?.kind === "picture") {
  showPicture("normal");
} else {
  // The control of the gate for input methods: the lyric page with a handler that looks at the place of the key alone,
  // so the Enter that confirms a composition commits too.
  // eslint-disable-next-line utai/ime-safe-enter -- the gate must notice this
  mountLyric((event: KeyboardEvent) => event.code === "Enter");
}

// The tone of the silence gate: 440 Hz, soft, for two seconds. It passes a meter on its way to the output, because a
// context runs without any sound too. The context stays open after the tone, so that its state can be read, until Tone
// off closes it.
const newTone = () => {
  // eslint-disable-next-line no-restricted-globals -- the gate must notice the tone
  const context = new AudioContext();
  // eslint-disable-next-line no-restricted-globals -- a part of the tone
  const oscillator = new OscillatorNode(context, { frequency: 440 });
  // eslint-disable-next-line no-restricted-globals -- a part of the tone
  const gain = new GainNode(context, { gain: 0.01 });
  // eslint-disable-next-line no-restricted-globals -- a part of the tone
  const meter = new AnalyserNode(context);
  oscillator.connect(gain).connect(meter).connect(context.destination);
  oscillator.start();
  oscillator.stop(context.currentTime + 2);
  return { context, meter, peak: 0 };
};
let tone: ReturnType<typeof newTone> | null = null;
const showTone = () => {
  element("tone-state").textContent = tone?.context.state ?? "none";
  element("tone-peak").textContent = (tone?.peak ?? 0).toFixed(4);
};
setInterval(() => {
  if (tone === null) return;
  const samples = new Float32Array(tone.meter.fftSize);
  tone.meter.getFloatTimeDomainData(samples);
  tone.peak = samples.reduce((peak, sample) => Math.max(peak, Math.abs(sample)), tone.peak);
  showTone();
}, 50);
element("tone-on").addEventListener("click", () => {
  void tone?.context.close();
  tone = newTone();
  showTone();
});
element("tone-off").addEventListener("click", () => {
  void tone?.context.close();
  tone = null;
  showTone();
});
