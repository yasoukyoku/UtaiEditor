/* Mockup helpers. Plain script, no framework, no network.
   - picks the UI language from ?lang=en|ja|zh and sets <html lang>
   - fills [data-i18n] elements from the page's own strings table
   - places faders, sliders, meters, hold lines and scale labels with one
     value-to-position function over the scale tokens (kit.data.js)
   - draws sample waveforms, note thumbnails and the piano roll (with the ghost notes of the reference tracks)
   - fills the References choice of a roll, the hardware panel and the hardware items of a status bar
   - ?sample=<name> takes a variant of the sample project for a state screenshot (sample-project.js)
   - loads the font files of the display face before a page script runs (U.start)
   - writes a reading of the display face (U.reading) and gives the cells of a transport readout their fields
     (U.readoutFields)
   - ?lint=1 runs layout checks and writes the result into #lint-out */
(function () {
  "use strict";
  var params = new URLSearchParams(location.search);
  var lang = params.get("lang");
  if (["en", "ja", "zh"].indexOf(lang) < 0) lang = "en";
  var HTML_LANG = { en: "en", ja: "ja", zh: "zh-Hans" };
  document.documentElement.lang = HTML_LANG[lang];

  var U = { lang: lang, htmlLang: HTML_LANG[lang], missing: [], spaces: [] };
  var THEME = window.UTAI_THEME || null;
  U.theme = THEME;
  /* lint mode lays the page out at the screenshot size, whatever the real viewport is */
  var forcedW = parseInt(params.get("vw") || "0", 10), forcedH = parseInt(params.get("vh") || "0", 10);
  if (params.get("lint") === "1" && forcedW && forcedH) {
    document.documentElement.style.width = forcedW + "px";
    document.documentElement.style.height = forcedH + "px";
  }
  /* low windows use the compact layout (layout.compactBelowHeight) */
  if (THEME && (forcedH || window.innerHeight) < THEME.layout.compactBelowHeight) {
    document.documentElement.setAttribute("data-compact", "");
  }

  /* ---- the faces that come from font files (kit.data.js: fonts) ----
     The display face of the live readouts is loaded from a font file in fonts/ (the @font-face rules of kit.css).
     Until a file is there the browser lays text out in the next face of the stack, so a page must not measure or
     draw before that. The files are asked for here, while the head is read; U.start(fn) runs the script of a page
     once every one of them is loaded, or has failed, which the layout check then reports (font-not-loaded).
     No network is involved: the files lie beside the pages */
  var FACES = ((THEME && THEME.fonts) || []).map(function (f) { return f.weight + ' 16px "' + f.family + '"'; });
  var FIGURES = "0123456789";
  var facesLoaded = Promise.all(FACES.map(function (f) { return document.fonts.load(f, FIGURES); }));
  U.start = function (fn) { facesLoaded.then(fn, fn); };
  U.facesMissing = function () { return FACES.filter(function (f) { return !document.fonts.check(f, FIGURES); }); };
  /* which of the three faces a text is set in: the first family of its stack */
  var DISPLAY_FAMILY = THEME && THEME.fonts && THEME.fonts.length ? THEME.fonts[0].family : null;
  function faceOf(cs) {
    var first = cs.fontFamily.split(",")[0].replace(/["']/g, "").trim();
    if (DISPLAY_FAMILY && first === DISPLAY_FAMILY) return "display";
    return /mono|consolas|courier|cascadia/i.test(first) ? "mono" : "ui";
  }

  function el(tag, cls, text) {
    var e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  }
  function svg(tag, attrs) {
    var e = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (var k in attrs) e.setAttribute(k, attrs[k]);
    return e;
  }
  U.el = el;
  U.svg = svg;
  U.query = params;
  /* the sample project, or the variant a state asks for (?sample=extracted, ?sample=fast, ?sample=solo,
     ?sample=short-lead, ?sample=short-harmony) */
  U.sample = function () {
    var S = window.UTAI_SAMPLE, name = params.get("sample");
    return name && S.variant ? S.variant(name) : S;
  };

  /* ---- one value-to-position function for every scale ----
     A scale is a list of [value, percent] stops; positions are linear between
     neighbouring stops and clamped at the ends. "-inf" sits at the bottom. */
  U.pos = function (scaleName, value) {
    var stops = THEME.scale[scaleName].stops.slice().sort(function (a, b) { return a[0] - b[0]; });
    if (value === null || value === undefined || isNaN(value) || value <= stops[0][0]) return stops[0][1];
    var last = stops[stops.length - 1];
    if (value >= last[0]) return last[1];
    for (var i = 0; i < stops.length - 1; i++) {
      var a = stops[i], b = stops[i + 1];
      if (value >= a[0] && value <= b[0]) return a[1] + (b[1] - a[1]) * (value - a[0]) / (b[0] - a[0]);
    }
    return last[1];
  };
  function num(text) { return text === "-inf" ? -Infinity : parseFloat(text); }
  /* signed level text with one decimal, and the infinity sign for silence.
     Negative numbers take the minus sign U+2212, which is as wide as the plus sign and the figures */
  var MINUS = "−";
  U.fmtLevel = function (v) {
    if (v === -Infinity || v === null || v === undefined) return MINUS + "∞";
    var s = Math.abs(v).toFixed(1);
    return (v > 0 ? "+" : (v < 0 ? MINUS : "")) + s;
  };
  U.signed = function (v) { return v > 0 ? "+" + v : (v < 0 ? MINUS + Math.abs(v) : String(v)); };
  /* A reading at the body size in the display face (.live). Its decimal point stands in a span of its own (.pt),
     which carries font.family.display.pointSpace of air on each side: the point of the face is narrow and would
     stand one pixel from the figures beside it at 13 px. The infinity sign of a silent level is the icon of the
     set, not a glyph of the face (font.family.display.infinity). U.readingHTML gives the markup of a reading,
     U.reading writes it into an element */
  U.readingHTML = function (text) {
    return String(text).replace(/[&<>]/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;" }[c]; })
      .replace(/\./g, '<span class="pt">.</span>').replace(/\u221E/g, '<i class="ico ico-infinity"></i>');
  };
  U.reading = function (node, text) { node.innerHTML = U.readingHTML(text); return node; };
  /* layout.transport: a cell of a transport readout is a field of fixed width, so that nothing after the display
     moves when a number changes. A reading names its field (data-cells: a key of layout.transport.cells); the
     field is that many cells of cellWidth em of the reading wide, and the unit of a reading stands directly after
     its number, so the cell of the tempo is its field and its unit. The cell takes the width (a reading that
     stands alone, as in a detached panel, takes it itself); a cell is never narrower than its caption */
  U.readoutFields = function () {
    var T = THEME.layout.transport;
    Array.prototype.forEach.call(document.querySelectorAll(".readout-value[data-cells]"), function (v) {
      var w = T.cells[v.getAttribute("data-cells")] * T.cellWidth * parseFloat(getComputedStyle(v).fontSize);
      var unit = v.querySelector(".readout-unit");
      if (unit) w += unit.getBoundingClientRect().width + parseFloat(getComputedStyle(unit).marginLeft);
      /* a length is laid out in 64ths of a pixel: the field is rounded up to the next, as the width of a text is */
      (v.closest(".readout-cell") || v).style.minWidth = (Math.ceil(w * 64 - 1e-6) / 64) + "px";
    });
  };
  /* Places everything that carries a level:
       [data-db]   .slider, .fader (--v), .meter (--lv), .meter-hold (bottom)   on scale.level
       [data-lufs] .meter (--lv), .meter-target (bottom)                         on scale.loudness
       [data-scale="level|loudness"]  gets one label per scale label
       [data-ticks="level|loudness"]  gets one tick per scale label
       .over-lamp[data-db]            is lit when the held peak has reached scale.meter.overFrom */
  U.levels = function () {
    var i, nodes = document.querySelectorAll("[data-db], [data-lufs]");
    for (i = 0; i < nodes.length; i++) {
      var n = nodes[i];
      var lufs = n.hasAttribute("data-lufs");
      var value = num(n.getAttribute(lufs ? "data-lufs" : "data-db"));
      var p = U.pos(lufs ? "loudness" : "level", value).toFixed(2) + "%";
      if (n.classList.contains("over-lamp")) { n.classList.toggle("is-on", value >= THEME.scale.meter.overFrom); continue; }
      if (n.classList.contains("meter-hold") || n.classList.contains("meter-target")) { n.style.bottom = p; n.hidden = value === -Infinity; continue; }
      n.style.setProperty(n.classList.contains("meter") ? "--lv" : "--v", p);
      /* a meter that shows a live level gets its reading mark: the top segment, one step lighter than the lamp of its zone */
      if (n.classList.contains("meter") && value !== -Infinity && !n.querySelector(".meter-tip")) {
        var zone = lufs ? "" : (value >= THEME.scale.meter.overFrom ? " is-high" : (value >= THEME.scale.meter.midFrom ? " is-mid" : ""));
        n.appendChild(el("i", "meter-tip" + zone));
      }
    }
    var scales = document.querySelectorAll("[data-scale], [data-ticks]");
    for (i = 0; i < scales.length; i++) {
      var host = scales[i], ticks = host.hasAttribute("data-ticks");
      var name = host.getAttribute(ticks ? "data-ticks" : "data-scale");
      var mark = host.getAttribute("data-mark");
      host.textContent = "";
      THEME.scale[name].labels.forEach(function (v) {
        var e = el(ticks ? "i" : "span", "", ticks ? undefined : U.signed(v));
        e.style.bottom = U.pos(name, v).toFixed(2) + "%";
        if (ticks && v === 0) e.className = "is-zero";
        if (!ticks && mark !== null && parseFloat(mark) === v) e.className = "is-mark";
        host.appendChild(e);
      });
    }
  };

  /* ---- strings ---- */
  /* House rule for Japanese and Chinese strings: a space between a Latin word or a
     number and kana or kanji is a no-break space (U+00A0), never an ASCII space,
     so a wrapped line can not start with a particle or a counter. */
  var CJK_SPACE = /[\u3040-\u30FF\u3400-\u9FFF\uFF00-\uFFEF] | (?=[\u3040-\u30FF\u3400-\u9FFF\uFF00-\uFFEF])/;
  U.i18n = function (table) {
    U.table = table;
    for (var key0 in table) {
      ["ja", "zh"].forEach(function (l) {
        if (table[key0][l] !== undefined && CJK_SPACE.test(table[key0][l])) U.spaces.push(key0 + " [" + l + "]");
      });
    }
    var nodes = document.querySelectorAll("[data-i18n]");
    for (var i = 0; i < nodes.length; i++) {
      var key = nodes[i].getAttribute("data-i18n");
      var entry = table[key];
      if (!entry || entry[lang] === undefined) { U.missing.push(key); nodes[i].textContent = "[" + key + "]"; continue; }
      nodes[i].textContent = entry[lang];
    }
    var tips = document.querySelectorAll("[data-i18n-title]");
    for (var j = 0; j < tips.length; j++) {
      var k2 = tips[j].getAttribute("data-i18n-title");
      if (table[k2] && table[k2][lang] !== undefined) tips[j].setAttribute("title", table[k2][lang]);
      else U.missing.push(k2);
    }
    for (var key3 in table) {
      var e3 = table[key3];
      if (e3.en === undefined || e3.ja === undefined || e3.zh === undefined) U.missing.push("incomplete:" + key3);
    }
  };
  U.t = function (key) {
    var entry = U.table && U.table[key];
    if (!entry || entry[lang] === undefined) { U.missing.push(key); return "[" + key + "]"; }
    return entry[lang];
  };

  /* ---- brand mark: the owner's icon reduced to ring, arc and note ---- */
  U.brand = function () {
    var hosts = document.querySelectorAll(".brand-mark");
    for (var i = 0; i < hosts.length; i++) {
      var s = svg("svg", { viewBox: "0 0 24 24", "aria-hidden": "true" });
      s.appendChild(svg("circle", { cx: 12, cy: 12, r: 10, "class": "bm-ring", "stroke-width": 2.6 }));
      s.appendChild(svg("path", { d: "M6.2 13.4a5 5 0 0 0 9.4 2.2", "class": "bm-arc", "stroke-width": 1.8 }));
      s.appendChild(svg("circle", { cx: 10.4, cy: 14.6, r: 2.9, "class": "bm-note" }));
      s.appendChild(svg("path", { d: "M12 14.6V5.2h1.1c.5 2 2.6 2.7 3.5 5l-.9.5c-.7-1.3-1.5-1.9-2.3-2.2v6.1z", "class": "bm-note" }));
      hosts[i].appendChild(s);
    }
  };

  /* ---- deterministic random ---- */
  U.rng = function (seed) {
    var s = seed >>> 0;
    return function () {
      s = (s + 0x6D2B79F5) >>> 0;
      var t = Math.imul(s ^ (s >>> 15), 1 | s);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  };

  /* ---- waveform thumbnail: fills every svg[data-wave] ---- */
  U.waves = function () {
    var nodes = document.querySelectorAll("svg[data-wave]");
    for (var i = 0; i < nodes.length; i++) {
      var node = nodes[i];
      var kind = node.getAttribute("data-wave");
      var seed = parseInt(node.getAttribute("data-seed") || "1", 10);
      var beats = parseInt(node.getAttribute("data-beats") || "32", 10);
      var n = beats * 8;
      var r = U.rng(seed);
      var up = [], dn = [];
      for (var x = 0; x <= n; x++) {
        var beatPos = (x / 8) % 4;
        var a;
        if (kind === "drums") {
          var frac = (x % 8) / 8;
          var hit = (Math.floor(x / 8) % 2 === 0) ? 1 : 0.72;
          var off = (x % 8 === 4) ? 0.45 : 0;
          a = Math.max(hit * Math.exp(-frac * 5.2), off * Math.exp(-((x % 4) / 4) * 4)) * (0.75 + 0.25 * r()) + 0.05 * r();
        } else {
          var chord = Math.exp(-(((x / 8) % 2) / 2) * 1.6);
          a = (0.28 + 0.5 * chord) * (0.7 + 0.3 * r()) * (beatPos < 0.2 ? 1.1 : 1);
        }
        a = Math.min(0.96, a);
        up.push(x + " " + (50 - a * 48).toFixed(1));
        dn.push(x + " " + (50 + a * 46 * (0.85 + 0.15 * r())).toFixed(1));
      }
      node.setAttribute("viewBox", "0 0 " + n + " 100");
      node.setAttribute("preserveAspectRatio", "none");
      node.appendChild(svg("path", { d: "M" + up.join("L") + "L" + dn.reverse().join("L") + "Z", "class": "wave-fill" }));
    }
  };

  /* ---- note thumbnails on vocal clips ---- */
  U.thumbs = function (sets) {
    var nodes = document.querySelectorAll("svg[data-thumb]");
    for (var i = 0; i < nodes.length; i++) {
      var node = nodes[i];
      var set = sets[node.getAttribute("data-thumb")];
      if (!set) continue;
      var lo = 999, hi = -999, j;
      for (j = 0; j < set.notes.length; j++) { lo = Math.min(lo, set.notes[j].m); hi = Math.max(hi, set.notes[j].m); }
      node.setAttribute("viewBox", "0 0 " + set.beats + " 100");
      node.setAttribute("preserveAspectRatio", "none");
      for (j = 0; j < set.notes.length; j++) {
        var nt = set.notes[j];
        var y = 78 - ((nt.m - lo) / Math.max(1, hi - lo)) * 62;
        node.appendChild(svg("rect", { x: nt.s + 0.06, y: y.toFixed(1), width: Math.max(0.2, nt.d - 0.12), height: 12, "class": "thumb-note" }));
      }
    }
  };

  /* ---- piano roll ---- */
  function pitchAt(notes, b, bpm) {
    // target pitch with glides between neighbours and vibrato on long notes
    var cur = null, i;
    for (i = 0; i < notes.length; i++) if (b >= notes[i].s && b < notes[i].s + notes[i].d) { cur = i; break; }
    if (cur === null) return null;
    var n = notes[cur], p = n.m;
    var glide = 0.22;
    var prev = cur > 0 ? notes[cur - 1] : null;
    var next = cur < notes.length - 1 ? notes[cur + 1] : null;
    function smooth(t) { t = Math.max(0, Math.min(1, t)); return t * t * (3 - 2 * t); }
    if (prev && Math.abs(prev.s + prev.d - n.s) < 0.01 && b - n.s < glide) {
      var t1 = 0.5 + (b - n.s) / (2 * glide);
      p = prev.m + (n.m - prev.m) * smooth(t1);
      p += (n.m - prev.m) * 0.07 * Math.sin(Math.PI * (b - n.s) / glide);
    } else if (!prev || Math.abs(prev.s + prev.d - n.s) >= 0.01) {
      if (b - n.s < glide) p = n.m - 0.6 * (1 - smooth((b - n.s) / glide));
    }
    if (next && Math.abs(n.s + n.d - next.s) < 0.01 && n.s + n.d - b < glide) {
      var t2 = 0.5 - (n.s + n.d - b) / (2 * glide);
      p = n.m + (next.m - n.m) * smooth(t2);
    } else if ((!next || Math.abs(n.s + n.d - next.s) >= 0.01) && n.s + n.d - b < glide * 1.4) {
      p = n.m - 0.9 * smooth(1 - (n.s + n.d - b) / (glide * 1.4));
    }
    if (n.d >= 1.5) {
      var rel = (b - n.s) / n.d;
      if (rel > 0.3) {
        var depth = 0.32 * smooth((rel - 0.3) / 0.25) * (rel > 0.92 ? smooth((1 - rel) / 0.08) : 1);
        var secs = (b - n.s) * 60 / bpm;
        p += depth * Math.sin(2 * Math.PI * 5.6 * secs);
      }
    }
    return p;
  }

  /* Everything the roll draws is marked data-gen, so a redraw can remove it.
     The roll is redrawn on resize: positions are computed in pixels. */
  U.pianoRoll = function (root, d) {
    var res = drawRoll(root, d);
    window.addEventListener("resize", function () { drawRoll(root, d); });
    return res;
  };

  function drawRoll(root, d) {
    var el = function (tag, cls, text) { var e = U.el(tag, cls, text); e.setAttribute("data-gen", ""); return e; };
    var svg = function (tag, attrs) { var e = U.svg(tag, attrs); e.setAttribute("data-gen", ""); return e; };
    Array.prototype.forEach.call(root.querySelectorAll("[data-gen]"), function (old) { old.remove(); });
    var grid = root.querySelector(".pr-grid");
    var keys = root.querySelector(".pr-keys");
    var ruler = root.querySelector(".pr-ruler");
    var phs = root.querySelector(".pr-ph");
    var over = root.querySelector(".pr-overlay");
    [grid, keys, ruler, phs].forEach(function (v) { v.setAttribute("data-scroll", ""); });
    var rowH = d.rowH;
    root.style.setProperty("--row-h", rowH + "px");
    var W = grid.clientWidth, H = grid.clientHeight;
    var beats = d.bars * d.beatsPerBar;
    var ppb = W / beats;
    var rows = Math.ceil(H / rowH);
    var lo = 999, hi = -999, i;
    for (i = 0; i < d.notes.length; i++) { lo = Math.min(lo, d.notes[i].m); hi = Math.max(hi, d.notes[i].m); }
    var top = Math.round((lo + hi) / 2 + (H / rowH) / 2 - 0.5);
    function X(b) { return Math.round(b * ppb); }

    for (i = 0; i < rows; i++) {
      var m = top - i, pc = ((m % 12) + 12) % 12;
      var sharp = [1, 3, 6, 8, 10].indexOf(pc) >= 0;
      var r = el("div", "pr-row" + (sharp ? " pr-row--sharp" : "") + (pc === 0 ? " pr-row--c" : ""));
      r.style.top = (i * rowH) + "px";
      grid.appendChild(r);
      /* C and F close a group of keys with a dark line; the natural below (B, E) starts with its light top edge;
         every other natural lies below a sharp key and carries its shadow */
      var k = el("div", "pr-key" + (sharp ? " pr-key--sharp" : "") + ((pc === 0 || pc === 5) ? " pr-key--edge" : "") + ((pc === 11 || pc === 4) ? " pr-key--top" : "") + ((!sharp && pc !== 11 && pc !== 4) ? " pr-key--under" : ""));
      k.style.top = (i * rowH) + "px";
      keys.appendChild(k);
      if (pc === 0 && (i + 1) * rowH <= H) {
        var kl = el("span", "pr-key-label", "C" + (Math.floor(m / 12) - 1));
        kl.style.top = (i * rowH) + "px";
        keys.appendChild(kl);
        var kt = el("i", "pr-key-tick");
        kt.style.top = (i * rowH) + "px";
        keys.appendChild(kt);
      }
    }
    /* the follow spot: the phrase that holds the selected note is lit. A phrase is a run of notes with no rest of
       layout.phraseBreakBeats or more between them; its light reaches from the start of its first note to the start
       of the next phrase (to the end of its last note when a rest of layout.spotTailBeats or more follows).
       No selection: no spot. The spot follows the selection, never the playhead (motion.spot) */
    if (d.selected !== undefined && d.selected !== null && d.notes[d.selected]) {
      var brk = THEME.layout.phraseBreakBeats, tail = THEME.layout.spotTailBeats, pa = d.selected, pb = d.selected;
      while (pa > 0 && d.notes[pa].s - (d.notes[pa - 1].s + d.notes[pa - 1].d) < brk) pa--;
      while (pb < d.notes.length - 1 && d.notes[pb + 1].s - (d.notes[pb].s + d.notes[pb].d) < brk) pb++;
      var pEnd = d.notes[pb].s + d.notes[pb].d;
      if (pb < d.notes.length - 1 && d.notes[pb + 1].s - pEnd < tail) pEnd = d.notes[pb + 1].s;
      var pFrom = X(d.notes[pa].s), pTo = X(Math.min(beats, pEnd));
      var spot = el("div", "pr-spot");
      spot.style.left = pFrom + "px";
      spot.style.width = (pTo - pFrom) + "px";
      grid.appendChild(spot);
      var lamp = el("div", "pr-spot-lamp");
      lamp.style.left = pFrom + "px";
      lamp.style.width = (pTo - pFrom) + "px";
      ruler.appendChild(lamp);
    }
    /* subdivision lines are drawn only when they are at least layout.subdivisionMinSpacing apart */
    var sub = d.sub || 2;
    if (ppb / sub < THEME.layout.subdivisionMinSpacing) sub = 1;
    for (i = 0; i <= beats * sub; i++) {
      var b = i / sub;
      var cls = "pr-line";
      if (i % (sub * d.beatsPerBar) === 0) cls += " pr-line--bar";
      else if (i % sub === 0) cls += " pr-line--beat";
      var ln = el("div", cls);
      ln.style.left = Math.min(W - 1, X(b)) + "px";
      grid.appendChild(ln);
    }
    for (i = 0; i < d.bars; i++) {
      var rb = el("div", "pr-ruler-bar", String(d.startBar + i));
      rb.style.left = X(i * d.beatsPerBar) + "px";
      ruler.appendChild(rb);
      for (var q = 1; q < d.beatsPerBar; q++) {
        var tk = el("div", "pr-ruler-beat");
        tk.style.left = X(i * d.beatsPerBar + q) + "px";
        ruler.appendChild(tk);
      }
    }
    if (d.partStart !== undefined) {
      var ps = el("div", "pr-part");
      ps.style.left = X(d.partStart) + "px";
      grid.appendChild(ps);
    }

    /* ghost notes: the notes of the reference tracks (layout.references), translucent, each with its lyric in the
       language of its own clip. They are drawn here, before the notes of this clip, so they lie below its notes, its
       lyric plates, its pitch curve and its handles; they take no part in the follow spot, the hero or the curve rules.
       g.offset is the start of the reference clip measured from the start of this clip, in beats.
       The view stays centred on the notes of this clip: a ghost note whose row is not wholly in view is scrolled
       out and is not drawn.
       Lyric: the lyrics stand in a layer of their own above all ghost bodies (they are placed further down, once
       the notes and the lyric plates of this clip have their places). A lyric that does not fit its note runs
       past it; a note without a lyric, such as a note extracted from audio, is its body alone.
       Runs: layout.references.runMinNotes or more ghost notes of one track on one row, each at most runMaxSpan px
       long and at most runMaxSpan px from the next, are a run. The rests inside a run are bridged (.ghost-gap), so
       a dense, regular reference is one quiet band and not a stripe of blocks. The start of a note stays readable
       inside the band wherever a mark fits (layout.references.runStart): the bridge ends runStartGap px before
       the next note, so the row shows there as one dark pixel, and that note keeps its left edge. Three cases, by
       the distance between two starts: from runStepMinSpacing px the rest is the tone of a marked run and the end
       of a note shows as a step (.is-marked); from runStartMinSpacing px the start is marked and the rest takes
       the body tone (.is-level); below that no mark fits inside the limits of a large pattern, the bridge runs
       through in the approved tone and the edge is left out. ?bridge=off draws the same notes without the
       bridges, to measure what the rule prevents */
    var REF = THEME.layout.references, above = {}, ghostLyrics = [], ghostEdges = {};
    /* The references come in the order of the track list. A ghost note is one flat colour and nothing adds up: where
       ghost notes of two tracks overlap, the note of the track higher in the list covers the other. `above` holds,
       for each row, the spans the tracks drawn so far take; a note or a bridge of a later track is drawn only where
       they leave it free (in pieces, when a note above cuts it in two) */
    function free(gy, x0, x1) {
      var spans = [[x0, x1]];
      (above[gy] || []).forEach(function (t) {
        var next = [];
        spans.forEach(function (sp) {
          if (t[1] <= sp[0] || t[0] >= sp[1]) { next.push(sp); return; }
          if (t[0] > sp[0]) next.push([sp[0], t[0]]);
          if (t[1] < sp[1]) next.push([t[1], sp[1]]);
        });
        spans = next;
      });
      return spans;
    }
    (d.ghost || []).forEach(function (g) {
      var byRow = {};
      g.notes.forEach(function (gn) {
        var gs = gn.s + (g.offset || 0), gy = (top - gn.m) * rowH;
        if (gs >= beats || gs + gn.d <= 0 || gy < 0 || gy + rowH > H) return;
        /* a note is at least one pixel wide, so that it shows at every zoom */
        var gx = X(Math.max(0, gs)) + 1, gw = Math.max(1, X(Math.min(beats, gs + gn.d)) - X(Math.max(0, gs)) - 1);
        /* at: where the note starts at the current zoom, before it is placed on whole pixels */
        var note = { x0: gx, x1: gx + gw, at: gs * ppb, els: [] };
        free(gy, gx, gx + gw).forEach(function (sp) {
          var ge = el("div", "note note--ghost " + g.cls + (sp[1] - sp[0] < 2 ? " is-thin" : ""));
          ge.style.left = sp[0] + "px";
          ge.style.width = (sp[1] - sp[0]) + "px";
          ge.style.top = gy + "px";
          grid.appendChild(ge);
          note.els.push(ge);
          /* the two side edges of the note, or of this piece of it, for the lyrics that may run over them
             (layout.references.lyricEdges) */
          (ghostEdges[gy] = ghostEdges[gy] || []).push({ el: ge, left: sp[0], right: sp[1] - 1 });
          /* the lyric starts where the text of a note starts: after the edge and the padding of the body. A note
             that is covered where it starts, by a note of a track higher in the list, is covered with its lyric */
          if (gn.l && gs >= 0 && sp[0] === gx) ghostLyrics.push({ text: gn.l, lang: g.lyricLang, cls: g.cls, x: gx + 3, y: gy, body: ge, noteW: gw });
        });
        (byRow[gy] = byRow[gy] || []).push(note);
      });
      Object.keys(byRow).forEach(function (gy) {
        var row = byRow[gy].sort(function (a, b) { return a.x0 - b.x0; });
        function short(n) { return n.x1 - n.x0 <= REF.runMaxSpan; }
        for (var a = 0, b; a < row.length && params.get("bridge") !== "off"; a = b + 1) {
          b = a;
          while (b + 1 < row.length && short(row[b]) && short(row[b + 1]) && row[b + 1].x0 >= row[b].x1 && row[b + 1].x0 - row[b].x1 <= REF.runMaxSpan) b++;
          if (b - a + 1 < REF.runMinNotes) continue;
          for (var k = a; k < b; k++) {
            /* inside a run a note gives up the edge at its end. Its start stays readable: the bridge before it
               ends runStartGap px short, and the note keeps its left edge. With the starts runStepMinSpacing px
               apart or more the rest is the tone of a marked run, and the step from the body down to it marks the
               end of the note; closer than that the rest takes the body tone. Notes that start closer than
               runStartMinSpacing px to the one before give up their left edge too, and the bridge runs up to
               them in the approved tone. The distance is the one of the starts at the current zoom, so every
               gap of an even passage is drawn alike, wherever the pixel grid puts its notes */
            var spacing = row[k + 1].at - row[k].at, marked = spacing >= REF.runStartMinSpacing;
            var tone = !marked ? "" : (spacing >= REF.runStepMinSpacing ? " is-marked" : " is-level");
            row[k].els.forEach(function (e) { e.classList.add("no-right"); });
            if (!marked) row[k + 1].els.forEach(function (e) { e.classList.add("no-left"); });
            free(gy, row[k].x1, row[k + 1].x0 - (marked ? REF.runStartGap : 0)).forEach(function (sp) {
              if (sp[1] <= sp[0]) return;
              var gap = el("div", "ghost-gap " + g.cls + tone);
              gap.style.left = sp[0] + "px";
              gap.style.width = (sp[1] - sp[0]) + "px";
              gap.style.top = gy + "px";
              grid.appendChild(gap);
            });
          }
        }
        row.forEach(function (n) { (above[gy] = above[gy] || []).push([n.x0, n.x1]); });
      });
    });
    /* the lyrics of the ghost notes, above every ghost body and below everything of this clip. Where each
       stands and how much of it is shown is decided below (flowGhostLyrics) */
    ghostLyrics.forEach(function (L, index) {
      L.el = el("span", "ghost-lyric " + L.cls, L.text);
      L.el.setAttribute("lang", L.lang);
      L.el.style.left = L.x + "px";
      L.el.style.top = (L.y + 1) + "px";
      /* the check of the page finds the body a lyric belongs to by this pair */
      L.body.setAttribute("data-ghost", index);
      L.el.setAttribute("data-ghost-of", index);
      grid.appendChild(L.el);
    });

    // notes and phoneme hints
    for (i = 0; i < d.notes.length; i++) {
      var n = d.notes[i];
      var ne = el("div", "note" + (i === d.selected ? " is-selected is-hero" : ""));
      ne.style.left = (X(n.s) + 1) + "px";
      ne.style.width = (X(n.s + n.d) - X(n.s) - 1) + "px";
      ne.style.top = ((top - n.m) * rowH) + "px";
      grid.appendChild(ne);
      var pe = el("div", "ph", n.p);
      pe.setAttribute("lang", d.lyricLang);
      pe.style.left = X(n.s) + "px";
      pe.style.width = (X(n.s + n.d) - X(n.s)) + "px";
      phs.appendChild(pe);
    }

    /* lyrics sit on a plate above the pitch curve, so the curve never crosses a glyph. The plates are placed
       before the curve is drawn, because the coloured stroke of a curve stops short of them (see below) */
    var plates = [];
    for (i = 0; i < d.notes.length; i++) {
      var nl = d.notes[i];
      var plate = el("span", "note-lyric" + (i === d.selected ? " is-selected is-hero" : ""), nl.l);
      plate.setAttribute("lang", d.lyricLang);
      var plx = X(nl.s) + 2, ply = (top - nl.m) * rowH + 1;
      plate.style.left = plx + "px";
      plate.style.top = ply + "px";
      grid.appendChild(plate);
      plates.push({ x: plx, y: ply, w: Math.ceil(plate.getBoundingClientRect().width), h: rowH - 3, el: plate, right: X(nl.s + nl.d) - 1 });
    }

    // pitch curve
    var s = svg("svg", { "class": "pr-svg", width: W, height: H, viewBox: "0 0 " + W + " " + H });
    var segs = [], curSeg = null, px;
    for (px = 0; px <= W; px += 2) {
      var bb = px / ppb;
      var p = pitchAt(d.notes, bb, d.bpm);
      if (p === null) { curSeg = null; continue; }
      var man = d.manual && bb >= d.manual[0] && bb <= d.manual[1];
      if (man) p += 0.28 * Math.sin((bb - d.manual[0]) / (d.manual[1] - d.manual[0]) * Math.PI) ;
      var y = (top - p + 0.5) * rowH;
      if (!curSeg || curSeg.man !== man) {
        var last = curSeg && curSeg.pts.length ? curSeg.pts[curSeg.pts.length - 1] : null;
        curSeg = { man: man, pts: [] };
        if (last) curSeg.pts.push(last);
        segs.push(curSeg);
      }
      curSeg.pts.push(px + " " + y.toFixed(1));
    }
    /* How a curve is drawn. Above the curve lie the lyric plates, each with a lit rim of its own, and the handles
       of a hand-drawn part (control points on a dark ground). Four rules keep the colour of a curve from meeting a
       rim edge to edge and leave no loose dot behind:
       1. The coloured stroke stops layout.curvePlateGap before every lyric plate, on whole pixels, while its dark
          halo runs on under the plate: where a curve goes under a plate it ends in a dark cap.
       2. A curve is drawn in pieces. A piece is a run of the curve between two things that hide it or end it: a
          plate, the ground of a handle, the end of the curve. A piece shorter than layout.curveMinPiece that ends at
          a plate or at a handle is left out together with its halo (the first pixels of a phrase before the curve
          goes under the lyric of its first note, a sliver between a lyric and a handle).
       3. The joint of a computed and a hand-drawn part is marked with a small dark break only between two pieces
          that are drawn; otherwise the piece that is drawn ends in the round cap of its halo.
       4. Handles lie in a layer above the lyric plates, so a handle is never cut by a plate. */
    var gap = THEME.layout.curvePlateGap, minPiece = THEME.layout.curveMinPiece;

    /* rule 1: one clip per plate (the grid without that plate grown by the gap); nested groups intersect the
       clips, so plates that overlap need no special case. The clips are built below, once every plate has its
       final place */
    var clipIds = [], defs = svg("defs", {});
    s.appendChild(defs);
    function buildClips() {
      plates.forEach(function (pl) {
        var id = "curve-clip-" + (U.clipSeq = (U.clipSeq || 0) + 1);
        var cp = svg("clipPath", { id: id, clipPathUnits: "userSpaceOnUse" });
        cp.appendChild(svg("path", { "clip-rule": "evenodd", d: "M0 0H" + W + "V" + H + "H0Z" +
          "M" + (pl.x - gap) + " " + (pl.y - gap) + "h" + (pl.w + 2 * gap) + "v" + (pl.h + 2 * gap) + "h" + (-(pl.w + 2 * gap)) + "Z" }));
        defs.appendChild(cp);
        clipIds.push(id);
      });
    }
    function clear(node) {
      for (var k = 0; k < clipIds.length; k++) {
        var g = svg("g", { "clip-path": "url(#" + clipIds[k] + ")" });
        g.appendChild(node);
        node = g;
      }
      return node;
    }
    function xyOf(pt) { var q = pt.split(" "); return [parseFloat(q[0]), parseFloat(q[1])]; }

    /* The handles of the hand-drawn parts: a dark ground of 11 px on whole pixels round each control point. These
       are sample positions: one that would fall on a lyric is moved along the curve until its ground is clear of the
       plate and of the gap round it, so the mockups show whole handles beside whole lyrics. In the product a point
       stands where it was set and the lyric moves aside instead (layout.curveRules.lyricClear): a control point never
       covers a lyric. d.points (beats) shows that rule: the points stand exactly there, and a lyric plate that the
       ground of a handle would reach, or the gap round it, slides to the right along its note until it is clear;
       when its note has no room it stands in the row above, or in the row below when a handle takes the row above */
    function onPlate(pt) {
      var p = xyOf(pt), cx = Math.round(p[0]), cy = Math.round(p[1]);
      return plates.some(function (pl) {
        return cx - 5 < pl.x + pl.w + gap && cx + 6 > pl.x - gap && cy - 5 < pl.y + pl.h + gap && cy + 6 > pl.y - gap;
      });
    }
    var grounds = [];
    for (i = 0; i < segs.length; i++) {
      segs[i].cps = [];
      if (!segs[i].man) continue;
      var count = segs[i].pts.length, step = Math.max(1, Math.floor(count / 4)), placed = -9;
      var wanted = [];
      if (d.points) {
        d.points.forEach(function (beat) {
          var at = Math.round((beat * ppb - xyOf(segs[i].pts[0])[0]) / 2);
          if (at > 0 && at < count - 1) wanted.push(at);
        });
      } else {
        for (var c = step; c < count - 1; c += step) wanted.push(c);
      }
      for (var w = 0; w < wanted.length; w++) {
        var ci = wanted[w];
        if (!d.points) while (ci < count - 1 && onPlate(segs[i].pts[ci])) ci++;
        if (ci >= count - 1 || ci <= placed + 6) continue;
        placed = ci;
        segs[i].cps.push(ci);
        var cxy = xyOf(segs[i].pts[ci]);
        grounds.push({ x: Math.round(cxy[0]) - 5, y: Math.round(cxy[1]) - 5, w: 11, h: 11 });
      }
    }
    /* layout.curveRules.lyricClear: the point stays, the lyric moves */
    function reached(pl) {
      return grounds.some(function (r) { return r.x < pl.x + pl.w + gap && r.x + r.w > pl.x - gap && r.y < pl.y + pl.h + gap && r.y + r.h > pl.y - gap; });
    }
    if (d.points) {
      plates.forEach(function (pl) {
        if (!reached(pl)) return;
        var home = { x: pl.x, y: pl.y };
        while (reached(pl) && pl.x + pl.w < pl.right) pl.x++;
        if (reached(pl)) { pl.x = home.x; pl.y = home.y - rowH; }
        if (reached(pl)) pl.y = home.y + rowH;
        pl.el.style.left = pl.x + "px";
        pl.el.style.top = pl.y + "px";
        pl.el.setAttribute("data-moved", "");
      });
    }
    /* layout.references.lyricFlow, lyricCut, lyricEdges: a ghost lyric that does not fit its note is not hidden.
       It runs past the end of a short note, onto the row, the way the lyric of a note of this clip does. The
       lyrics of a row are set from left to right as running text: a lyric starts where the text of its note
       starts, or directly after the lyric before it when that one reaches further, on a whole pixel. It may start
       late by at most lyricMaxDrift of the length of its note. When the lyric before it reaches further than
       that, that lyric is shortened to whole characters, never below one, until this one starts in time; when even
       that leaves no room, this lyric is not drawn at this zoom (layout.references.lyricLimit). A lyric ends
       lyricGap px clear of a note or a lyric plate of this clip on its row, which lie above it and would cut it.
       A shortened lyric carries the cut mark (data-cut, lyricCutMark px after its last character).
       Every lyric is measured as it is drawn */
    (function flowGhostLyrics() {
      var blockers = {}, byRow = {}, WIDE = /[\u1100-\u11FF\u3040-\u30FF\u3400-\u9FFF\uAC00-\uD7AF\uFF00-\uFFEF]/;
      function block(y, x0, x1) { (blockers[y] = blockers[y] || []).push([x0, x1]); }
      d.notes.forEach(function (n) { block((top - n.m) * rowH, X(n.s) + 1, X(n.s + n.d)); });
      plates.forEach(function (pl) { block(Math.floor(pl.y / rowH) * rowH, pl.x, pl.x + pl.w); });
      ghostLyrics.forEach(function (L) {
        /* L.w[c]: the width of the first c characters */
        var node = L.el.firstChild, ink = document.createRange(), end = 0, left = L.el.getBoundingClientRect().left;
        L.chars = Array.from(L.text);
        L.w = [0];
        L.chars.forEach(function (ch) {
          end += ch.length;
          ink.setStart(node, 0);
          ink.setEnd(node, end);
          L.w.push(ink.getBoundingClientRect().right - left);
        });
        (byRow[L.y] = byRow[L.y] || []).push(L);
      });
      /* the room a lyric takes when keep of its characters are shown: a shortened one with its cut mark */
      function span(L, keep) { return L.w[keep] + (keep < L.chars.length ? REF.lyricCutMark : 0); }
      Object.keys(byRow).forEach(function (gy) {
        var blocks = blockers[gy] || [], prev = null;
        /* how many whole characters fit from `at` on: up to the first thing of this clip that ends after it */
        function fit(L, at) {
          var until = W, keep = L.chars.length;
          blocks.forEach(function (b) { if (b[1] > at) until = Math.min(until, b[0]); });
          while (keep > 0 && at + span(L, keep) > until - REF.lyricGap) keep--;
          return keep;
        }
        /* where the lyric after prev may start when keep characters of prev are shown: full-width characters
           carry their own side bearings and join without a gap; a Latin letter or the cut mark needs one */
        function after(L, keep) {
          var joined = keep === prev.chars.length && WIDE.test(prev.chars[keep - 1]) && WIDE.test(L.chars[0]);
          return Math.ceil(prev.at + span(prev, keep) + (joined ? REF.lyricJoinGap : REF.lyricGap));
        }
        byRow[gy].sort(function (a, b) { return a.x - b.x; }).forEach(function (L) {
          var at = L.x, latest = L.x + REF.lyricMaxDrift * L.noteW;
          if (prev) {
            var keep = prev.keep;
            while (keep > 1 && Math.max(L.x, after(L, keep)) > latest) keep--;
            at = Math.max(L.x, after(L, keep));
            if (at > latest) { L.keep = 0; return; }
            prev.keep = keep;
          }
          L.at = at;
          L.keep = fit(L, at);
          if (L.keep) prev = L;
        });
        byRow[gy].forEach(function (L) {
          if (!L.keep) { L.el.remove(); L.el = null; return; }
          L.el.style.left = L.at + "px";
          if (L.at > L.x) L.el.setAttribute("data-drift", L.at - L.x);
          if (L.keep < L.chars.length) { L.el.textContent = L.chars.slice(0, L.keep).join(""); L.el.setAttribute("data-cut", L.chars.length - L.keep); }
          /* nothing light crosses a lyric: a ghost note gives up the edge the lyric runs over, one pixel of
             clearance included. The free pixel of the row before a note stays under the lyric and marks its start.
             ?edges=keep leaves the edges in place, to show what the rule prevents and that the checks see it */
          var lo = L.at - 1, hi = L.at + span(L, L.keep) + 1;
          if (params.get("edges") !== "keep") (ghostEdges[gy] || []).forEach(function (n) {
            if (n.left >= lo && n.left < hi) n.el.classList.add("no-left");
            if (n.right >= lo && n.right < hi) n.el.classList.add("no-right");
          });
        });
      });
    })();
    buildClips();

    /* rule 2. Where a point of a curve lies: 0 in the clear, 1 inside the gap round a plate, 2 hidden (under a
       plate or under the ground of a handle) */
    function zone(pt) { var p = xyOf(pt); return zoneAt(p[0], p[1]); }
    function zoneAt(x, y) {
      var z = 0, k, r;
      for (k = 0; k < grounds.length; k++) {
        r = grounds[k];
        if (x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h) return 2;
      }
      for (k = 0; k < plates.length; k++) {
        r = plates[k];
        if (x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h) return 2;
        if (x >= r.x - gap && x < r.x + r.w + gap && y >= r.y - gap && y < r.y + r.h + gap) z = 1;
      }
      return z;
    }
    /* the length of a run of points that shows, measured in half pixels along the line and counted up to the edge
       of whatever hides it at either end (the points are 2 px apart in x, which is far on a steep stretch) */
    function shown(pts, a, b) {
      var len = 0;
      for (var k = Math.max(0, a - 1); k < Math.min(pts.length - 1, b + 1); k++) {
        var p0 = xyOf(pts[k]), p1 = xyOf(pts[k + 1]), d = Math.hypot(p1[0] - p0[0], p1[1] - p0[1]), n = Math.max(1, Math.ceil(d * 2));
        for (var j = 0; j < n; j++) {
          var t = (j + 0.5) / n;
          if (zoneAt(p0[0] + (p1[0] - p0[0]) * t, p0[1] + (p1[1] - p0[1]) * t) === 0) len += d / n;
        }
      }
      return len;
    }
    /* A hand-drawn part ends at its last handle, and begins at its first, when less than layout.curveMinPiece of it
       would show beyond the handle before the computed curve takes over: those few pixels are drawn as part of the
       computed curve, which then runs from the handle on. Otherwise a sliver of the hand-drawn colour, or a gap,
       would be left between the handle and the joint */
    for (i = 0; i < segs.length; i++) {
      var sg = segs[i], nx = segs[i + 1], pv = segs[i - 1], k;
      if (!sg.cps.length) continue;
      if (nx && !nx.man && nx.pts[0] === sg.pts[sg.pts.length - 1]) {
        k = sg.cps[sg.cps.length - 1];
        while (k < sg.pts.length - 1 && zone(sg.pts[k + 1]) === 2) k++;
        if (k < sg.pts.length - 1 && shown(sg.pts, k + 1, sg.pts.length - 1) < minPiece) {
          nx.pts = sg.pts.slice(k).concat(nx.pts.slice(1));
          sg.pts = sg.pts.slice(0, k + 1);
        }
      }
      if (pv && !pv.man && sg.pts[0] === pv.pts[pv.pts.length - 1]) {
        k = sg.cps[0];
        while (k > 0 && zone(sg.pts[k - 1]) === 2) k--;
        if (k > 0 && shown(sg.pts, 0, k - 1) < minPiece) {
          pv.pts = pv.pts.concat(sg.pts.slice(1, k + 1));
          sg.pts = sg.pts.slice(k);
        }
      }
    }
    /* The pieces of one part of a curve, as ranges of its points: every run in the clear, with the points that
       lead under the plate or the handle at either end added, so that the halo of the piece runs on under them.
       out.first and out.last tell whether the first and the last point of the part are drawn */
    function pieces(pts) {
      var zs = pts.map(zone), out = [], a, b, k;
      out.first = out.last = false;
      /* a stretch that only grazes the gap round a plate and never goes under it does not end a piece */
      for (a = 0; a < zs.length; a = b) {
        for (b = a; b < zs.length && zs[b] !== 0; b++);
        if (b > a && zs.slice(a, b).indexOf(2) < 0) for (k = a; k < b; k++) zs[k] = 0;
        if (b === a) b++;
      }
      for (a = 0; a < zs.length; a = b + 1) {
        b = a;
        if (zs[a] !== 0) continue;
        while (b + 1 < zs.length && zs[b + 1] === 0) b++;
        var cut = a > 0 || b < zs.length - 1;
        if (cut && shown(pts, a, b) < minPiece) continue;
        if (a === 0) out.first = true;
        if (b === zs.length - 1) out.last = true;
        var from = a, to = b;
        while (from > 0 && zs[from - 1] === 1) from--;
        if (from > 0 && zs[from - 1] === 2) from--;
        while (to < zs.length - 1 && zs[to + 1] === 1) to++;
        if (to < zs.length - 1 && zs[to + 1] === 2) to++;
        if (to > from) out.push(pts.slice(from, to + 1));
      }
      return out;
    }
    /* each piece is drawn on its own dark halo, so that a curve that crosses or joins another one never touches it edge to edge */
    for (i = 0; i < segs.length; i++) {
      segs[i].drawn = pieces(segs[i].pts);
      segs[i].drawn.forEach(function (piece) {
        s.appendChild(svg("path", { d: "M" + piece.join("L"), "class": "pitch-halo" }));
        s.appendChild(clear(svg("path", { d: "M" + piece.join("L"), "class": segs[i].man ? "pitch-manual" : "pitch-auto" })));
      });
    }
    /* rule 3: where a computed and a hand-drawn part join, a small dark break keeps the two colours apart */
    for (i = 1; i < segs.length; i++) {
      if (segs[i].man === segs[i - 1].man || segs[i].pts[0] !== segs[i - 1].pts[segs[i - 1].pts.length - 1]) continue;
      if (!segs[i].drawn.first || !segs[i - 1].drawn.last) continue;
      var jxy = xyOf(segs[i].pts[0]);
      s.appendChild(svg("rect", { x: jxy[0] - 2, y: jxy[1] - 3, width: 4, height: 6, "class": "pitch-ground" }));
    }
    grid.appendChild(s);
    /* rule 4: the handles, in their own layer. A control point is a hollow square of 7 px with a 1 px outline on
       its dark ground */
    var handles = svg("svg", { "class": "pr-svg pr-svg--handles", width: W, height: H, viewBox: "0 0 " + W + " " + H });
    grounds.forEach(function (r) {
      handles.appendChild(svg("rect", { x: r.x, y: r.y, width: r.w, height: r.h, "class": "pitch-ground" }));
      handles.appendChild(svg("rect", { x: r.x + 2.5, y: r.y + 2.5, width: 6, height: 6, "class": "pitch-point" }));
    });
    grid.appendChild(handles);

    /* the hero plate: over the pale plate of the selected note the curve is drawn again in the ink of the plate,
       without a halo, so it reads as a line drawn on porcelain and not as a dark-edged mint line. The overlay lies
       inside the dark outline of the note */
    if (d.selected !== undefined && d.selected !== null && d.notes[d.selected]) {
      var hn = d.notes[d.selected];
      var ix = X(hn.s) + 2, iy = (top - hn.m) * rowH + 1, iw = X(hn.s + hn.d) - X(hn.s) - 3, ih = rowH - 3;
      var ink = el("div", "note-ink");
      ink.style.left = ix + "px";
      ink.style.top = iy + "px";
      ink.style.width = iw + "px";
      ink.style.height = ih + "px";
      /* the overlay shows the same curve through a window of its own size: the view box is its place on the grid.
         Its points are moved to pixel centres, so a level stretch is one full row of ink and not two grey rows */
      var is = svg("svg", { width: iw, height: ih, viewBox: ix + " " + iy + " " + iw + " " + ih });
      for (i = 0; i < segs.length; i++) {
        var snapped = segs[i].pts.map(function (pt) { var q = pt.split(" "); return q[0] + " " + (Math.floor(parseFloat(q[1])) + 0.5); });
        is.appendChild(svg("path", { d: "M" + snapped.join("L"), "class": "pitch-ink" }));
      }
      ink.appendChild(is);
      grid.appendChild(ink);
    }

    // parameter lanes
    var lanes = root.querySelectorAll(".pr-lane");
    for (i = 0; i < lanes.length; i++) {
      var lane = lanes[i];
      var LH = lane.clientHeight;
      var kind = lane.getAttribute("data-lane");
      var ls = svg("svg", { "class": "pr-svg", width: W, height: LH, viewBox: "0 0 " + W + " " + LH });
      var rnd = U.rng(11 + i * 7);
      var line = [], wob = 0;
      for (px = 0; px <= W; px += 3) {
        var bx = px / ppb, v = 0.5, on = null, j;
        for (j = 0; j < d.notes.length; j++) if (bx >= d.notes[j].s && bx < d.notes[j].s + d.notes[j].d) { on = d.notes[j]; break; }
        wob = wob * 0.8 + (rnd() - 0.5) * 0.06;
        if (kind === "bipolar") {
          /* data-phase gives a second bipolar lane a line of its own */
          var ph = parseFloat(lane.getAttribute("data-phase") || "0");
          v = 0.5 + 0.16 * Math.sin(bx * (0.55 + 0.11 * ph) + 0.6 + 2.2 * ph) + 0.1 * Math.sin(bx * (1.3 - 0.2 * ph) + ph) + wob * 0.6;
        } else if (on) {
          var rel = (bx - on.s) / on.d;
          var env = Math.min(1, rel / 0.12) * (rel > 0.8 ? 1 - (rel - 0.8) / 0.2 * 0.55 : 1);
          v = (0.42 + 0.3 * ((on.m - lo) / Math.max(1, hi - lo))) * env + 0.14 + wob;
        } else {
          v = 0.08;
        }
        v = Math.max(0.04, Math.min(0.94, v));
        line.push(px + " " + ((1 - v) * LH).toFixed(1));
      }
      var base = kind === "bipolar" ? LH / 2 : LH;
      ls.appendChild(svg("path", { d: "M0 " + base + "L" + line.join("L") + "L" + W + " " + base + "Z", "class": "lane-area" }));
      if (kind === "bipolar") ls.appendChild(svg("line", { x1: 0, x2: W, y1: LH / 2, y2: LH / 2, "class": "lane-zero" }));
      ls.appendChild(svg("path", { d: "M" + line.join("L"), "class": "lane-line" }));
      lane.insertBefore(ls, lane.firstChild);
      for (var g = 0; g <= beats; g += d.beatsPerBar) {
        var gl = el("div", "pr-line pr-line--beat");
        gl.style.left = Math.min(W - 1, X(g)) + "px";
        lane.insertBefore(gl, lane.firstChild);
      }
    }

    // playhead across ruler, notes, phonemes and lanes
    if (over && d.playhead !== undefined) {
      var hx = X(d.playhead);
      var head = el("div", "playhead");
      head.style.left = hx + "px";
      var flag = el("div", "playhead-flag");
      flag.style.left = hx + "px";
      over.appendChild(head);
      over.appendChild(flag);
    }
    U.rollRows = H / rowH;
    /* things that are placed against the roll (the popover of the References choice keeps clear of the playhead flag) */
    (U.afterRoll || []).forEach(function (fn) { fn(); });
    return { top: top, rows: rows, ppb: ppb };
  }

  /* ---- the References choice of a roll (layout.references) ----
     o.sample: the sample project; o.edited: the id of the track the roll edits; o.clip: the clip it shows;
     o.names: the string key of the name of each track;
     o.select, o.value, o.menu, o.list: the control in the tool bar, its value, the popover and its list of rows;
     o.onText, o.offText, o.noneText: string keys of the value ("{n}" is the number of tracks shown);
     o.emptyText: string key of the line the list shows when no other track has notes;
     o.extractedText: string key of the mark of an audio track whose notes were extracted.
     The state comes from the page address: ?refs=1 (on), ?refs=open (on, popover open), ?refs=open-off (off,
     popover open); ?uncheck=<track ids> leaves those tracks unchecked.
     Only tracks with note content are listed: vocal tracks, and audio tracks whose notes were extracted
     (track.notes in the sample). A row repeats the head of the track header: the identity band, the name, the
     bracket tag, then the voice of a vocal track, or the file of an audio track with the mark "notes extracted".
     With the switch off the rows keep their checks and stay in use; their bands fade.
     Returns the ghost list for U.pianoRoll: one entry for each clip of a track that is shown */
  U.references = function (o) {
    var S = o.sample, mode = params.get("refs"), open = mode === "open" || mode === "open-off", on = mode === "1" || mode === "open";
    var unchecked = (params.get("uncheck") || "").split(",");
    var ghosts = [], shown = 0, listed = 0;
    S.trackOrder.forEach(function (id) {
      var tr = S.tracks[id];
      if (id === o.edited || tr.reference === false || !(tr.kind === "vocal" || (tr.kind === "audio" && tr.notes))) return;
      listed++;
      var checked = unchecked.indexOf(id) < 0;
      var row = el("div", "menu-item menu-item--check tc-" + tr.color + (on ? "" : " is-off"));
      var check = el("span", "check" + (checked ? " is-on" : ""));
      var box = el("span", "check-box");
      box.appendChild(el("i", "ico ico-check"));
      check.appendChild(box);
      row.appendChild(check);
      row.appendChild(el("span", "menu-band"));
      row.appendChild(el("span", "", U.t(o.names[id])));
      row.appendChild(el("span", "tag tag--track", tr.tag));
      row.appendChild(el("span", "menu-item-sub", tr.kind === "audio" ? tr.file + NBSP + "·" + NBSP + U.t(o.extractedText) : tr.voice));
      o.list.appendChild(row);
      if (!on || !checked) return;
      shown++;
      /* the clips of that track that sound while this clip does; a clip with notes and no lyrics (notes extracted
         from audio) gives ghost notes without lyrics */
      Object.keys(S.clips).forEach(function (key) {
        var c = S.clips[key];
        if (c.track !== id || !c.notes || c.start >= o.clip.start + o.clip.beats || c.start + c.beats <= o.clip.start) return;
        ghosts.push({ cls: "tc-" + tr.color, notes: c.notes, lyricLang: c.lyricLang, offset: c.start - o.clip.start });
      });
    });
    if (!listed) o.list.appendChild(el("div", "menu-empty", U.t(o.emptyText)));
    o.value.textContent = !on ? U.t(o.offText) : (shown ? U.t(o.onText).replace("{n}", shown) : U.t(o.noneText));
    var toggle = o.menu.querySelector(".toggle");
    if (toggle) toggle.classList.toggle("is-on", on);
    if (open) {
      o.select.classList.add("is-open");
      var chev = o.select.querySelector(".ico-chevron-down");
      if (chev) chev.className = "ico ico-chevron-up";
      o.menu.hidden = false;
      /* a popover is a layer of its own: it hangs under its control, from the right edge of the control (as the
         candidate list of a stage slot does), on whole pixels, and stays inside the window. It never covers the
         playhead flag when it opens (layout.references.popover): when the flag would lie under it, it slides
         sideways along its control, by the shorter way, until it is flagClear px clear of the flag */
      var place = function () {
        var r = o.select.getBoundingClientRect(), w = o.menu.offsetWidth, h = o.menu.offsetHeight;
        var vw = forcedW || window.innerWidth, clear = THEME.layout.references.flagClear;
        var left = Math.max(0, Math.round(r.right) - w), top = Math.round(r.bottom + 3);
        var flag = document.querySelector(".pr-overlay .playhead-flag");
        if (flag) {
          var f = flag.getBoundingClientRect();
          if (f.top < top + h && f.bottom > top && f.right + clear > left && f.left - clear < left + w) {
            var toLeft = Math.floor(f.left - clear) - w, toRight = Math.ceil(f.right + clear);
            /* the popover stays under its control: at least a third of the control is above it */
            var okLeft = toLeft >= 0 && toLeft + w >= r.left + r.width / 3, okRight = toRight + w <= vw && toRight <= r.right - r.width / 3;
            if (okLeft && (!okRight || left - toLeft <= toRight - left)) left = toLeft;
            else if (okRight) left = toRight;
          }
        }
        o.menu.style.left = left + "px";
        o.menu.style.top = top + "px";
      };
      place();
      (U.afterRoll = U.afterRoll || []).push(place);
      window.addEventListener("resize", place);
    }
    return ghosts;
  };

  /* ---- hardware and its usage (scale.usage, motion.usage, layout.hardware) ----
     A device of the sample has load and ownLoad in percent and mem, ownMem and total in gigabytes; "own" is what
     UtaiEditor itself uses. A reading is high when it leaves the user short: memory from
     scale.usage.memory.highFrom percent of its total, load when other programs take scale.usage.load.otherFrom
     percent of the device or more. The load UtaiEditor itself causes never makes a reading high. Its bar then
     takes the two ambers and a warning icon stands before the name of the device; in a display the number takes the
     amber too. Numbers stand in a field as wide as their widest value, and the fills of a bar are whole pixels, so
     nothing shifts or blurs when a value changes. These pages are still: one sample reading is drawn, and the
     rules for when a reading and its warning may change (dead band, dwell) are data in motion.usage */
  var NBSP = "\u00A0", GB = "GB";
  function gb(v) { return v.toFixed(1) + NBSP + GB; }
  function readings(dev) {
    var marks = THEME.scale.usage, other = dev.load - dev.ownLoad;
    return {
      load: { all: dev.load / 100, own: dev.ownLoad / 100, high: other >= marks.load.otherFrom, text: dev.load + "%", widest: "100%",
        ownText: dev.ownLoad + "%", otherText: other + "%", freeText: (100 - dev.load) + "%",
        /* for a display: the number and its widest value; the percent sign stays attached, so there is no unit */
        num: dev.load + "%", numWidest: "100%", tightNum: dev.load + "%", tightNumWidest: "100%", unit: "",
        ownNum: dev.ownLoad + "%", otherNum: other + "%", freeNum: (100 - dev.load) + "%", partWidestNum: "100%" },
      mem: { all: dev.mem / dev.total, own: dev.ownMem / dev.total, high: dev.mem / dev.total * 100 >= marks.memory.highFrom,
        text: dev.mem.toFixed(1) + NBSP + "/" + NBSP + dev.total + NBSP + "GB", widest: dev.total.toFixed(1) + NBSP + "/" + NBSP + dev.total + NBSP + "GB",
        tight: dev.mem.toFixed(1) + "/" + dev.total + NBSP + "GB", tightWidest: dev.total.toFixed(1) + "/" + dev.total + NBSP + "GB",
        ownText: gb(dev.ownMem), otherText: gb(dev.mem - dev.ownMem), freeText: gb(dev.total - dev.mem), partWidest: gb(dev.total),
        /* for a display: the number without its unit, which stands apart from it */
        num: dev.mem.toFixed(1) + NBSP + "/" + NBSP + dev.total, numWidest: dev.total.toFixed(1) + NBSP + "/" + NBSP + dev.total,
        tightNum: dev.mem.toFixed(1) + "/" + dev.total, tightNumWidest: dev.total.toFixed(1) + "/" + dev.total, unit: GB,
        ownNum: dev.ownMem.toFixed(1), otherNum: (dev.mem - dev.ownMem).toFixed(1), freeNum: (dev.total - dev.mem).toFixed(1), partWidestNum: dev.total.toFixed(1) }
    };
  }
  var usageBars = [];
  function usageBar(reading) {
    var bar = el("span", "usage-bar" + (reading.high ? " is-high" : ""));
    usageBars.push([bar, reading]);
    return bar;
  }
  function usageTwin(r) {
    var twin = el("span", "usage-twin");
    twin.appendChild(usageBar(r.load));
    twin.appendChild(usageBar(r.mem));
    return twin;
  }
  /* a number in a field as wide as its widest value; the host must already be in the page */
  function usageNum(host, cls, text, widest) {
    var n = el("span", "usage-num" + (cls ? " " + cls : ""), widest);
    host.appendChild(n);
    n.style.minWidth = Math.ceil(n.getBoundingClientRect().width) + "px";
    n.textContent = text;
    return n;
  }
  /* a usage number of a display (the hardware panel): a reading in the display face, in a field as wide as its
     widest value, with its unit, when it has one, apart from it in the interface face (.usage-unit). The host
     must already be in the page. Returns the element that holds the number and its unit */
  function usageReading(host, cls, text, widest, unit) {
    var box = el("span", "usage-val"), n = el("span", "usage-num live" + (cls ? " " + cls : ""));
    host.appendChild(box);
    box.appendChild(n);
    U.reading(n, widest);
    n.style.minWidth = Math.ceil(n.getBoundingClientRect().width) + "px";
    U.reading(n, text);
    if (unit) box.appendChild(el("span", "usage-unit", unit));
    return box;
  }
  /* a line of text with numbers in it: "{o}" and the like are replaced by fixed fields, so the words beside a
     number stand still. The numbers are readings of the display and are set in the display face; the words stay
     in the interface face. parts: { o: [number, widest, unit], ... } */
  function fillLine(host, template, parts) {
    template.split(/(\{[a-z]\})/).forEach(function (piece) {
      var m = /^\{([a-z])\}$/.exec(piece);
      if (m && parts[m[1]]) usageReading(host, "hw-num", parts[m[1]][0], parts[m[1]][1], parts[m[1]][2]);
      else if (piece.trim()) host.appendChild(el("span", "", piece.trim()));
    });
  }
  function fitUsage() {
    usageBars.forEach(function (pair) {
      var w = pair[0].clientWidth, all = Math.round(w * pair[1].all), own = Math.min(all, Math.round(w * pair[1].own));
      pair[0].style.setProperty("--all", all + "px");
      /* the light part ends in its 1 px dark line, which is counted in its length */
      pair[0].style.setProperty("--own", Math.max(0, own - 1) + "px");
      pair[0].classList.toggle("no-own", own < 1);
    });
  }
  /* what a tooltip says about a device, as lines of text (the mockups carry it in the title attribute; the kit
     tooltip that shows it as a table is drawn by U.hardwareTip). keys: string keys */
  function tipLines(dev, r, hw, keys) {
    var lines = [dev.name + (dev.lanes.some(function (l) { return l.name === hw.lane; }) ? NBSP + "·" + NBSP + hw.lane : "")];
    [[keys.load, r.load], [dev.kind === "gpu" ? keys.vramLong : keys.ram, r.mem]].forEach(function (row) {
      lines.push(U.t(keys.tipLine).replace("{c}", U.t(row[0])).replace("{a}", row[1].text).replace("{o}", row[1].ownText).replace("{x}", row[1].otherText).replace("{f}", row[1].freeText));
    });
    causes(dev, r, keys).forEach(function (c) { lines.push(c); });
    return lines;
  }
  function causes(dev, r, keys) {
    var out = [];
    if (r.load.high) out.push(U.t(keys.causeLoad).replace("{d}", dev.name));
    if (r.mem.high) out.push(U.t(dev.kind === "gpu" ? keys.causeVram : keys.causeRam));
    return out;
  }
  /* The hardware of this computer, in a display, one block a device (layout.hardware): its name (with a warning
     icon while a reading of it is high), a row for load and a row for memory (caption, bar, value), under each a
     muted line with the part of UtaiEditor and what the others use or what is free, then the lanes that run on the
     device, each with a lamp and its state in words. Every usage number of the panel is a live reading and is
     set in the display face (.live): load and memory of a device in its strong cut and jade ink, the parts under
     them (UtaiEditor, the others, what is free) in its regular cut and muted. Units stand apart in the interface
     face, muted; names, lanes and the words of the muted lines stay in the interface face.
     keys: string keys; laneTips: the string key of the tooltip of each lane.
     In the compact layout of a low window (data-compact on the root) a device takes one line instead: its name,
     its twin bar and its two numbers, with the part of UtaiEditor in the same two columns under them; the captions,
     the part of the others and what is free are tooltips; the lanes stay */
  U.hardwarePanel = function (host, hw, keys, laneTips) {
    var compact = document.documentElement.hasAttribute("data-compact");
    host.classList.toggle("usage-panel--compact", compact);
    hw.devices.forEach(function (dev, index) {
      var r = readings(dev), memKey = dev.kind === "gpu" ? keys.vram : keys.ram, high = r.load.high || r.mem.high;
      var tip = tipLines(dev, r, hw, keys).join("\n");
      if (index) host.appendChild(el("i", "hw-rule"));
      var name = el("div", "hw-dev");
      if (high) name.appendChild(el("i", "ico ico-warn"));
      name.appendChild(el("span", "display-value", dev.name));
      name.setAttribute("title", tip);
      host.appendChild(name);
      if (compact) {
        host.appendChild(usageTwin(r));
        usageReading(host, "display-value" + (r.load.high ? " is-high" : ""), r.load.tightNum, r.load.tightNumWidest, r.load.unit).setAttribute("title", U.t(keys.load));
        usageReading(host, "display-value" + (r.mem.high ? " is-high" : ""), r.mem.tightNum, r.mem.tightNumWidest, r.mem.unit).setAttribute("title", U.t(memKey));
        var own = el("span", "hw-own");
        own.appendChild(el("i", "usage-key"));
        own.appendChild(el("span", "", "UtaiEditor"));
        own.setAttribute("title", tip);
        host.appendChild(own);
        usageReading(host, "hw-num", r.load.ownNum, r.load.partWidestNum, r.load.unit);
        usageReading(host, "hw-num", r.mem.ownNum, r.mem.partWidestNum, r.mem.unit);
      } else {
        [[keys.load, r.load, true], [memKey, r.mem, false]].forEach(function (rowOf) {
          var reading = rowOf[1];
          host.appendChild(el("span", "display-label", U.t(rowOf[0])));
          host.appendChild(usageBar(reading));
          usageReading(host, "display-value" + (reading.high ? " is-high" : ""), reading.num, reading.numWidest, reading.unit);
          var sub = el("div", "hw-sub"), part = el("span", "hw-part"), rest = el("span", "hw-part");
          var wide = reading.partWidestNum;
          host.appendChild(sub);
          sub.appendChild(part);
          part.appendChild(el("i", "usage-key"));
          fillLine(part, U.t(keys.subOwn), { o: [reading.ownNum, wide, reading.unit] });
          sub.appendChild(rest);
          if (rowOf[2]) {
            /* load: the part of the other programs, with the key of the darker fill */
            rest.appendChild(el("i", "usage-key usage-key--other"));
            fillLine(rest, U.t(keys.subOther), { x: [reading.otherNum, wide, reading.unit] });
            rest.setAttribute("title", U.t(keys.other));
          } else {
            /* memory: what is free, the number that says whether another model fits */
            fillLine(rest, U.t(keys.subFree), { f: [reading.freeNum, wide, reading.unit] });
          }
        });
      }
      dev.lanes.forEach(function (lane) {
        var row = el("div", "hw-lane"), nameOf = el("span", "display-value", lane.name), state = el("span", "state");
        nameOf.setAttribute("title", U.t(laneTips[lane.name]));
        state.appendChild(el("span", "dot" + (lane.ready ? " dot--on" : "")));
        state.appendChild(el("span", "", U.t(lane.ready ? keys.ready : keys.noRuntime)));
        if (!lane.ready) state.setAttribute("title", U.t(keys.noRuntimeTip));
        row.appendChild(nameOf);
        row.appendChild(state);
        host.appendChild(row);
      });
    });
    fitUsage();
    window.addEventListener("resize", fitUsage);
  };
  /* The hardware of a status bar (layout.hardware.statusBar): one item a device, placed before the element
     `before`. A device shows a warning icon while a reading of it is high, its name, the lane in use as a tag when
     that lane runs on it, its twin bar (load above memory) and the two numbers: load right-aligned, memory
     left-aligned, each in a field as wide as its widest value. The tooltip gives the readings in full.
     Returns the items */
  U.hardwareStatus = function (before, hw, keys) {
    var bar = before.parentElement, items = [];
    hw.devices.forEach(function (dev) {
      var r = readings(dev), box = el("div", "sb-item sb-dev"), mine = dev.lanes.some(function (l) { return l.name === hw.lane; });
      bar.insertBefore(box, before);
      if (r.load.high || r.mem.high) box.appendChild(el("i", "ico ico-warn"));
      box.appendChild(el("span", "", dev.name));
      if (mine) box.appendChild(el("span", "tag tag--signal", hw.lane));
      else box.setAttribute("data-sb-yield", "2");
      box.appendChild(usageTwin(r));
      usageNum(box, "", r.load.text, r.load.widest);
      usageNum(box, "usage-num--left", r.mem.tight, r.mem.tightWidest);
      box.setAttribute("title", tipLines(dev, r, hw, keys).concat([U.t(keys.ownNote), U.t(keys.open)]).join("\n"));
      items.push({ box: box, dev: dev, r: r });
    });
    fitUsage();
    window.addEventListener("resize", fitUsage);
    U.fitStatusBar();
    window.addEventListener("resize", U.fitStatusBar);
    return items;
  };
  /* layout.hardware.yield: when a status bar is too narrow for its items, they give way in this order, each as a
     whole and never cut: first the hint of a detached panel (data-sb-yield="1"), then the devices other than the
     one the lane in use runs on (data-sb-yield="2") */
  U.fitStatusBar = function () {
    var bar = document.querySelector(".statusbar");
    if (!bar) return;
    var givers = Array.prototype.slice.call(bar.querySelectorAll("[data-sb-yield]"));
    givers.forEach(function (g) { g.hidden = false; });
    givers.sort(function (a, b) { return a.getAttribute("data-sb-yield") - b.getAttribute("data-sb-yield"); });
    U.sbYielded = 0;
    for (var i = 0; i < givers.length && bar.scrollWidth > bar.clientWidth; i++) { givers[i].hidden = true; U.sbYielded++; }
  };
  /* The tooltip of a hardware item, drawn with the kit tooltip as a small table (?tip=hw shows it for the first
     device): the device and its lane, then for load and for memory what is in use, the part of UtaiEditor, the part
     of other programs and what is free; the cause of a warning when a reading is high; and what "UtaiEditor"
     includes. It stands above its item and stays inside the window */
  U.hardwareTip = function (item, hw, keys) {
    var dev = item.dev, r = item.r, tip = el("div", "tooltip tooltip--table");
    tip.setAttribute("data-popover", "");
    var head = el("div", "tip-head");
    head.appendChild(el("span", "", dev.name));
    if (dev.lanes.some(function (l) { return l.name === hw.lane; })) head.appendChild(el("span", "tag tag--signal", hw.lane));
    tip.appendChild(head);
    tip.appendChild(el("span", "", ""));
    tip.appendChild(el("span", "tip-num", U.t(keys.load)));
    tip.appendChild(el("span", "tip-num", U.t(dev.kind === "gpu" ? keys.vramLong : keys.ram)));
    [[keys.inuse, r.load.text, r.mem.text, " tip-strong"], ["UtaiEditor", r.load.ownText, r.mem.ownText, ""], [keys.other, r.load.otherText, r.mem.otherText, ""], [keys.free, r.load.freeText, r.mem.freeText, " tip-strong"]].forEach(function (row) {
      tip.appendChild(el("span", row[3].trim(), row[0] === "UtaiEditor" ? row[0] : U.t(row[0])));
      tip.appendChild(el("span", "tip-num" + row[3], row[1]));
      tip.appendChild(el("span", "tip-num" + row[3], row[2]));
    });
    var why = causes(dev, r, keys);
    if (why.length) tip.appendChild(el("i", "tip-rule"));
    why.forEach(function (text) {
      var line = el("div", "tip-line");
      line.appendChild(el("i", "ico ico-warn"));
      line.appendChild(el("span", "", text));
      tip.appendChild(line);
    });
    tip.appendChild(el("i", "tip-rule"));
    tip.appendChild(el("div", "tip-line", U.t(keys.ownNote)));
    document.body.appendChild(tip);
    var place = function () {
      var b = item.box.getBoundingClientRect(), vw = forcedW || window.innerWidth;
      tip.style.left = Math.max(4, Math.min(Math.round(b.left), vw - tip.offsetWidth - 7)) + "px";
      tip.style.top = Math.round(b.top - tip.offsetHeight - 4) + "px";
    };
    place();
    window.addEventListener("resize", place);
  };

  /* ---- layout checks (?lint=1) ---- */
  function parseColor(text) {
    var m = /rgba?\(([^)]+)\)/.exec(text);
    if (m) {
      var p = m[1].split(/[ ,\/]+/).filter(Boolean).map(parseFloat);
      return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 };
    }
    m = /color\(srgb ([^)]+)\)/.exec(text);
    if (m) {
      var q = m[1].split(/[ \/]+/).filter(Boolean).map(parseFloat);
      return { r: q[0] * 255, g: q[1] * 255, b: q[2] * 255, a: q.length > 3 ? q[3] : 1 };
    }
    return null;
  }
  function lum(c) {
    function lin(v) { v /= 255; return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }
    return 0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b);
  }
  function over(fg, bg) {
    return { r: fg.r * fg.a + bg.r * (1 - fg.a), g: fg.g * fg.a + bg.g * (1 - fg.a), b: fg.b * fg.a + bg.b * (1 - fg.a), a: 1 };
  }
  function flatLayer(image) {
    var open = "linear-gradient(";
    if (image.indexOf(open) !== 0 || image.charAt(image.length - 1) !== ")") return null;
    var inner = image.slice(open.length, -1), half = (inner.length - 2) / 2;
    if (half !== Math.floor(half) || inner.slice(half, half + 2) !== ", " || inner.slice(0, half) !== inner.slice(half + 2)) return null;
    return parseColor(inner.slice(0, half));
  }
  function backdrop(node) {
    var stack = [];
    for (var a = node; a; a = a.parentElement) {
      var cs = getComputedStyle(a);
      if (cs.backgroundImage && cs.backgroundImage !== "none" && !a.hasAttribute("data-lint-flat")) {
        /* a gradient between two equal colours is a flat layer over the background colour (the lifted body of a selected clip) */
        var layer = flatLayer(cs.backgroundImage);
        if (!layer) return null;
        if (layer.a > 0) { stack.push(layer); if (layer.a >= 1) break; }
      }
      var c = parseColor(cs.backgroundColor);
      if (c && c.a > 0) { stack.push(c); if (c.a >= 1) break; }
    }
    if (!stack.length || stack[stack.length - 1].a < 1) return null;
    var res = stack[stack.length - 1];
    for (var i = stack.length - 2; i >= 0; i--) res = over(stack[i], res);
    return res;
  }
  function describe(node) {
    var parts = [];
    for (var a = node; a && a !== document.body && parts.length < 4; a = a.parentElement) {
      var cls = (a.getAttribute("class") || "").split(/\s+/).filter(Boolean).slice(0, 2).join(".");
      parts.unshift(a.tagName.toLowerCase() + (cls ? "." + cls : ""));
    }
    return parts.join(" > ");
  }

  /* Japanese line starts. A wrapped Japanese line must not begin with a particle
     (the break would split a word from its particle) or with closing punctuation.
     Heuristic: the listed kana are also the first letters of ordinary words, so a
     short list of such words is let through, and a line that follows a sentence or
     clause end is always accepted. */
  var JA_PARTICLE = /^(から|まで|は|が|を|に|で|と|も|の|へ|や)/;
  var JA_WORD_OK = /^(でき|です|でし|とき|ところ|とても|もの|もし|もう|もっと|はい|はじ|のち|やす|やり|にぎ)/;
  var JA_NO_START = /^[、。，．・：；！？）」』】〕〉》ー々ゝゞぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮ]/;
  var JA_CLAUSE_END = /[、。！？：）」』\s]$/;
  function lineStarts(node) {
    var text = node.nodeValue, res = [], lastTop = null, r = document.createRange();
    for (var i = 0; i < text.length; i++) {
      if (/\s/.test(text[i])) continue;
      r.setStart(node, i); r.setEnd(node, i + 1);
      var rc = r.getClientRects()[0];
      if (!rc || !rc.width) continue;
      var top = Math.round(rc.top);
      if (lastTop !== null && Math.abs(top - lastTop) > 3) res.push(i);
      lastTop = top;
    }
    return res;
  }

  var GHOST_NEED = 3.0;   /* the lyric of a ghost note against its body; every other text needs 4.5 */
  U.lint = function () {
    var out = [], boxes = [], unmeasured = 0;
    var vw = forcedW || window.innerWidth, vh = forcedH || window.innerHeight;
    var CJK = /[぀-ヿ㐀-鿿＀-￯]/;
    function add(kind, node, extra) { out.push({ kind: kind, where: describe(node), text: (extra || "").slice(0, 60) }); }

    /* a face that should come from a font file and did not: the page would show its fallback */
    U.facesMissing().forEach(function (f) { out.push({ kind: "font-not-loaded", where: f, text: "" }); });
    U.missing.forEach(function (k) { out.push({ kind: "i18n-missing", where: k, text: "" }); });
    U.spaces.forEach(function (k) { out.push({ kind: "cjk-ascii-space", where: k, text: "" }); });

    /* the generated zone stops and this script must place a level identically */
    if (THEME) {
      var rs = getComputedStyle(document.documentElement);
      [["--scale-meter-mid", THEME.scale.meter.midFrom], ["--scale-meter-over", THEME.scale.meter.overFrom]].forEach(function (pair) {
        var css = parseFloat(rs.getPropertyValue(pair[0]));
        if (!(Math.abs(css - U.pos("level", pair[1])) < 0.01)) out.push({ kind: "scale-mismatch", where: pair[0], text: css + " vs " + U.pos("level", pair[1]) });
      });
      if (U.rollRows !== undefined && document.querySelector(".dock") && U.rollRows < THEME.layout.minRollRows) {
        out.push({ kind: "roll-too-low", where: ".dock .pr-grid", text: U.rollRows.toFixed(1) + " rows, need " + THEME.layout.minRollRows });
      }
    }

    var banned = document.querySelectorAll("select,input,textarea,button,progress,meter,details,datalist,option");
    for (var b = 0; b < banned.length; b++) add("native-control", banned[b], banned[b].tagName);

    var all = document.body.querySelectorAll("*");
    for (var i = 0; i < all.length; i++) {
      var e = all[i];
      if (e instanceof SVGElement) continue;
      var cs = getComputedStyle(e);
      if (cs.display === "none") continue;
      var rad = [cs.borderTopLeftRadius, cs.borderTopRightRadius, cs.borderBottomLeftRadius, cs.borderBottomRightRadius];
      for (var q = 0; q < 4; q++) if (parseFloat(rad[q]) > 2) { add("radius", e, rad[q]); break; }
      if (e.hasAttribute("data-scroll") || e.hasAttribute("data-popover-host")) continue;
      if (e.clientWidth > 0 && e.scrollWidth - e.clientWidth > 1) add("overflow-x", e, e.scrollWidth + ">" + e.clientWidth);
      if (e.clientHeight > 0 && e.scrollHeight - e.clientHeight > 3) add("overflow-y", e, e.scrollHeight + ">" + e.clientHeight);
      if (e.closest('[data-scroll="list"]')) continue;
      var br = e.getBoundingClientRect();
      if (br.width > 0 && br.height > 0 && (br.right > vw + 0.5 || br.bottom > vh + 0.5 || br.left < -0.5 || br.top < -0.5)) add("outside-window", e, Math.round(br.right) + "x" + Math.round(br.bottom));
    }

    var items = [];
    var walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      var n = walker.currentNode;
      var text = n.nodeValue.replace(/\s+/g, " ").trim();
      if (!text) continue;
      var host = n.parentElement;
      if (!host || host.closest("script,style,[data-lint-skip]")) continue;
      if (host instanceof SVGElement) continue;
      var hs = getComputedStyle(host);
      if (hs.display === "none" || hs.visibility === "hidden") continue;
      var range = document.createRange();
      range.selectNodeContents(n);
      var rects = Array.prototype.filter.call(range.getClientRects(), function (r) { return r.width > 0 && r.height > 0; });
      if (!rects.length) continue;
      var tops = {};
      rects.forEach(function (r) { tops[Math.round(r.top)] = 1; });
      var box = range.getBoundingClientRect();
      var size = parseFloat(hs.fontSize);
      var slack = Math.max(0, (rects[0].height - size) / 2);
      items.push({ host: host, node: n, text: text, box: box, rects: rects, lines: Object.keys(tops).length, size: size, slack: slack, cs: hs });
    }

    /* rows scrolled out of a scrolling list are not on screen: they are skipped */
    items.forEach(function (it) {
      var sc = it.host.closest('[data-scroll="list"]');
      if (!sc) return;
      var sr = sc.getBoundingClientRect();
      if (it.box.top >= sr.bottom - 0.75 || it.box.bottom <= sr.top + 0.75) it.hidden = true;
    });

    items.forEach(function (it) {
      if (it.hidden) return;
      if (it.size < 11) add("font-too-small", it.host, it.size + "px " + it.text);
      if (CJK.test(it.text) && it.size < 13) add("cjk-too-small", it.host, it.size + "px " + it.text);
      if (it.lines > 1 && !it.host.closest("[data-wrap]")) add("wrapped", it.host, it.lines + " lines: " + it.text);
      if (it.lines > 1 && lang === "ja" && CJK.test(it.text)) {
        lineStarts(it.node).forEach(function (idx) {
          var raw = it.node.nodeValue, head = raw.slice(idx), before = raw.slice(0, idx);
          if (JA_NO_START.test(head)) add("ja-line-start", it.host, "line starts with '" + head.slice(0, 6) + "'");
          else if (JA_PARTICLE.test(head) && !JA_WORD_OK.test(head) && !JA_CLAUSE_END.test(before)) add("ja-line-start", it.host, "line starts with a particle: '" + before.slice(-6) + " | " + head.slice(0, 6) + "'");
        });
      }
      if (it.box.right > vw + 0.5 || it.box.bottom - it.slack > vh + 0.5 || it.box.left < -0.5) add("text-outside-window", it.host, it.text);
      for (var a = it.host; a && a !== document.documentElement; a = a.parentElement) {
        var acs = getComputedStyle(a);
        var clips = acs.overflowX !== "visible" || acs.overflowY !== "visible" || acs.clipPath !== "none";
        if (!clips) continue;
        var ar = a.getBoundingClientRect();
        if (it.box.left < ar.left - 0.75 || it.box.right > ar.right + 0.75 || it.box.top + it.slack < ar.top - 0.75 || it.box.bottom - it.slack > ar.bottom + 0.75) {
          add("clipped", it.host, it.text + " | by " + describe(a));
          break;
        }
      }
      if (!it.host.closest(".is-disabled,[data-lint-contrast-exempt]")) {
        var fg = parseColor(it.cs.color), bg = backdrop(it.host);
        /* The one exception to 4.5:1. The lyric of a ghost note is reference content, not a control or a label:
           it needs GHOST_NEED (3:1) against the body of its ghost note. The exception is tied to that one element
           (a .ghost-lyric in the grid of a roll that names the ghost note it belongs to); every other text keeps
           4.5:1. The box carries the tier, so the pixel pass applies the same floor to the same texts and to no
           others */
        var ghostBody = it.host.classList.contains("ghost-lyric") && it.host.parentElement.classList.contains("pr-grid") && it.host.hasAttribute("data-ghost-of")
          ? it.host.parentElement.querySelector('.note--ghost[data-ghost="' + it.host.getAttribute("data-ghost-of") + '"]') : null;
        var ghost = !!ghostBody;
        var need = ghost ? GHOST_NEED : 4.5;
        if (ghost) {
          /* the lyric is measured against the body of its note, the lighter of the two grounds it can stand on
             (a lyric that runs past a short note stands on the row there, which is darker) */
          bg = backdrop(ghostBody);
          /* a ghost lyric starts in its note and may run past its end, but nothing of this clip may lie over it:
             it ends before the next note and the next lyric plate of the clip on its row (the lyric of another
             ghost note is a text, and the overlap check below holds it) */
          var gb = ghostBody.getBoundingClientRect();
          if (it.box.left < gb.left - 0.5) add("ghost-lyric-start", it.host, it.text);
          Array.prototype.forEach.call(it.host.parentElement.querySelectorAll(".note:not(.note--ghost), .note-lyric"), function (cover) {
            var or = cover.getBoundingClientRect();
            if (Math.min(it.box.right, or.right) - Math.max(it.box.left, or.left) > 0.5 && Math.min(it.box.bottom - it.slack, or.bottom) - Math.max(it.box.top + it.slack, or.top) > 0.5) add("ghost-lyric-covered", it.host, it.text);
          });
          /* nothing light crosses a ghost lyric (layout.references.lyricEdges): no ghost note on its row shows its
             left or its right edge inside the lyric or one pixel beside it. An edge that was given up is transparent */
          Array.prototype.forEach.call(it.host.parentElement.querySelectorAll(".note--ghost"), function (other) {
            var or = other.getBoundingClientRect(), os = getComputedStyle(other);
            if (Math.abs(or.top - gb.top) > 0.5) return;
            [[or.left, os.borderLeftColor], [or.right - 1, os.borderRightColor]].forEach(function (edge) {
              var c = parseColor(edge[1]);
              if (c && c.a > 0 && edge[0] >= it.box.left - 1 && edge[0] < it.box.right + 1) add("ghost-lyric-crossed", it.host, it.text + " | an edge at x " + Math.round(edge[0]));
            });
          });
          /* a lyric starts in its note or directly after the lyric before it, at most lyricMaxDrift of the note late */
          var drift = parseFloat(it.host.getAttribute("data-drift") || "0");
          if (drift > THEME.layout.references.lyricMaxDrift * gb.width + 0.5) add("ghost-lyric-drift", it.host, it.text + " | " + drift + " px late");
        }
        /* everything the pixel pass needs: where the text is and what colour it was asked to be */
        var alpha = 1;
        for (var o = it.host; o && o !== document.documentElement; o = o.parentElement) alpha *= parseFloat(getComputedStyle(o).opacity);
        /* a text under an open popover, or cut by its edge, is not on screen: the pixel pass skips it.
           The centre and the four corners of its first line box are tried */
        var r0 = it.rects[0], own = it.host.closest("[data-popover]"), covered = false;
        [[0.5, 0.5], [0.1, 0.2], [0.9, 0.2], [0.1, 0.8], [0.9, 0.8]].forEach(function (at) {
          var topEl = document.elementFromPoint(r0.left + r0.width * at[0], r0.top + r0.height * at[1]);
          if (topEl && topEl.closest("[data-popover]") !== own) covered = true;
        });
        if (fg) boxes.push({ t: it.text.slice(0, 40), w: describe(it.host), fg: [Math.round(fg.r), Math.round(fg.g), Math.round(fg.b), +(fg.a * alpha).toFixed(3)], px: it.size, wt: parseInt(it.cs.fontWeight, 10) || 400, dom: !!bg, cov: covered, tier: ghost ? "ghost-lyric" : "text", face: faceOf(it.cs),
          r: it.rects.map(function (r) { return [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height)]; }) });
        if (fg && bg) {
          if (fg.a < 1) fg = over(fg, bg);
          var l1 = lum(fg), l2 = lum(bg);
          var ratio = (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
          if (ratio < need) add("contrast", it.host, ratio.toFixed(2) + " (needs " + need + ") " + it.text);
        } else {
          unmeasured++;
        }
      }
    });

    /* a row of tags or chips that wraps must not leave a single one on its last line */
    var hosts = new Set();
    Array.prototype.forEach.call(document.querySelectorAll(".tag, .chip"), function (c) { hosts.add(c.parentElement); });
    hosts.forEach(function (h) {
      var kids = Array.prototype.filter.call(h.children, function (c) { return (c.classList.contains("tag") || c.classList.contains("chip")) && c.getBoundingClientRect().width > 0; });
      if (kids.length < 3) return;
      var lines = {};
      kids.forEach(function (c) { var t = Math.round(c.getBoundingClientRect().top); lines[t] = (lines[t] || 0) + 1; });
      var tops = Object.keys(lines).map(Number).sort(function (a, b) { return a - b; });
      if (tops.length > 1 && lines[tops[tops.length - 1]] === 1) add("orphan-chip", h, kids.length + " in " + tops.length + " lines, 1 alone on the last line");
    });

    for (var x = 0; x < items.length; x++) {
      for (var y = x + 1; y < items.length; y++) {
        var A = items[x], B = items[y];
        if (A.hidden || B.hidden) continue;
        if (A.host === B.host || A.host.contains(B.host) || B.host.contains(A.host)) continue;
        // an open popover is allowed to cover what is under it
        if (A.host.closest("[data-popover]") !== B.host.closest("[data-popover]")) continue;
        var ox = Math.min(A.box.right, B.box.right) - Math.max(A.box.left, B.box.left);
        var oy = Math.min(A.box.bottom - A.slack, B.box.bottom - B.slack) - Math.max(A.box.top + A.slack, B.box.top + B.slack);
        if (ox > 1.5 && oy > 1.5) add("overlap", A.host, A.text + " <> " + B.text);
      }
    }

    /* how much of the status bar is free: the width of its spacer. A status bar that has no room left would push
       its last item out of the window at the next longer text (the overflow check above reports that) */
    var spacer = document.querySelector(".statusbar .sb-spacer");
    var pre = document.createElement("pre");
    pre.id = "lint-out";
    pre.hidden = true;
    pre.textContent = JSON.stringify({ lang: lang, htmlLang: document.documentElement.lang, width: vw, height: vh, texts: items.length,
      statusSpare: spacer ? Math.floor(spacer.getBoundingClientRect().width) : null, statusYielded: U.sbYielded || 0,
      compact: document.documentElement.hasAttribute("data-compact"), rollRows: U.rollRows === undefined ? null : +U.rollRows.toFixed(2),
      domUnmeasured: unmeasured, issues: out, boxes: boxes });
    document.body.appendChild(pre);
  };

  U.finish = function () {
    U.fitStatusBar();
    if (params.get("lint") === "1") U.lint();
  };

  window.UTAI = U;
})();
