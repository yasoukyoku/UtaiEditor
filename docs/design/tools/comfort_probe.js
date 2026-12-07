/* Geometry and text probe for comfort_lint.py. comfort_probe.py appends this script to a copy
   of each mockup page and reads the JSON it leaves in <pre id="comfort-probe">.
   It only reads the page: where the panes are, which text styles are used, small marks,
   meters, the selection, and anything that glows or animates. The selectors are class
   names shared by the earlier and the revised pages, so both can be measured.
   A page that loads a face from a font file builds itself once the file is there (UTAI.start in mock.js); the
   probe then waits in the same queue and runs after the page script. A page without it is read at once. */
(function () {
  "use strict";
  var probe = function () {
  /* the page is laid out at the screenshot size (see mock.js, lint mode), whatever the real viewport is */
  var rootBox = document.documentElement.getBoundingClientRect();
  var VW = Math.round(rootBox.width), VH = Math.round(rootBox.height);
  function rgba(text) {
    var m = /rgba?\(([^)]+)\)/.exec(text || "");
    if (m) { var p = m[1].split(/[ ,\/]+/).filter(Boolean).map(parseFloat); return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1]; }
    m = /color\(srgb ([^)]+)\)/.exec(text || "");
    if (m) { var q = m[1].split(/[ \/]+/).filter(Boolean).map(parseFloat); return [q[0] * 255, q[1] * 255, q[2] * 255, q.length > 3 ? q[3] : 1]; }
    return null;
  }
  function rect(e) { var r = e.getBoundingClientRect(); return [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height)]; }
  function visible(e) { var r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; }
  function all(sel) { return Array.prototype.slice.call(document.querySelectorAll(sel)).filter(visible); }
  function backdrop(node) {
    var stack = [];
    for (var a = node; a; a = a.parentElement) {
      var cs = getComputedStyle(a);
      if (cs.backgroundImage && cs.backgroundImage !== "none") return null;
      var c = rgba(cs.backgroundColor);
      if (c && c[3] > 0) { stack.push(c); if (c[3] >= 1) break; }
    }
    if (!stack.length || stack[stack.length - 1][3] < 1) return null;
    var res = stack[stack.length - 1].slice(0, 3);
    for (var i = stack.length - 2; i >= 0; i--) { var f = stack[i]; res = [f[0] * f[3] + res[0] * (1 - f[3]), f[1] * f[3] + res[1] * (1 - f[3]), f[2] * f[3] + res[2] * (1 - f[3])]; }
    return res.map(Math.round);
  }

  /* panes: [selector, name, kind, family]; kind is frame (bezel bars), chrome (tool bars, rulers, headers) or work
     (work areas, compared with their neighbours). family is the ground family the pane belongs to, which sets its
     chroma cap: frame (bars, the empty mixer area), chrome (tool bars, rulers, the master strip), desk (track
     headers, inspector, side bar, component list, mixer track and bus strips, stage strip) or canvas (track view,
     piano roll, lanes, component detail). Jade-grey and slate furniture share the desk and chrome caps */
  var PANES = [
    [".titlebar", "title-bar", "frame", "frame"], [".statusbar", "status-bar", "frame", "frame"], [".tabs", "tab-strip", "frame", "frame"],
    [".toolbar", "tool-bar", "chrome", "chrome"], [".tv-ruler", "ruler", "chrome", "chrome"], [".pr-ruler", "ruler", "chrome", "chrome"],
    [".tv-heads", "track-headers", "work", "desk"], [".tv-lanes", "track-view", "work", "canvas"], [".pr-grid", "roll", "work", "canvas"],
    [".pr-ph", "lanes", "work", "canvas"], [".pr-lanes", "lanes", "work", "canvas"],
    [".insp-body", "inspector", "work", "desk"], [".stages", "stage-strip", "work", "desk"],
    [".rail", "side-bar", "work", "desk"], [".list-body", "component-list", "work", "desk"], [".detail", "component-detail", "work", "canvas"],
    [".strip:not(.strip--bus):not(.strip--master)", "mixer-strip", "work", "desk"], [".strip--bus", "bus-strip", "work", "desk"], [".strip--master", "master-strip", "work", "chrome"],
    [".strips-rest", "rest", "work", "frame"]
  ];
  var panes = [];
  PANES.forEach(function (p) { all(p[0]).forEach(function (e) { panes.push({ name: p[1], kind: p[2], family: p[3], r: rect(e), bg: backdrop(e) }); }); });

  /* resting empty areas: the empty mixer area, the end of the list, below the last track, an empty bus lane */
  var rests = [];
  all(".strips-rest").forEach(function (e) { rests.push({ name: "mixer gap", r: rect(e) }); });
  all(".list-rest").forEach(function (e) { rests.push({ name: "list end", r: rect(e) }); });
  all(".tv-rest").forEach(function (e) { rests.push({ name: "below the last track", r: rect(e) }); });
  all(".tl").forEach(function (e) { if (!e.querySelector(".clip")) rests.push({ name: "bus lane", r: rect(e) }); });

  /* areas with their own rules, and things left out of the pattern search: the notes of the edited track, clips
     (waveforms), icons, value controls (sliders, faders) and badges (a tag is text with its frame).
     Ghost notes, the notes of other tracks shown for reference, are NOT left out: a dense, regular reference is a
     repetitive pattern under the notes being edited, so the lint measures it (ghost-run-*) */
  var keys = all(".pr-keys").map(rect);
  /* the keys alone: the rectangle the key elements span inside their column (the label gutter is left out) */
  var keyAreas = all(".pr-keys").map(function (col) {
    var k = col.querySelector(".pr-key"), c = rect(col);
    if (!k) return null;
    var r = rect(k);
    return [r[0], c[1], r[2], c[3]];
  });
  var meters = all(".meter").map(function (e) { var r = rect(e); return { r: r, vertical: r[3] >= r[2] }; });
  var progress = all(".progress").map(rect);
  var masks = [];
  [".note:not(.note--ghost)", ".note-lyric", ".clip", ".pr-keys", ".meter", ".progress", ".brand-mark", ".ico", ".playhead-flag", ".slider", ".fader", ".tag"].forEach(function (s) { all(s).forEach(function (e) { masks.push(rect(e)); }); });
  /* every ghost note with its track colour class; the lint finds the runs among them and measures each as a pattern.
     The same class of notes with an unmasked edited note above them is cut by that note: the lint reads pixels */
  var ghosts = all(".note--ghost").map(function (e) {
    return { r: rect(e), track: (/(?:^|\s)(tc-[a-z]+)/.exec(e.getAttribute("class") || "") || [])[1] || "", lyric: e.hasAttribute("data-ghost") && !!document.querySelector('.ghost-lyric[data-ghost-of="' + e.getAttribute("data-ghost") + '"]') };
  });
  /* icons, each with the colours it is drawn in: an icon is a mask filled with one colour (its background colour);
     the brand mark is a small drawing, so the fills and strokes of its shapes are listed. The lint leaves the pixels
     of these colours, and their antialiased blends with the ground, out of the contact count (CT-09), and nothing
     else inside the rectangle */
  function opaque(text) { var c = rgba(text); return c && c[3] > 0 ? c.slice(0, 3).map(Math.round) : null; }
  var icons = [];
  all(".ico, .brand-mark").forEach(function (e) {
    var seen = {}, colours = [];
    function take(c) { if (c && !seen[c.join(",")]) { seen[c.join(",")] = 1; colours.push(c); } }
    var cs = getComputedStyle(e);
    take(opaque(cs.backgroundColor));
    Array.prototype.forEach.call(e.querySelectorAll("*"), function (shape) {
      if (!(shape instanceof SVGGeometryElement)) return;
      var ss = getComputedStyle(shape);
      take(opaque(ss.fill));
      take(opaque(ss.stroke));
    });
    if (!colours.length) take(opaque(cs.color));
    if (colours.length) icons.push({ r: rect(e), c: colours });
  });
  var selected = all(".note.is-selected, .clip.is-selected").map(rect);
  var lanesBox = all(".tv-lanes").map(rect);
  var rollOpen = all(".pr-grid").length > 0;

  /* text: every visible text node with its style, its line boxes and the colour behind it */
  var texts = [], rowId = 0, rowMap = new Map();
  var CJK = /[぀-ヿ㐀-鿿＀-￯]/;
  var walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    var n = walker.currentNode, raw = n.nodeValue.replace(/\s+/g, " ").trim();
    if (!raw) continue;
    var host = n.parentElement;
    if (!host || host.closest("script,style,pre") || host instanceof SVGElement) continue;
    var cs = getComputedStyle(host);
    if (cs.display === "none" || cs.visibility === "hidden") continue;
    var range = document.createRange();
    range.selectNodeContents(n);
    var rs = Array.prototype.filter.call(range.getClientRects(), function (r) { return r.width > 0 && r.height > 0; });
    if (!rs.length) continue;
    /* skip text that is scrolled out of a clipping ancestor or lies outside the window */
    var box = range.getBoundingClientRect(), out = false;
    if (box.top >= VH || box.left >= VW || box.bottom <= 0) out = true;
    for (var a = host; a && a !== document.documentElement && !out; a = a.parentElement) {
      var acs = getComputedStyle(a);
      if (acs.overflowX === "visible" && acs.overflowY === "visible") continue;
      var ar = a.getBoundingClientRect();
      if (box.top >= ar.bottom - 1 || box.bottom <= ar.top + 1 || box.left >= ar.right - 1 || box.right <= ar.left + 1) out = true;
    }
    if (out) continue;
    /* a text under an open popover, or cut by its edge, is not on screen: the centre and the four corners of its first line box are tried */
    var first = rs[0], own = host.closest("[data-popover]"), hidden = false;
    [[0.5, 0.5], [0.1, 0.2], [0.9, 0.2], [0.1, 0.8], [0.9, 0.8]].forEach(function (at) {
      var topEl = document.elementFromPoint(first.left + first.width * at[0], first.top + first.height * at[1]);
      if (topEl && topEl.closest("[data-popover]") !== own) hidden = true;
    });
    if (hidden) continue;
    var alpha = 1;
    for (var o = host; o && o !== document.documentElement; o = o.parentElement) alpha *= parseFloat(getComputedStyle(o).opacity);
    var row = host.closest(".th, .crow, .row");
    var rid = null;
    if (row) { if (!rowMap.has(row)) rowMap.set(row, { id: rowId++, kind: row.classList.contains("th") ? "track header" : (row.classList.contains("crow") ? "component row" : "form row") }); rid = rowMap.get(row).id; }
    var fam = cs.fontFamily.split(",")[0].replace(/["']/g, "").trim();
    var ls = cs.letterSpacing;
    var ghostBody = host.classList.contains("ghost-lyric") && host.hasAttribute("data-ghost-of") && host.parentElement.classList.contains("pr-grid")
      ? host.parentElement.querySelector('.note--ghost[data-ghost="' + host.getAttribute("data-ghost-of") + '"]') : null;
    texts.push({
      t: raw.slice(0, 40), n: raw.replace(/\s/g, "").length, cjk: CJK.test(raw),
      size: parseFloat(cs.fontSize), weight: parseInt(cs.fontWeight, 10) || 400, family: fam,
      spaced: !(ls === "normal" || parseFloat(ls) === 0), fg: rgba(cs.color), alpha: +alpha.toFixed(3), bg: backdrop(host),
      disabled: !!host.closest(".is-disabled"), row: rid,
      /* the lyric of a ghost note (reference content): the lint holds it to its own contrast range (CT-06), one
         for the lit stage of a detached roll and one for the docked tray. A ghost lyric lies in the grid of a roll
         and names the ghost note it belongs to. body is the rectangle of that note: the lyric starts in it and may
         run past its end onto the row. clash says that something lies across the lyric, which the design forbids:
         the lyric of another ghost note, or a note or a lyric plate of the edited track */
      ghost: ghostBody ? (host.closest(".pr--stage") ? "stage" : "tray") : false,
      body: ghostBody ? rect(ghostBody) : null,
      clash: !!ghostBody && (function () {
        var hit = false;
        Array.prototype.forEach.call(host.parentElement.querySelectorAll(".note:not(.note--ghost), .note-lyric, .ghost-lyric"), function (other) {
          if (other === host) return;
          var q = other.classList.contains("ghost-lyric") ? (function () { var g = document.createRange(); g.selectNodeContents(other); return g.getBoundingClientRect(); })() : other.getBoundingClientRect();
          if (Math.min(box.right, q.right) - Math.max(box.left, q.left) > 0.5 && Math.min(first.bottom, q.bottom) - Math.max(first.top, q.top) > 2.5) hit = true;
        });
        return hit;
      })(),
      r: rs.map(function (r) { return [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height)]; })
    });
  }
  var rows = [];
  rowMap.forEach(function (v) { rows.push(v); });

  /* small marks (at most 10 x 10 px with a painted background), glow and animation */
  var marks = [], glow = [], anim = [];
  function blurred(text) {
    /* every part of a box-shadow or text-shadow that has a blur radius: [colour, blur] */
    var out = [];
    if (!text || text === "none") return out;
    text.split(/,(?![^(]*\))/).forEach(function (part) {
      var nums = part.replace(/rgba?\([^)]*\)|color\([^)]*\)|#[0-9a-f]+|inset/gi, " ").trim().split(/\s+/).map(parseFloat).filter(function (v) { return !isNaN(v); });
      if (nums.length >= 3 && nums[2] > 0) out.push([rgba(part), nums[2]]);
    });
    return out;
  }
  var els = document.body.querySelectorAll("*");
  for (var i = 0; i < els.length; i++) {
    var e = els[i];
    if (e.closest("script,style,pre")) continue;
    [null, "::before", "::after"].forEach(function (pe) {
      var s = getComputedStyle(e, pe);
      if (pe && (s.content === "none" || s.content === "normal")) return;
      if (s.display === "none" || s.visibility === "hidden") return;
      var w, h, r = e.getBoundingClientRect();
      if (pe) { w = parseFloat(s.width); h = parseFloat(s.height); } else { w = r.width; h = r.height; }
      if (!(w > 0 && h > 0)) return;
      if (!pe && r.width === 0) return;
      var cls = (e.getAttribute("class") || "") + (pe || "");
      var bg = rgba(s.backgroundColor);
      if (bg && bg[3] > 0.5 && w <= 10.5 && h <= 10.5 && w >= 2 && h >= 2 && !(e instanceof SVGElement)) marks.push({ c: cls.slice(0, 50), bg: bg.slice(0, 3).map(Math.round), w: Math.round(w), h: Math.round(h), at: [Math.round(r.left), Math.round(r.top)] });
      blurred(s.boxShadow).concat(blurred(s.textShadow)).forEach(function (g) { glow.push({ c: cls.slice(0, 60), color: g[0], blur: g[1] }); });
      if (/blur\(|drop-shadow\(/.test(s.filter || "")) glow.push({ c: cls.slice(0, 60), color: null, blur: -1 });
      if (s.animationName && s.animationName !== "none") anim.push(cls.slice(0, 60));
    });
  }

  var pre = document.createElement("pre");
  pre.id = "comfort-probe";
  pre.hidden = true;
  pre.textContent = JSON.stringify({ width: VW, height: VH,
    lang: document.documentElement.lang, panes: panes, rests: rests, keys: keys, keyAreas: keyAreas, meters: meters, progress: progress, masks: masks, ghosts: ghosts, icons: icons, selected: selected,
    lanesBox: lanesBox, rollOpen: rollOpen, texts: texts, rows: rows, marks: marks, glow: glow, anim: anim });
  document.body.appendChild(pre);
  };
  if (window.UTAI && typeof window.UTAI.start === "function") window.UTAI.start(probe);
  else probe();
})();
