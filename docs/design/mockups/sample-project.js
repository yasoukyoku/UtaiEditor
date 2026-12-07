/* The one sample project that every mockup window shows, and the sample readings of the computer it runs on.
   Sample content only: it is not UI text, not product data and not a decision.
   Every window takes positions, levels, notes and hardware readings from here, so two windows that
   show the same thing can not disagree.
   UTAI_SAMPLE.variant(name) gives a changed copy for a state screenshot (?sample=name); the project itself,
   which the 24 screenshots show, is never changed. */
window.UTAI_SAMPLE = (function () {
  "use strict";

  /* Lead vocal, chorus (Japanese). s = start beat inside the clip, d = length in beats,
     m = MIDI note number, l = lyric, p = phoneme hint. */
  var CHORUS = [
    { s: 0, d: 1, m: 64, l: "ひ", p: "- ひ" }, { s: 1, d: 1, m: 67, l: "か", p: "i か" },
    { s: 2, d: 1, m: 69, l: "り", p: "a り" }, { s: 3, d: 1, m: 71, l: "の", p: "i の" },
    { s: 4, d: 1, m: 69, l: "な", p: "o な" }, { s: 5, d: 1, m: 67, l: "か", p: "a か" },
    { s: 6, d: 1.75, m: 69, l: "で", p: "a で" },
    { s: 8, d: 1, m: 71, l: "う", p: "- う" }, { s: 9, d: 1, m: 69, l: "た", p: "u た" },
    { s: 10, d: 1, m: 67, l: "う", p: "a う" }, { s: 11, d: 1, m: 69, l: "よ", p: "u よ" },
    { s: 12, d: 1, m: 67, l: "ら", p: "o ら" }, { s: 13, d: 1, m: 66, l: "ら", p: "a ら" },
    { s: 14, d: 1.75, m: 64, l: "ら", p: "a ら" },
    { s: 16, d: 1, m: 67, l: "あ", p: "- あ" }, { s: 17, d: 1, m: 69, l: "さ", p: "a さ" },
    { s: 18, d: 2, m: 71, l: "の", p: "a の" },
    { s: 20, d: 1, m: 72, l: "ひ", p: "o ひ" }, { s: 21, d: 1, m: 71, l: "か", p: "i か" },
    { s: 22, d: 1.75, m: 69, l: "り", p: "a り" }
  ];

  /* Harmony, chorus (Mandarin): the lead line a diatonic third higher, same rhythm. */
  var HARMONY = [
    { s: 0, d: 1, m: 67, l: "在", p: "z ai" }, { s: 1, d: 1, m: 71, l: "晨", p: "ch en" },
    { s: 2, d: 1, m: 72, l: "光", p: "g uang" }, { s: 3, d: 1, m: 74, l: "里", p: "l i" },
    { s: 4, d: 1, m: 72, l: "轻", p: "q ing" }, { s: 5, d: 1, m: 71, l: "轻", p: "q ing" },
    { s: 6, d: 1.75, m: 72, l: "唱", p: "ch ang" },
    { s: 8, d: 1, m: 74, l: "让", p: "r ang" }, { s: 9, d: 1, m: 72, l: "歌", p: "g e" },
    { s: 10, d: 1, m: 71, l: "声", p: "sh eng" }, { s: 11, d: 1, m: 72, l: "飞", p: "f ei" },
    { s: 12, d: 1, m: 71, l: "向", p: "x iang" }, { s: 13, d: 1, m: 69, l: "远", p: "y uan" },
    { s: 14, d: 1.75, m: 67, l: "方", p: "f ang" },
    { s: 16, d: 1, m: 71, l: "啦", p: "l a" }, { s: 17, d: 1, m: 72, l: "啦", p: "l a" },
    { s: 18, d: 2, m: 74, l: "啦", p: "l a" },
    { s: 20, d: 1, m: 76, l: "啦", p: "l a" }, { s: 21, d: 1, m: 74, l: "啦", p: "l a" },
    { s: 22, d: 1.75, m: 72, l: "啦", p: "l a" }
  ];

  /* Lead vocal, verse: only its thumbnail is drawn. */
  var VERSE = [
    { s: 0, d: 1.5, m: 62 }, { s: 1.5, d: 0.5, m: 64 }, { s: 2, d: 2, m: 66 }, { s: 4, d: 1, m: 64 }, { s: 5, d: 1, m: 62 }, { s: 6, d: 1.75, m: 59 },
    { s: 8, d: 1.5, m: 62 }, { s: 9.5, d: 0.5, m: 64 }, { s: 10, d: 2, m: 67 }, { s: 12, d: 1, m: 66 }, { s: 13, d: 1, m: 64 }, { s: 14, d: 1.75, m: 62 },
    { s: 16, d: 1, m: 64 }, { s: 17, d: 1, m: 66 }, { s: 18, d: 2, m: 69 }, { s: 20, d: 1, m: 67 }, { s: 21, d: 1, m: 66 }, { s: 22, d: 1.75, m: 64 }
  ];

  /* Notes extracted from the piano recording, used only by the variant "extracted" (below): a dense, regular
     accompaniment, the hardest case for ghost notes. Starts are beats from the start of the piano clip.
     Bars 9 and 10: staccato eighths on E4. Bars 11 and 12: staccato eighths on F4 and A4 together.
     Bars 13 and 14: quarter notes that alternate between G4 and E4. Extracted notes carry no lyric */
  var EXTRACTED = [];
  (function () {
    var k;
    for (k = 0; k < 16; k++) EXTRACTED.push({ s: 32 + k * 0.5, d: 0.25, m: 64 });
    for (k = 0; k < 16; k++) { EXTRACTED.push({ s: 40 + k * 0.5, d: 0.25, m: 65 }); EXTRACTED.push({ s: 40 + k * 0.5, d: 0.25, m: 69 }); }
    for (k = 0; k < 8; k++) EXTRACTED.push({ s: 48 + k, d: 0.9, m: k % 2 ? 64 : 67 });
  })();

  /* Notes extracted from the piano recording, used only by the variant "fast" (below): notes that start close
     together, the case in which the start marks of a run have the least room (layout.references.runStart).
     Bars 9 and 10: staccato sixteenths on E4. Bar 11: sixteenths played legato on F4 and on A4 together.
     Bar 12: staccato thirty-seconds on G4, which at the usual zoom start closer together than a mark fits.
     Bars 13 and 14: sixteenths on E4 again, in the part of a wider roll */
  var EXTRACTED_FAST = [];
  (function () {
    var k;
    for (k = 0; k < 32; k++) EXTRACTED_FAST.push({ s: 32 + k * 0.25, d: 0.125, m: 64 });
    for (k = 0; k < 16; k++) { EXTRACTED_FAST.push({ s: 40 + k * 0.25, d: 0.25, m: 65 }); EXTRACTED_FAST.push({ s: 40 + k * 0.25, d: 0.25, m: 69 }); }
    for (k = 0; k < 32; k++) EXTRACTED_FAST.push({ s: 44 + k * 0.125, d: 0.0625, m: 67 });
    for (k = 0; k < 32; k++) EXTRACTED_FAST.push({ s: 48 + k * 0.25, d: 0.125, m: 64 });
  })();

  /* Short notes with longer lyrics, used only by the variants "short-lead" and "short-harmony" (below). A voice
     gets, in bars 10 and 11 of its chorus clip, four sixteenths with one character each, two eighths with two
     characters each, and one sixteenth with two characters that ends just before a note of the other voice on the
     same row. Shown as a reference in the roll of the other voice, these are ghost notes whose lyrics do not fit:
     the state shows what such a lyric does. Each entry replaces the notes of the clip that start in its beats */
  function withShort(notes, passage) {
    var out = notes.filter(function (n) { return !passage.some(function (p) { return n.s >= p.from && n.s < p.to; }); });
    passage.forEach(function (p) { out = out.concat(p.notes); });
    return out.sort(function (a, b) { return a.s - b.s; });
  }
  var CHORUS_SHORT = withShort(CHORUS, [
    { from: 4, to: 6, notes: [
      { s: 4, d: 0.25, m: 69, l: "な", p: "o な" }, { s: 4.25, d: 0.25, m: 69, l: "が", p: "a が" },
      { s: 4.5, d: 0.25, m: 69, l: "れ", p: "a れ" }, { s: 4.75, d: 0.25, m: 69, l: "る", p: "e る" },
      { s: 5, d: 0.5, m: 67, l: "ひか", p: "u ひ か" }, { s: 5.5, d: 0.5, m: 67, l: "りの", p: "a り の" }] },
    /* the sixteenth on B4 ends just before the note the harmony sings on that row at beat 10 */
    { from: 9, to: 10, notes: [{ s: 9, d: 0.5, m: 69, l: "た", p: "u た" }, { s: 9.5, d: 0.25, m: 71, l: "うた", p: "a う た" }] }
  ]);
  var HARMONY_SHORT = withShort(HARMONY, [
    { from: 4, to: 6, notes: [
      { s: 4, d: 0.25, m: 72, l: "轻", p: "q ing" }, { s: 4.25, d: 0.25, m: 72, l: "轻", p: "q ing" },
      { s: 4.5, d: 0.25, m: 72, l: "地", p: "d e" }, { s: 4.75, d: 0.25, m: 72, l: "唱", p: "ch ang" },
      { s: 5, d: 0.5, m: 71, l: "晨光", p: "ch en g uang" }, { s: 5.5, d: 0.5, m: 71, l: "轻轻", p: "q ing q ing" }] },
    /* the sixteenth on G4 ends just before the note the lead sings on that row at beat 10 */
    { from: 9, to: 10, notes: [{ s: 9, d: 0.5, m: 72, l: "歌", p: "g e" }, { s: 9.5, d: 0.25, m: 67, l: "歌声", p: "g e sh eng" }] }
  ]);

  var NONE = -Infinity;
  var SAMPLE = {
    /* 480 ticks per beat; the playhead is at beat 41.5 from the start of the song */
    transport: { bpm: 128, beatsPerBar: 4, ticksPerBeat: 480, bars: 16, playheadBeat: 41.5, loop: [32, 48] },

    /* the tracks from top to bottom (the master is not a track of the list) */
    trackOrder: ["lead", "harmony", "piano", "drums", "reverb"],

    /* kind (vocal, audio or bus), identity colour, bracket tag, and the voice of a vocal track or the file of an
       audio track. An audio track has note content only after its notes were extracted (notes: true); neither
       audio track of this project has, so neither can be shown as a reference in a roll (the variant "extracted"
       below changes that for a state screenshot).
       gain in dB, pan from -100 (left) to 100 (right), live and held peak per channel in dBFS,
       short-term loudness in LUFS, send levels in dB */
    tracks: {
      lead: { kind: "vocal", color: "hisui", tag: "UTAU", voice: "Mint VCV", gain: -3.5, pan: 0, live: [-7.4, -8.3], hold: [-4.1, -4.9], loud: -18.4, sends: { reverb: -9.0 } },
      harmony: { kind: "vocal", color: "sora", tag: "RVC", voice: "Jade v2", gain: -8.0, pan: -20, live: [-12.6, -11.8], hold: [-9.6, -10.2], loud: -23.0, sends: { reverb: -6.0 } },
      /* drawn over full scale on purpose, to show the over state of the meters */
      piano: { kind: "audio", color: "kaki", tag: "AUDIO", file: "piano_take2.wav", notes: false, gain: -6.0, pan: 15, live: [-2.6, -3.4], hold: [0.3, -0.6], loud: -16.8, sends: { reverb: -18.0 } },
      drums: { kind: "audio", color: "wakaba", tag: "AUDIO", file: "drums_loop.wav", notes: false, gain: -4.5, pan: 0, muted: true, live: [NONE, NONE], hold: [NONE, NONE], loud: NONE, sends: {} },
      reverb: { kind: "bus", color: "hai", tag: "BUS", gain: -10.0, pan: 0, live: [-18.2, -17.1], hold: [-14.8, -15.5], loud: -27.9, sends: {} },
      master: { gain: 0.0, pan: 0, live: [-4.6, -5.3], hold: [-1.6, -1.9], truePeak: -1.2, loud: -13.1, integrated: -14.6, target: -14.0 }
    },

    /* clips: start and length in beats from the start of the song */
    clips: {
      verse: { track: "lead", start: 8, beats: 24, notes: VERSE, rendered: 1 },
      chorus: { track: "lead", start: 32, beats: 24, notes: CHORUS, rendered: 0.38, lyricLang: "ja" },
      harmony: { track: "harmony", start: 32, beats: 24, notes: HARMONY, rendered: 0, lyricLang: "zh-Hans" },
      piano: { track: "piano", start: 0, beats: 64, rendered: 1 },
      drums: { track: "drums", start: 16, beats: 48, rendered: 1 }
    },

    /* The computer: sample readings with neutral names and round sizes, no real product and no model name.
       lane is the hardware lane the project renders on. For each device: the lanes that run on it, each ready or not
       (not ready: its runtime is not installed); load and ownLoad in percent; mem, ownMem and total in gigabytes
       (video memory for a GPU, main memory for the CPU). "own" is the part UtaiEditor itself uses.
       Two more samples for the states that show high readings (scale.usage, motion.usage):
       hardwareHigh  a render is running. The GPU is at 96%, nearly all of it UtaiEditor's own work, so its load
                     stays neutral; its video memory is at 93% of its total, which is high.
       hardwareBoth  the worst case for the display: both readings of both devices are high. Other programs take
                     most of the GPU and of the CPU, and both memories are nearly full */
    hardware: {
      lane: "cuda13",
      devices: [
        { name: "GPU 0", kind: "gpu", lanes: [{ name: "cuda13", ready: true }, { name: "cuda12-legacy", ready: false }, { name: "dml", ready: false }],
          load: 42, ownLoad: 38, mem: 6.2, ownMem: 3.4, total: 16 },
        { name: "CPU", kind: "cpu", lanes: [{ name: "cpu", ready: true }],
          load: 18, ownLoad: 11, mem: 12.4, ownMem: 2.1, total: 32 }
      ]
    },
    hardwareHigh: {
      lane: "cuda13",
      devices: [
        { name: "GPU 0", kind: "gpu", lanes: [{ name: "cuda13", ready: true }, { name: "cuda12-legacy", ready: false }, { name: "dml", ready: false }],
          load: 96, ownLoad: 91, mem: 14.9, ownMem: 11.6, total: 16 },
        { name: "CPU", kind: "cpu", lanes: [{ name: "cpu", ready: true }],
          load: 34, ownLoad: 22, mem: 21.3, ownMem: 4.8, total: 32 }
      ]
    },
    hardwareBoth: {
      lane: "cuda13",
      devices: [
        { name: "GPU 0", kind: "gpu", lanes: [{ name: "cuda13", ready: true }, { name: "cuda12-legacy", ready: false }, { name: "dml", ready: false }],
          load: 97, ownLoad: 24, mem: 15.2, ownMem: 6.1, total: 16 },
        { name: "CPU", kind: "cpu", lanes: [{ name: "cpu", ready: true }],
          load: 95, ownLoad: 9, mem: 30.1, ownMem: 4.4, total: 32 }
      ]
    }
  };

  /* Variants for state screenshots. Each returns a changed copy; the sample above stays as it is.
     extracted  the notes of the piano recording were extracted, so the piano track has note content and can be a
                reference: its row appears in the References choice, and its notes are drawn as ghost notes
     fast       the same with sixteenths and thirty-seconds: a reference whose notes start close together
     solo       the project as seen by a roll when no other track has notes: the References choice lists nothing
     short-lead, short-harmony
                the chorus of that voice has a passage of short notes with longer lyrics (above). The roll of the
                other voice shows it as a reference whose lyrics do not fit their notes */
  SAMPLE.variant = function (name) {
    var S = Object.assign({}, SAMPLE), key;
    S.tracks = Object.assign({}, SAMPLE.tracks);
    S.clips = Object.assign({}, SAMPLE.clips);
    if (name === "extracted" || name === "fast") {
      S.tracks.piano = Object.assign({}, SAMPLE.tracks.piano, { notes: true });
      S.clips.piano = Object.assign({}, SAMPLE.clips.piano, { notes: name === "fast" ? EXTRACTED_FAST : EXTRACTED });
    }
    if (name === "short-lead") S.clips.chorus = Object.assign({}, SAMPLE.clips.chorus, { notes: CHORUS_SHORT });
    if (name === "short-harmony") S.clips.harmony = Object.assign({}, SAMPLE.clips.harmony, { notes: HARMONY_SHORT });
    if (name === "solo") {
      for (key in S.tracks) if (S.tracks[key].kind === "vocal") S.tracks[key] = Object.assign({}, S.tracks[key], { reference: false });
    }
    return S;
  };
  return SAMPLE;
})();
