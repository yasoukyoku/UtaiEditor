/* GENERATED FILE. Do not edit. Source: tokens.json. Generator: tools/build_kit.py */
window.UTAI_THEME = {
 "theme": "hisui-nuri-dark",
 "version": "0.12.0",
 "scale": {
  "level": {
   "unit": "dB",
   "stops": [
    [
     6,
     100
    ],
    [
     0,
     82
    ],
    [
     -6,
     66
    ],
    [
     -12,
     50
    ],
    [
     -24,
     30
    ],
    [
     -48,
     10
    ],
    [
     -72,
     0
    ]
   ],
   "labels": [
    6,
    0,
    -6,
    -12,
    -24,
    -48
   ]
  },
  "meter": {
   "unit": "dBFS",
   "midFrom": -6,
   "overFrom": 0
  },
  "loudness": {
   "unit": "LUFS",
   "stops": [
    [
     -6,
     100
    ],
    [
     -54,
     0
    ]
   ],
   "labels": [
    -6,
    -14,
    -23,
    -36,
    -48
   ]
  },
  "usage": {
   "unit": "%",
   "memory": {
    "what": "memory in use (video memory of a GPU, main memory of the CPU) as a share of its total, whoever uses it: a full memory is what makes a model fail to load",
    "highFrom": 90,
    "clearBelow": 85
   },
   "load": {
    "what": "the load other programs put on a device, in percent of the device. The load UtaiEditor itself causes never counts: a device that is busy rendering is doing its job",
    "otherFrom": 50,
    "otherClearBelow": 40
   }
  }
 },
 "layout": {
  "dockShare": 0.5,
  "dockShareCompact": 0.54,
  "compactBelowHeight": 860,
  "minRollRows": 12,
  "subdivisionMinSpacing": 48,
  "phraseBreakBeats": 0.2,
  "spotTailBeats": 1,
  "curvePlateGap": 2,
  "curveMinPiece": 6,
  "curveRules": {
   "plate": "the coloured stroke of a pitch curve stops layout.curvePlateGap before every lyric plate, on whole pixels; its dark halo runs on under the plate, so the stroke ends in a dark cap and never touches the rim of the plate",
   "piece": "a curve is drawn in pieces between the things that hide it or end it (a lyric plate, the ground of a handle, the end of the curve); a piece shorter than layout.curveMinPiece that ends at a plate or at a handle is not drawn, and neither is its halo",
   "joint": "the dark break between a computed and a hand-drawn part is drawn only between two pieces that are drawn; a hand-drawn part ends at its last handle, and begins at its first, when less than layout.curveMinPiece of it would show beyond the handle",
   "handles": "the control points of a hand-drawn part lie above the lyric plates",
   "lyricClear": "a control point never covers a lyric. The point stands where it was set and the lyric moves: when the ground of a handle would reach a lyric plate or the gap of layout.curvePlateGap round it, the plate slides to the right along its note, on whole pixels, until it is clear; when the note has no room right of the handle, the plate stands in the row above the note, flush with its left edge, or in the row below when a handle takes the row above. The plate is placed in one frame; while a point is dragged it moves aside once, when the handle first reaches it, and returns to its place only on drop"
  },
  "transport": {
   "what": "the cells of a transport readout are fields of fixed width, so that nothing after the display moves when a number changes. A field is measured in cells of cellWidth em of its reading, the cell of the monospace the readouts were approved in (1200 of 2048 units): the fields are as wide as the approved cells were, so the display and everything after it stand where they were approved. A value is set flush left in its field, under its caption",
   "cellWidth": 0.5859375,
   "cells": {
    "position": 8,
    "time": 9,
    "tempo": 6,
    "meter": 3
   },
   "room": "in the display face the fields hold: position, bars up to 999 with a beat of one digit, or up to 99 with a beat of two (119.3 of 121.9 px at 26 px); time, up to 999:59.999 (77.5 of 79.1 px); tempo, up to 999.99, with its unit directly after the number (47.4 of 52.7 px); meter, one digit over one digit, as approved (23.6 of 26.4 px). The cell of the tempo is its field and its unit; a cell is never narrower than its caption. A value that outgrows its field widens the cell by whole figures; the fields for longer songs and for meters with two digits are a decision for the product"
  },
  "references": {
   "what": "notes of other tracks drawn in the roll for reference (ghost notes), with their lyrics",
   "eligible": "tracks with note content: every vocal track but the edited one, and an audio track once its notes have been extracted; a track without note content is not listed",
   "choice": "one switch for all references and one check for each eligible track; the choice is kept for each editor (the docked roll and each detached roll) in the project. A track that becomes eligible (a new vocal track, an audio track whose notes were just extracted) starts unchecked: nothing appears in a roll without the user asking for it. With the switch on and no track checked the control reads that none is shown; with no eligible track the list says so",
   "toggle": "the switch for all references is also a command of the View menu and has a keyboard shortcut (shown beside the switch), so comparing against the references is one key press",
   "order": "below the notes of the edited track and below its lyric plates, its pitch curve and its handles; above the rows, the follow spot and the grid lines",
   "yields": "a ghost note never takes the hero plate, the follow spot or the pitch curve: it is not selected, edited or lit from this editor; where a note of the edited track lies over it, the edited note covers it, lyric included; the pitch curve of the edited track crosses it on its halo and is not cut for a ghost lyric",
   "pointer": "a ghost note takes no pointer input: a click, a drag or a double-click on it goes to the edited track and to the roll, as if the ghost note were not there. A tooltip may name the track of a ghost note; nothing is learned from it alone, because the References choice lists the tracks with their colours",
   "body": "the ghost step of the identity colour of its own track at mix.ghostBody over the row it lies on, with a 1 px edge in the line step at mix.ghostEdge. A ghost note is one flat colour: where ghost notes of two tracks overlap, the note of the track higher in the track list covers the other, and nothing adds up",
   "lyric": "in the muted text colour at the body size, never on a plate; at least 3:1 against the ghost body (reference content, not a control or a label), and on the body below the contrast of a lyric of the edited track. The lyrics lie above all ghost bodies. A ghost note without a lyric (notes extracted from audio) is its body alone",
   "lyricFlow": "a lyric that does not fit its note is not hidden: it runs past the end of the note onto the row, as the lyric of an edited note does. The lyrics of a row are set from left to right, as running text. A lyric starts where the text of its note starts, or directly after the lyric before it when that one reaches further; it may start late by at most lyricMaxDrift of the length of its note, so it always starts in the first half of its own note, and the delay is taken up by the next longer note or rest. Two lyrics that touch stand lyricJoinGap px apart when both are written in full-width characters (kana, hanzi, hangul: their boxes carry their own side bearings) and lyricGap px apart otherwise",
   "lyricCut": "a lyric is shortened only before the next lyric on its row, to whole characters and never below one (a decision of the project lead). The next lyric is the lyric of the next ghost note, when that one could otherwise not start within lyricMaxDrift, or a note of the edited track with its lyric plate, which lie above the ghost lyric and would cut it (it ends lyricGap px clear of them). A shortened lyric carries the cut mark, a small, quiet triangle in the ink of the lyric, 3 by 5 px, one pixel after its last character (lyricCutMark px of room in all): a sign and not a character, so it is no ellipsis, and a shortened lyric does not read as another syllable. No character is ever cut in two",
   "lyricLimit": "when not even one character of a lyric fits, the lyric is not drawn at that zoom, and zooming in shows it (a decision of the project lead). That is the case where the notes of a reference start closer together than one character is wide for longer than the drift takes up: a lyric that can not start in the first half of its note, even with the lyric before it shortened to one character, is left out. Nothing else shows it at that zoom; the way to read it is to zoom in. A ghost note that is covered where it starts, by a note of the edited track or by a ghost note of a track higher in the track list, is covered with its lyric (layout.references.yields). No rule here claims that every lyric is on screen at every zoom",
   "lyricEdges": "nothing light crosses a ghost lyric: where a lyric runs past the end of its note, that note gives up the edge at its end, and a ghost note the lyric runs onto gives up its left edge. The free pixel of the row before a note stays and marks its start under the lyric; it is darker than the body, so the lyric stands on it at more than its floor",
   "lyricGap": 2,
   "lyricJoinGap": 0,
   "lyricMaxDrift": 0.5,
   "lyricCutMark": 4,
   "runMinNotes": 5,
   "runMaxSpan": 64,
   "run": "runMinNotes or more ghost notes of one track on one row, each at most runMaxSpan px long and at most runMaxSpan px from the next at the current zoom, are a run. The rests inside a run are filled with a bridge tone between the top and the bottom edge of the notes, so that a dense, regular reference is one quiet band and not a stripe of blocks across the roll. The run stays inside the limits of a large pattern (CT-01) at every spacing, the marks of runStart included",
   "runStart": "where the notes of a run start runStartMinSpacing px apart or more, every start is marked: the bridge ends runStartGap px before the next note, so that the row shows there as one dark pixel, and that note keeps its left edge, the 1 px line in the line step at mix.ghostEdge. The dark pixel and the light edge side by side mark the onset and nearly cancel in the first harmonic of the run. A note gives up the edge at its end only. Three cases, by the distance between the starts of two neighbouring notes at the current zoom: from runStepMinSpacing px, the start is marked and the rest before it is filled with mix.ghostBridgeMarked, so the end of the note before shows as a small step down; from runStartMinSpacing px to less than runStepMinSpacing px, the start is marked and the rest is filled with the body tone (mix.ghostBody), because the step and the marks together would be a stripe over the limit there; below runStartMinSpacing px (very dense notes at a low zoom) the marks are left out, by a decision of the project lead: marks that close would form a stripe pattern of their own (a pair every 8 px measures 0.14 against the limit of 0.12 for a large pattern), so the bridge runs through in the approved tone mix.ghostBridge and the note gives up its left edge. Such notes are a band with steps at that zoom; zooming in shows the marks",
   "runStartGap": 1,
   "runStartMinSpacing": 9,
   "runStepMinSpacing": 16,
   "popover": "hangs 3 px under its control from the right edge of the control and stays inside the window. It never covers the playhead flag when it opens: when the flag would lie under it, it slides sideways along its control, by the shorter way, until it is flagClear px clear of the flag. It is placed once, when it opens",
   "flagClear": 8
  },
  "hardware": {
   "devices": "one block a device, in the order GPU 0, GPU 1 and so on, then CPU. The short name (GPU 0, CPU) is what a status bar shows; the hardware panel adds the model name the system reports on a muted line of its own under the short name, wrapped and never cut. The mockups show no model name: the sample devices have none",
   "lanes": "each lane is listed under the device it runs on, with a lamp and its state in words: ready, or no runtime (its runtime is not installed; the list beside the panel has the row to install it)",
   "memory": "video memory for a GPU with memory of its own; a GPU that shares the main memory shows the caption for shared memory and the share of main memory it may use; main memory for the CPU",
   "load": "the busiest engine of a GPU (compute, 3D, video decode and so on) is its load, and the tooltip names the engine; for the CPU the mean over all cores",
   "own": "what UtaiEditor uses is the application together with all its worker processes: render workers, backend servers and the plugin sandbox. Where the system gives no per-process share of GPU load, the bar shows one fill and the breakdown shows memory alone",
   "free": "the hardware panel and the tooltip of a status-bar item say what is free in numbers; a status bar shows what is in use",
   "statusBar": "a status bar shows the device the lane in use runs on, with the lane as a tag beside its name, and the CPU; a computer with more devices shows the others in the hardware panel only. A click on a device opens the hardware panel",
   "yield": "when a status bar is too narrow for its items, they give way in this order, each as a whole and never cut: first the hint of a detached panel, then the devices other than the one the lane in use runs on"
  },
  "uiScale": {
   "steps": [
    1,
    1.125,
    1.25,
    1.5
   ],
   "default": "the scale of the operating system; one step larger when the display has more than 37 CSS pixels per degree at the usual viewing distance (setting, not measured)",
   "appliesTo": [
    "font.size",
    "size",
    "space",
    "shape.cut"
   ],
   "rounding": "scaled lengths are rounded to whole device pixels; hairlines stay 1 device pixel"
  }
 },
 "size": {
  "trackRow": 54,
  "trackRowCompact": 46,
  "noteRow": 18,
  "lane": 60,
  "laneCompact": 36
 },
 "fonts": [
  {
   "family": "Oxanium",
   "weight": 400
  },
  {
   "family": "Oxanium",
   "weight": 600
  }
 ]
};
