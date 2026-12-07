"""Measure the colour pairs the kit uses.

Three measurements, all computed from tokens.json:

1. WCAG 2.x contrast ratio of a foreground on its background (legibility).
   Needs 4.5 for body text and readouts, 3.0 for non-text marks. Waveforms on
   clip bodies are held inside 3.0 to 3.3 (comfort target CT-06). One text has
   a floor of its own: the lyric of a ghost note (reference content) is held
   inside 3.0 to 4.2 against the body of its ghost note on the lit stage of a
   detached roll, and inside 3.0 to 5.2 on the docked tray, whose rows are
   darker. A ghost lyric that does not fit its note runs past it onto the
   row; there it is ordinary muted text on a darker ground and is measured
   as such, against 4.5.
2. APCA lightness contrast Lc of the same pair (comfort target CT-06): text
   stays at a magnitude of 90 or less (85 or less for large or bold text), and
   primary text at 75 or more on every surface it is used on.
3. CIEDE2000 colour difference between two colours that can meet in one view
   (distinguishability). An identity colour (track, parameter lane) must stay
   at least DISTINCT away from every accent line and from every other identity
   colour. Neighbouring colours that have different jobs are reported without a
   threshold; the document says how each is told apart.

Usage: python contrast.py              prints both tables and writes contrast.json
       python contrast.py --md         prints the Markdown of both tables
       python contrast.py --write-doc  also replaces the tables between the
                                       contrast and distinct markers in design-direction.md
Exit code 1 when a pair is outside its limits or a colour self-test fails.

A colour is a token path, optionally "path@0.45" or "path@mix.name" (drawn at
that opacity) and optionally layered: "top over bottom" composites the top
colour on the bottom one.
"""
import json
import os
import sys

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from tokenlib import ROOT, apca, colour_self_test, composite, contrast, delta_e, delta_e_self_test, get, load_tokens, parse_hex  # noqa: E402

AA = 4.5        # body text, readouts
UI = 3.0        # large or non-text UI marks (WCAG 1.4.11)
DISTINCT = 12.0  # smallest CIEDE2000 difference between colours that carry different meanings as lines
WAVE_MAX = 3.3        # waveforms and note thumbnails on a clip body stay at or under this ratio
GHOST = 3.0           # the lyric of a ghost note on its body: reference content, the one text under AA
GHOST_MAX = 4.2       # on the lit stage it stays clearly under the ratio of a lyric of the edited track (5.26 to 5.29)
GHOST_MAX_TRAY = 5.2  # on the docked tray, whose rows are darker, it stays under that ratio
APCA_MAX = 90.0       # text under 24 px: APCA magnitude at most this
APCA_MAX_LARGE = 85.0  # text of 24 px and up, or bold 16 px and up
APCA_PRIMARY_MIN = 75.0  # primary text on every surface it is used on

# (group, foreground token, background token, where it is used, required ratio, rule)
# rule: "" none; "text" APCA magnitude at most APCA_MAX; "primary" also at least APCA_PRIMARY_MIN;
#       "large" at most APCA_MAX_LARGE (24 px and up, or bold 16 px and up); "wave" ratio at most WAVE_MAX;
#       "ghost" ratio at most GHOST_MAX, "ghost-tray" at most GHOST_MAX_TRAY (and APCA as "text").
GROUNDS = [
    ("color.pane.well", "wells, fields and displays, the title bar, status bar and tab strip (the bezel)"),
    ("color.pane.rest", "the empty mixer area"),
    ("color.pane.trackView", "the track view and the component detail pane"),
    ("color.pane.lanes", "parameter lanes and the phoneme row"),
    ("color.pane.stage.lanes", "the lanes and the phoneme row of the stage, and notices"),
    ("color.pane.trackHeaders", "desk panes (track headers, component list, mixer track strips)"),
    ("color.pane.inspector", "slate desk panes (inspector, side bar of the component manager, bus strips, stage strip)"),
    ("color.pane.toolBar", "chrome (tool bars, rulers, panel headers)"),
    ("color.pane.masterStrip", "slate chrome (section headers of slate panes, the master strip, the ruler and lane heads of the stage)"),
    ("color.surface.overlay", "menus and popovers"),
    ("color.surface.control", "controls and hovered menu rows"),
    ("color.surface.controlSlate", "controls on slate furniture"),
]
STATES = [
    ("color.surface.hover", "hovered rows and buttons"),
    ("color.surface.pressed", "pressed buttons"),
    ("color.surface.selected", "selected rows"),
]
PAIRS = []
for _path, _where in GROUNDS + STATES:
    PAIRS.append(("Text", "color.text.primary", _path, "Body text on " + _where, AA, "primary"))
for _path, _where in GROUNDS + STATES:
    PAIRS.append(("Text", "color.text.secondary", _path, "Secondary text on " + _where, AA, "text"))
for _path, _where in GROUNDS:
    PAIRS.append(("Text", "color.text.muted", _path, "Captions and units on " + _where, AA, "text"))
PAIRS += [
    ("Text", "color.text.disabled", "color.pane.trackHeaders", "Disabled text on desk panes (exempt)", 0, ""),
    ("Text", "color.text.disabled", "color.surface.control", "Disabled control labels (exempt)", 0, ""),
    ("Text", "color.text.muted", "color.surface.selected", "Second lines and captions on a selected row", AA, "text"),
    ("Text", "color.control.primaryLabel", "color.control.primaryPlate", "Ink label on the primary button and on the Play button while playing", AA, "text"),
    ("Text", "color.control.primaryLabel", "color.control.primaryPressed", "Ink label on the pressed primary button", AA, "text"),
    ("Text", "color.control.onGlyph", "color.control.onPlate", "Glyph on a switched-on button; check mark", AA, "text"),
    ("Text", "color.display.value", "color.display.ground", "Position readout, the one large display number (26 px semibold)", AA, "large"),
    ("Text", "color.display.ink", "color.display.ground", "Live numbers in jade ink: transport readouts, mixer readouts", AA, "text"),
    ("Text", "color.status.error", "color.display.ground", "Over readout in the readout display of a strip", AA, "text"),
    ("Text", "color.brand.wordAccent", "color.pane.titleBar", "Second word of the wordmark", AA, "text"),

    ("Marks", "color.accent.signalSoft", "color.pane.trackHeaders", "Soft-signal marks on desk panes: selected-row bar, tag brackets", UI, ""),
    ("Marks", "color.control.primaryPlate", "color.pane.toolBar", "The primary button against a tool bar", UI, ""),
    ("Marks", "color.control.primaryPlate", "color.pane.componentDetail", "The primary button in the component detail pane", UI, ""),
    ("Marks", "color.control.primaryEdge", "color.control.primaryPlate", "Light top edge of the primary button on its plate (a rim of light, decorative; exempt)", 0, ""),
    ("Marks", "color.status.warning", "color.status.warningSurface", "Glyph and edge of a mute button that is on", UI, ""),
    ("Marks", "color.status.ok", "color.status.okSurface", "Glyph and edge of a solo button that is on", UI, ""),
    ("Marks", "color.selection.edge", "color.pane.trackView", "Pearl hairline of the selected clip on the track view", UI, ""),
    ("Marks", "color.selection.focusEdge", "color.pane.lit.trackView", "Keyboard focus edge of the selected clip in the focused track view", UI, ""),
    ("Marks", "color.selection.focusEdge", "color.accent.lineEdge", "Keyboard focus edge against the dark line outside it", UI, ""),
    ("Marks", "color.selection.focusMark", "color.pane.panelHeader", "Focus mark on the header or active tab of the focused pane", UI, ""),
    ("Marks", "color.selection.idleMark", "color.pane.panelHeader", "Line on the active tab of a pane without focus", UI, ""),
    ("Marks", "color.control.onEdge", "color.pane.toolBar", "Edge of a switched-on button on chrome", UI, ""),
    ("Marks", "color.control.onEdge", "color.pane.trackHeaders", "Edge of a switched-on check box or switch on desk panes", UI, ""),
    ("Marks", "color.border.focus", "color.pane.well", "Keyboard focus edge of a field", UI, ""),
    ("Marks", "color.border.focus", "color.pane.trackHeaders", "Keyboard focus edge on desk panes", UI, ""),
    ("Marks", "color.accent.now", "color.pane.lit.trackView", "Playhead on the track view", UI, ""),
    ("Marks", "color.accent.now", "color.pane.ruler", "Playhead flag on a ruler", UI, ""),
    ("Marks", "color.accent.now", "color.accent.lineEdge", "Playhead against its dark edge", UI, ""),
    ("Marks", "color.accent.range", "color.pane.ruler", "Loop range bar on the ruler", UI, ""),
    ("Marks", "color.accent.range", "color.pane.lit.trackView", "Loop range edges on the track view", UI, ""),
    ("Marks", "color.accent.range", "color.accent.lineEdge", "Loop range edge against its dark edge", UI, ""),
    ("Marks", "color.brand.bracket", "color.pane.titleBar", "Corner brackets of the wordmark", UI, ""),
    ("Marks", "color.inlay.frame", "color.pane.rest", "Jade frame of the master strip beside the empty area (decorative: the head plate names the master; exempt)", 0, ""),
    ("Marks", "color.inlay.frame", "color.pane.titleBar", "Jade line along the foot of a title bar", UI, ""),
    ("Marks", "color.accent.structureHigh", "color.pane.well", "Jade band on the lacquer head of the detail pane", UI, ""),
    ("Marks", "color.selection.plate", "color.surface.selected", "Porcelain tile on the selected row of a list", UI, ""),
    ("Marks", "color.selection.plateInk", "color.selection.plate", "Icon in ink on the porcelain tile", UI, ""),

    ("Status", "color.text.secondary", "color.status.okSurface", "Chip text: installed, ready", AA, "text"),
    ("Status", "color.text.secondary", "color.status.infoSurface", "Chip text: update available", AA, "text"),
    ("Status", "color.text.secondary", "color.status.warningSurface", "Chip text: not bundled, caution", AA, "text"),
    ("Status", "color.text.secondary", "color.status.errorSurface", "Chip text: error", AA, "text"),
    ("Status", "color.text.muted", "color.status.okSurface", "Chip text in a component row: installed, built in", AA, "text"),
    ("Status", "color.text.muted", "color.status.infoSurface", "Chip text in a component row: update available", AA, "text"),
    ("Status", "color.text.muted", "color.status.warningSurface", "Chip text in a component row: not bundled", AA, "text"),
    ("Status", "color.status.info", "color.pane.notice", "Icon and band of a notice: information", UI, ""),
    ("Status", "color.status.warning", "color.pane.notice", "Icon and band of a notice: caution", UI, ""),
    ("Status", "color.status.error", "color.pane.notice", "Icon and band of a notice: error", UI, ""),
    ("Status", "color.text.secondary", "color.status.neutralSurface", "Chip text: not installed", AA, "text"),
    ("Status", "color.status.ok", "color.status.okSurface", "Chip edge: installed, ready", UI, ""),
    ("Status", "color.status.info", "color.status.infoSurface", "Chip edge: update available", UI, ""),
    ("Status", "color.status.warning", "color.status.warningSurface", "Chip edge: caution", UI, ""),
    ("Status", "color.status.error", "color.status.errorSurface", "Chip edge: error", UI, ""),
    ("Status", "color.border.strong", "color.status.neutralSurface", "Chip edge: not installed (carries no status, exempt)", 0, ""),
    ("Status", "color.status.warning", "color.pane.componentDetail", "Caution mark in the component detail pane", UI, ""),
    ("Status", "color.status.warning", "color.pane.statusBar", "Caution mark on the status bar", UI, ""),
    ("Text", "color.usage.highInk", "color.display.ground", "Number of a reading that is high, in the hardware display", AA, "text"),
    ("Text", "color.text.primary", "color.surface.pressed", "Head line and key numbers of a tooltip", AA, "text"),
    ("Text", "color.text.secondary", "color.surface.pressed", "Running text of a tooltip", AA, "text"),
    ("Status", "color.status.info", "color.surface.control", "Update mark on a stage slot", UI, ""),

    ("Piano roll", "color.pianoRoll.keyLabel", "color.pianoRoll.keyGutter", "Octave label in the gutter left of the keys", AA, "text"),
    ("Piano roll", "color.pianoRoll.keyTick", "color.pianoRoll.keyGutter", "Octave tick beside the C label", UI, ""),
    ("Piano roll", "color.pianoRoll.keyNatural", "color.pianoRoll.keyGutter", "Natural keys against the label gutter", UI, ""),
    ("Piano roll", "color.pianoRoll.keyLabel", "color.pane.stage.keyGutter", "Octave label in the gutter of the stage", AA, "text"),
    ("Piano roll", "color.pianoRoll.keyTick", "color.pane.stage.keyGutter", "Octave tick in the gutter of the stage", UI, ""),
    ("Piano roll", "color.pianoRoll.keyNatural", "color.pane.stage.keyGutter", "Natural keys against the gutter of the stage", UI, ""),
    ("Piano roll", "color.pianoRoll.keyNatural", "color.pianoRoll.keySharp", "Natural key against sharp key (displayed Michelson held to 0.90 by the comfort lint, CT-04; no ratio required here)", 0, ""),
    ("Piano roll", "color.pianoRoll.keyNatural", "color.pianoRoll.keyShade", "Natural key against its shaded front face and the shadow of a sharp key (one ivory step, decorative; exempt)", 0, ""),
    ("Piano roll", "color.pianoRoll.phonemeText", "color.pane.lanes", "Phoneme hints", AA, "text"),
    ("Piano roll", "color.pianoRoll.phonemeText", "color.pane.stage.lanes", "Phoneme hints on the stage", AA, "text"),
    ("Piano roll", "color.pianoRoll.ghostText", "color.pane.spot over color.pane.stage.rollNatural", "Lyric of a ghost note where it runs past a short note, on the row: the stage under the follow spot (its lightest row)", AA, "text"),
    ("Piano roll", "color.pianoRoll.ghostText", "color.pane.stage.rollSharp", "Lyric of a ghost note where it runs past a short note, on the row: a sharp row of the stage (its darkest row)", AA, "text"),
    ("Piano roll", "color.pianoRoll.ghostText", "color.pane.spot over color.pane.lit.rollNatural", "Lyric of a ghost note where it runs past a short note, on the row: the docked tray under the follow spot (its lightest row)", AA, "text"),
    ("Piano roll", "color.pianoRoll.ghostText", "color.pane.rollSharp", "Lyric of a ghost note where it runs past a short note, on the row: a sharp row of the resting tray (its darkest row)", AA, "text"),
    ("Piano roll", "color.pianoRoll.pitchAuto", "color.pane.lit.rollNatural", "Pitch curve on the docked tray", UI, ""),
    ("Piano roll", "color.pianoRoll.pitchAuto", "color.pane.spot over color.pane.stage.rollNatural", "Pitch curve on the lit stage, under the follow spot", UI, ""),
    ("Piano roll", "color.pianoRoll.pitchManual", "color.pane.lit.rollNatural", "Hand-drawn pitch on the docked tray", UI, ""),
    ("Piano roll", "color.pianoRoll.pitchManual", "color.pane.spot over color.pane.stage.rollNatural", "Hand-drawn pitch on the lit stage, under the follow spot", UI, ""),
    ("Piano roll", "color.pianoRoll.playhead", "color.pane.lit.rollNatural", "Playhead on the docked tray", UI, ""),
    ("Piano roll", "color.pianoRoll.playhead", "color.pane.spot over color.pane.stage.rollNatural", "Playhead on the lit stage, under the follow spot", UI, ""),
    ("Piano roll", "color.pianoRoll.partBound", "color.pane.lit.rollNatural", "Part boundary on the docked tray", UI, ""),
    ("Piano roll", "color.pianoRoll.partBound", "color.accent.lineEdge", "Part boundary against its dark edge", UI, ""),
    ("Piano roll", "color.pianoRoll.spotLamp", "color.pane.ruler", "Lamp bar of the follow spot on the ruler", UI, ""),
    ("Piano roll", "color.pianoRoll.spotLamp", "color.pane.stage.ruler", "Lamp bar of the follow spot on the ruler of the stage", UI, ""),
    ("Piano roll", "color.accent.now", "color.pane.stage.ruler", "Playhead flag on the ruler of the stage", UI, ""),
    ("Piano roll", "color.pane.spot over color.pane.lit.rollNatural", "color.pane.lit.rollNatural", "Follow spot against the rows beside it, docked tray (a lift of about 5 L*, held low on purpose; exempt)", 0, ""),
    ("Piano roll", "color.pane.spot over color.pane.stage.rollNatural", "color.pane.stage.rollNatural", "Follow spot against the rows beside it, lit stage (held low on purpose; exempt)", 0, ""),
    ("Piano roll", "color.pane.rollNatural", "color.pane.rollSharp", "Natural rows against sharp rows, docked tray at rest (decorative, exempt)", 0, ""),
    ("Piano roll", "color.pane.lit.rollNatural", "color.pane.lit.rollSharp", "Natural rows against sharp rows, docked tray with focus (decorative, exempt)", 0, ""),
    ("Piano roll", "color.pane.stage.rollNatural", "color.pane.stage.rollSharp", "Natural rows against sharp rows, lit stage (decorative, exempt)", 0, ""),
    ("Piano roll", "color.pianoRoll.gridBar", "color.pane.lit.rollNatural", "Bar line on a natural row (decorative, exempt)", 0, ""),
    ("Piano roll", "color.pianoRoll.gridBeat", "color.pane.lit.rollNatural", "Beat line on a natural row (decorative, exempt)", 0, ""),

    ("Track view", "color.track.hisui.line", "color.surface.selected", "Tag brackets on the selected track header", UI, ""),
    ("Track view", "color.clip.text", "color.track.hisui.bodyAudio", "Name on an audio clip (one body for every identity)", AA, "primary"),
    ("Track view", "color.text.secondary", "color.track.wakaba.bodyAudio@mix.mutedClip over color.pane.trackView", "Clip name on a muted track", AA, "text"),
    ("Track view", "color.track.hisui.bodyAudio", "color.pane.trackView", "Body of an audio clip against the track view (a quiet step on purpose: the band and the waveform carry it; exempt)", 0, ""),
    ("Track view", "color.trackView.laneSelected over color.pane.trackView", "color.pane.trackView", "Lane of the selected track against the tray (one small step; exempt)", 0, ""),
    ("Track view", "color.trackView.gridBar", "color.pane.trackView", "Every fourth bar line (decorative, exempt)", 0, ""),

    ("Lanes and meters", "color.lane.loudness", "color.pane.lanes", "Loudness lane curve", UI, ""),
    ("Lanes and meters", "color.lane.formant", "color.pane.lanes", "Formant lane curve", UI, ""),
    ("Lanes and meters", "color.lane.tension", "color.pane.lanes", "Tension lane curve", UI, ""),
    ("Lanes and meters", "color.lane.breath", "color.pane.lanes", "Breath lane curve", UI, ""),
    ("Lanes and meters", "color.lane.loudness", "color.pane.stage.lanes", "Loudness lane curve on the stage", UI, ""),
    ("Lanes and meters", "color.lane.formant", "color.pane.stage.lanes", "Formant lane curve on the stage", UI, ""),
    ("Lanes and meters", "color.lane.tension", "color.pane.stage.lanes", "Tension lane curve on the stage", UI, ""),
    ("Lanes and meters", "color.meter.low", "color.meter.well", "Lit meter column below the caution threshold", UI, ""),
    ("Lanes and meters", "color.meter.mid", "color.meter.well", "Lit meter column from the caution threshold", UI, ""),
    ("Lanes and meters", "color.meter.high", "color.meter.well", "Lit meter column from the over threshold", UI, ""),
    ("Lanes and meters", "color.meter.loudness", "color.meter.well", "Loudness bar", UI, ""),
    ("Lanes and meters", "color.meter.lowTip", "color.meter.well", "The reading: top segment of a meter below the caution threshold", UI, ""),
    ("Lanes and meters", "color.meter.midTip", "color.meter.well", "The reading from the caution threshold", UI, ""),
    ("Lanes and meters", "color.meter.highTip", "color.meter.well", "The reading from the over threshold", UI, ""),
    ("Lanes and meters", "color.meter.loudnessTip", "color.meter.well", "The reading of the loudness bar", UI, ""),
    ("Lanes and meters", "color.meter.lowTip", "color.meter.low", "The reading against the lit column below it (one lamp step, held down on purpose; exempt)", 0, ""),
    ("Lanes and meters", "color.meter.low", "color.meter.lowGap", "Lit segment against its gap (the LED ladder, held low by CT-02; exempt)", 0, ""),
    ("Lanes and meters", "color.meter.over", "color.pane.faderWell", "Over lamp that is lit, in the fader well of a strip", UI, ""),
    ("Lanes and meters", "color.meter.over", "color.pane.masterWell", "Over lamp that is lit, in the well of the master strip", UI, ""),
    ("Lanes and meters", "color.meter.hold", "color.meter.well", "Peak hold line", UI, ""),
    ("Lanes and meters", "color.meter.target", "color.meter.well", "Loudness target line above the bar", UI, ""),
    ("Lanes and meters", "color.meter.target", "color.border.dark", "Loudness target line against its dark edge", UI, ""),
    ("Lanes and meters", "color.usage.own", "color.usage.well", "Usage bar: the part UtaiEditor itself uses", UI, ""),
    ("Lanes and meters", "color.usage.other", "color.usage.well", "Usage bar: the part other programs use", UI, ""),
    ("Lanes and meters", "color.usage.ownHigh", "color.usage.well", "Usage bar of a reading that is high: the part UtaiEditor itself uses", UI, ""),
    ("Lanes and meters", "color.usage.otherHigh", "color.usage.well", "Usage bar of a reading that is high: the part other programs use", UI, ""),
    ("Lanes and meters", "color.usage.own", "color.usage.other", "The two parts of a usage bar against each other (a 1 px dark line stands between them, and the numbers say the same; exempt)", 0, ""),
    ("Lanes and meters", "color.text.muted", "color.pane.faderWell", "Scale labels in the fader well", AA, "text"),
    ("Lanes and meters", "color.text.muted", "color.pane.masterWell", "Scale labels in the well of the master strip", AA, "text"),

    ("Controls", "color.control.switchThumbOn", "color.control.onPlate", "Ivory thumb of a switched-on switch", UI, ""),
    ("Controls", "color.accent.structureHigh", "color.pane.trackHeaders", "Slider fill on desk panes", UI, ""),
    ("Controls", "color.accent.structureHigh", "color.pane.inspector", "Slider fill on slate desk panes", UI, ""),
    ("Controls", "color.accent.structureHigh", "color.surface.control", "Slider fill on a send row", UI, ""),
    ("Controls", "color.control.thumb", "color.pane.trackHeaders", "Ivory slider thumb on desk panes", UI, ""),
    ("Controls", "color.control.thumb", "color.pane.inspector", "Ivory slider thumb on slate desk panes", UI, ""),
    ("Controls", "color.control.thumb", "color.surface.control", "Ivory slider thumb on a send row", UI, ""),
    ("Controls", "color.control.faderCap", "color.pane.faderWell", "Ivory fader cap in the fader well", UI, ""),
    ("Controls", "color.control.faderCap", "color.pane.masterWell", "Ivory fader cap in the well of the master strip", UI, ""),
    ("Controls", "color.control.faderCapMark", "color.control.faderCap", "Dark groove on the fader cap", UI, ""),
    ("Controls", "color.control.lampOn", "color.surface.control", "Lamp of an insert slot that is on; sill of a lit lane cell", UI, ""),
    ("Controls", "color.control.lampOn", "color.surface.controlSlate", "Lamp of an insert slot that is on, slate strips", UI, ""),
    ("Controls", "color.control.lampOn", "color.display.ground", "Lamp of a lane that is ready, in a display", UI, ""),
    ("Controls", "color.control.progress", "color.meter.well", "Lit part of the progress bar", UI, ""),

    ("Borders", "color.border.strong", "color.pane.trackHeaders", "Control outline on desk panes", UI, ""),
    ("Borders", "color.border.strong", "color.pane.inspector", "Control outline on slate desk panes", UI, ""),
    ("Borders", "color.border.strong", "color.pane.well", "Control outline in wells, check box outline", UI, ""),
    ("Borders", "color.border.strong", "color.pane.toolBar", "Control outline on chrome", UI, ""),
    ("Borders", "color.border.default", "color.pane.trackHeaders", "Panel divider (decorative, exempt)", 0, ""),
    ("Borders", "color.border.subtle", "color.pane.trackHeaders", "Row divider (decorative, exempt)", 0, ""),
]

# Pairs repeated for every identity colour; {t} is the track colour name.
PER_TRACK = [
    ("Identity colours", "color.pianoRoll.noteText", "color.track.{t}.fill", "Lyric on a note, {t}", AA, "text"),
    ("Identity colours", "color.pianoRoll.noteText", "color.track.{t}.sel", "Lyric on the selected note in a pane without focus, {t}", AA, "text"),
    ("Identity colours", "color.track.{t}.plateInk", "color.track.{t}.plate", "Ink on the hero plate: the lyric of the selected note, the name of the selected clip, the pitch curve over the plate, {t}", AA, "text"),
    ("Identity colours", "color.track.{t}.plate", "color.track.{t}.fill", "Hero plate against the note bodies of its track, {t}", UI, ""),
    ("Identity colours", "color.track.{t}.plate", "color.track.{t}.bodySel", "Name plate of the selected clip against its body, {t}", UI, ""),
    ("Identity colours", "color.clip.text", "color.track.{t}.body", "Name on a vocal clip and on the glazed head of its track header and mixer strip, {t}", AA, "primary"),
    ("Identity colours", "color.text.secondary", "color.track.{t}.body", "Tag and voice on a glazed head, {t}", AA, "text"),
    ("Identity colours", "color.track.{t}.line", "color.track.{t}.body", "Tag brackets on a glazed head, {t}", UI, ""),
    ("Identity colours", "color.track.{t}.wave", "color.track.{t}.body", "Note thumbnail on a vocal clip, {t}", UI, "wave"),
    ("Identity colours", "color.track.{t}.waveSel", "color.track.{t}.bodySel", "Note thumbnail on the selected vocal clip, {t}", UI, "wave"),
    ("Identity colours", "color.track.{t}.waveAudio", "color.track.{t}.bodyAudio", "Waveform on an audio clip, {t}", UI, "wave"),
    ("Identity colours", "color.track.{t}.mid", "color.pane.trackView", "Identity band along a vocal clip, {t}", UI, ""),
    ("Identity colours", "color.track.{t}.waveAudio", "color.pane.trackView", "Identity band along an audio clip, {t}", UI, ""),
    ("Identity colours", "color.track.{t}.mid", "color.pane.trackHeaders", "Identity band on a track header and on a mixer strip, {t}", UI, ""),
    ("Identity colours", "color.track.{t}.line", "color.pane.well", "Tag brackets on a lacquer head, {t}", UI, ""),
    ("Identity colours", "color.pianoRoll.pitchAuto", "color.pianoRoll.pitchHalo over color.track.{t}.fill", "Pitch curve crossing a note, against its dark halo, {t}", UI, ""),
    ("Identity colours", "color.pianoRoll.pitchManual", "color.pianoRoll.pitchHalo over color.track.{t}.fill", "Hand-drawn pitch crossing a note, against its dark halo, {t}", UI, ""),
    ("Identity colours", "color.selection.edge", "color.track.{t}.bodySel", "Pearl hairline of the selected clip against its body, {t}", UI, ""),
    ("Identity colours", "color.track.{t}.mid", "color.surface.overlay", "Identity band of a track in the References popover, {t}", UI, ""),
    ("Identity colours", "color.pianoRoll.ghostText", "color.track.{t}.ghost@mix.ghostBody over color.pane.spot over color.pane.stage.rollNatural", "Lyric of a ghost note on its body, on the stage under the follow spot (its lightest row), {t}", GHOST, "ghost"),
    ("Identity colours", "color.pianoRoll.ghostText", "color.track.{t}.ghost@mix.ghostBody over color.pane.stage.rollSharp", "Lyric of a ghost note on its body, on a sharp row of the stage (its darkest row), {t}", GHOST, "ghost"),
    ("Identity colours", "color.pianoRoll.ghostText", "color.track.{t}.ghost@mix.ghostBody over color.pane.spot over color.pane.lit.rollNatural", "Lyric of a ghost note on its body, on the docked tray under the follow spot (its lightest row), {t}", GHOST, "ghost-tray"),
    ("Identity colours", "color.pianoRoll.ghostText", "color.track.{t}.ghost@mix.ghostBody over color.pane.rollSharp", "Lyric of a ghost note on its body, on a sharp row of the resting tray (its darkest row), {t}", GHOST, "ghost-tray"),
    ("Identity colours", "color.track.{t}.line@mix.ghostEdge over color.track.{t}.ghost@mix.ghostBody over color.pane.stage.rollNatural", "color.track.{t}.ghost@mix.ghostBody over color.pane.stage.rollNatural", "Edge of a ghost note against its body (held faint on purpose, so that it is no frame; exempt), {t}", 0, ""),
    ("Identity colours", "color.track.{t}.ghost@mix.ghostBody over color.pane.stage.rollNatural", "color.pane.stage.rollNatural", "Body of a ghost note against the row it lies on, stage (translucent on purpose; exempt), {t}", 0, ""),
    ("Identity colours", "color.track.{t}.ghost@mix.ghostBody over color.pane.lit.rollNatural", "color.pane.lit.rollNatural", "Body of a ghost note against the row it lies on, docked tray (translucent on purpose; exempt), {t}", 0, ""),
    ("Identity colours", "color.track.{t}.ghost@mix.ghostBody over color.pane.lit.rollNatural", "color.track.{t}.ghost@mix.ghostBridge over color.pane.lit.rollNatural", "Body of a ghost note against the bridge of a run without start marks, the approved tone (one small step, held low by CT-01; exempt), {t}", 0, ""),
    ("Identity colours", "color.track.{t}.ghost@mix.ghostBody over color.pane.lit.rollNatural", "color.track.{t}.ghost@mix.ghostBridgeMarked over color.pane.lit.rollNatural", "Body of a ghost note against the bridge of a run with start marks (a smaller step, so that the marks fit under CT-01; exempt), {t}", 0, ""),
    ("Identity colours", "color.track.{t}.line@mix.ghostEdge over color.track.{t}.ghost@mix.ghostBody over color.pane.stage.rollNatural", "color.pane.stage.rollNatural", "Start of a ghost note in a run: its left edge against the free pixel of the row before it, stage (a mark one pixel wide, not a frame; exempt), {t}", 0, ""),
    ("Identity colours", "color.track.{t}.line@mix.ghostEdge over color.track.{t}.ghost@mix.ghostBody over color.pane.lit.rollNatural", "color.pane.lit.rollNatural", "Start of a ghost note in a run: its left edge against the free pixel of the row before it, docked tray (a mark one pixel wide, not a frame; exempt), {t}", 0, ""),
]

ACCENT_LINES = [
    ("color.accent.signal", "signal"),
    ("color.accent.now", "now"),
    ("color.accent.range", "range"),
    ("color.accent.manual", "manual"),
]

# Neighbouring colours with different jobs. Reported, no threshold: each pair
# is told apart by form (see "Colours that sit close together" in the document).
SAME_FAMILY = [
    ("color.accent.signalSoft", "color.accent.signal", "Mint family: the soft signal (focus mark, position readout, bar of a selected row, ok status, solo) beside the full signal (pitch curve, keyboard focus edge)"),
    ("color.accent.structureHigh", "color.accent.signalSoft", "Jade slider fill beside soft-signal marks"),
    ("color.display.ink", "color.accent.signalSoft", "Jade ink of live numbers beside the soft signal of the position readout"),
    ("color.control.primaryPlate", "color.accent.structureHigh", "Jade plate of the primary button beside a jade slider fill"),
    ("color.track.hisui.mid", "color.selection.edge", "Band of a hisui clip against the pearl hairline of the selected clip"),
    ("color.track.hisui.plate", "color.selection.edge", "Hero plate of a hisui clip beside the pearl hairline"),
    ("color.meter.low", "color.accent.structureHigh", "Lit meter column beside a jade slider fill"),
    ("color.status.warning", "color.accent.manual", "Amber family: caution status (deep) and hand-drawn pitch (light)"),
    ("color.meter.mid", "color.status.warning", "Amber family: the caution zone of a meter and the caution status"),
    ("color.usage.highInk", "color.accent.manual", "Amber family: a hardware reading that is high (the calm amber) and hand-drawn pitch"),
    ("color.usage.highInk", "color.status.warning", "Amber family: a hardware reading that is high (the calm amber) and the caution status"),
    ("color.status.warning", "color.track.kaki.line", "Caution status beside the kaki identity colour"),
    ("color.status.error", "color.track.akane.line", "Error status beside the akane identity colour"),
    ("color.status.info", "color.track.sora.line", "Info status beside the sora identity colour"),
    ("color.meter.loudness", "color.track.sora.line", "Loudness bar beside the sora identity colour"),
    ("color.accent.range", "color.track.ayame.line", "Range accent beside the ayame identity colour"),
    ("color.pianoRoll.partBound", "color.accent.range", "Part boundary (dim violet) and loop range (full violet)"),
    ("color.accent.now", "color.track.akane.line", "Playhead beside the akane identity colour"),
]


def to_hex(rgba):
    return "#%02X%02X%02X" % tuple(rgba[:3])


def colour(tokens, spec):
    """Resolve "a@0.45 over b over c" to one colour; the bottom layer must be opaque."""
    layers = [part.strip() for part in spec.split(" over ")]
    out = None
    for part in reversed(layers):
        path, _, alpha = part.partition("@")
        r, g, b, a = parse_hex(get(tokens, path))
        if alpha:
            a *= float(get(tokens, alpha)) if alpha[0].isalpha() else float(alpha)
        if out is None:
            if a < 1:
                return get(tokens, path)          # single translucent colour: contrast() composites it
            out = (r, g, b, 1.0)
        else:
            out = composite((r, g, b, a), out)
    return to_hex(out)


def track_names(tokens):
    return list(tokens["color"]["track"].keys())


def all_pairs(tokens):
    pairs = list(PAIRS)
    for name in track_names(tokens):
        for group, fg, bg, use, need, rule in PER_TRACK:
            pairs.append((group, fg.replace("{t}", name), bg.replace("{t}", name), use.replace("{t}", name), need, rule))
    return pairs


def measure_pairs(tokens):
    rows = []
    for group, fg, bg, use, need, rule in all_pairs(tokens):
        fg_hex, bg_hex = colour(tokens, fg), colour(tokens, bg)
        ratio = contrast(fg_hex, bg_hex)
        fg_rgba, bg_rgba = parse_hex(fg_hex), parse_hex(bg_hex)
        if fg_rgba[3] < 1:
            fg_rgba = composite(fg_rgba, bg_rgba)
        lc = apca(fg_rgba[:3], bg_rgba[:3])
        ok, limits = ratio >= need, []
        if rule == "wave":
            ok = ok and round(ratio, 2) <= WAVE_MAX
            limits.append("ratio at most %.1f" % WAVE_MAX)
        if rule in ("ghost", "ghost-tray"):
            most = GHOST_MAX if rule == "ghost" else GHOST_MAX_TRAY
            ok = ok and round(ratio, 2) <= most
            limits.append("ratio at most %.1f" % most)
        if rule in ("text", "primary", "ghost", "ghost-tray"):
            ok = ok and abs(lc) <= APCA_MAX
            limits.append("Lc at most %.0f" % APCA_MAX)
        if rule == "primary":
            ok = ok and abs(lc) >= APCA_PRIMARY_MIN
            limits.append("Lc at least %.0f" % APCA_PRIMARY_MIN)
        if rule == "large":
            ok = ok and abs(lc) <= APCA_MAX_LARGE
            limits.append("Lc at most %.0f" % APCA_MAX_LARGE)
        rows.append({
            "group": group, "fg": fg, "fgHex": fg_hex, "bg": bg, "bgHex": bg_hex,
            "use": use, "ratio": round(ratio, 2), "required": need, "apca": round(lc, 1), "rule": rule,
            "limits": limits, "pass": ok,
        })
    return rows


def measure_distinct(tokens):
    """Identity colours against accent lines and each other, accents against each other, and the reported neighbour pairs."""
    names = track_names(tokens)
    line = {n: get(tokens, "color.track.%s.line" % n) for n in names}
    accents = [(path, label, get(tokens, path)) for path, label in ACCENT_LINES]
    lanes = {}
    for lane, value in tokens["color"]["lane"].items():
        lanes.setdefault(get(tokens, "color.lane." + lane).upper(), []).append(lane)
    identity = []
    for n in names:
        others = sorted((delta_e(line[n], line[m]), m) for m in names if m != n)
        row = {"name": n, "path": "color.track.%s.line" % n, "hex": line[n], "lanes": lanes.get(line[n].upper(), []),
               "accents": {label: round(delta_e(line[n], hexv), 1) for _, label, hexv in accents},
               "nearest": others[0][1], "nearestDeltaE": round(others[0][0], 1)}
        row["min"] = min(list(row["accents"].values()) + [row["nearestDeltaE"]])
        row["pass"] = row["min"] >= DISTINCT
        identity.append(row)
    lane_rows = []
    for lane in tokens["color"]["lane"]:
        hexv = get(tokens, "color.lane." + lane)
        on_track = hexv.upper() in [v.upper() for v in line.values()]
        low = min([delta_e(hexv, a[2]) for a in accents] + ([] if on_track else [delta_e(hexv, v) for v in line.values()]))
        lane_rows.append({"path": "color.lane." + lane, "hex": hexv, "sharesTrackLine": on_track, "min": round(low, 1), "pass": low >= DISTINCT})
    accent_rows = []
    for i, (pa, la, ha) in enumerate(accents):
        for pb, lb, hb in accents[i + 1:]:
            d = delta_e(ha, hb)
            accent_rows.append({"a": pa, "aHex": ha, "b": pb, "bHex": hb, "deltaE": round(d, 1), "pass": d >= DISTINCT})
    family = []
    for a, b, note in SAME_FAMILY:
        ha, hb = get(tokens, a), get(tokens, b)
        family.append({"a": a, "aHex": ha, "b": b, "bHex": hb, "deltaE": round(delta_e(ha, hb), 1), "note": note})
    return {"method": "CIEDE2000", "threshold": DISTINCT, "selfTestMaxError": round(delta_e_self_test(), 5),
            "identity": identity, "lanes": lane_rows, "accents": accent_rows, "sameFamily": family}


def short(path):
    return path.replace("color.", "", 1)


def markdown_pairs(rows):
    lines, group = [], None
    for r in rows:
        if r["group"] != group:
            group = r["group"]
            lines += ["", "**%s**" % group, "", "| Foreground | Background | Use | Ratio | Needs | APCA Lc |", "| --- | --- | --- | ---: | ---: | ---: |"]
        need = "exempt" if not r["required"] else "%.1f" % r["required"]
        if r["rule"] == "wave":
            need = "%.1f to %.1f" % (r["required"], WAVE_MAX)
        if r["rule"] in ("ghost", "ghost-tray"):
            need = "%.1f to %.1f" % (r["required"], GHOST_MAX if r["rule"] == "ghost" else GHOST_MAX_TRAY)
        lines.append("| `%s` %s | `%s` %s | %s | %.2f | %s | %.1f |" % (
            short(r["fg"]), r["fgHex"], short(r["bg"]), r["bgHex"], r["use"], r["ratio"], need, r["apca"]))
    lines += ["", "%d pairs measured, %d outside their limits. APCA limits (comfort target CT-06): text at a magnitude of %.0f or less, large or bold text %.0f or less, primary text %.0f or more." % (
        len(rows), sum(1 for r in rows if not r["pass"]), APCA_MAX, APCA_MAX_LARGE, APCA_PRIMARY_MIN)]
    return "\n".join(lines) + "\n"


def markdown_distinct(d):
    labels = [label for _, label in ACCENT_LINES]
    lines = ["", "**Identity colours against the accent lines and against each other** (needs %.0f)" % d["threshold"], "",
             "| Identity colour | Line | Also the lane | " + " | ".join("To `accent.%s`" % x for x in labels) + " | Nearest identity colour |",
             "| --- | --- | --- | " + " | ".join("---:" for _ in labels) + " | --- |"]
    for r in d["identity"]:
        lines.append("| `track.%s` | %s | %s | %s | `%s` %.1f |" % (
            r["name"], r["hex"], ", ".join(r["lanes"]) or "none", " | ".join("%.1f" % r["accents"][x] for x in labels), r["nearest"], r["nearestDeltaE"]))
    lines += ["", "**Accent lines against each other** (needs %.0f)" % d["threshold"], "", "| Colour | Colour | Difference |", "| --- | --- | ---: |"]
    for r in d["accents"]:
        lines.append("| `%s` %s | `%s` %s | %.1f |" % (short(r["a"]), r["aHex"], short(r["b"]), r["bHex"], r["deltaE"]))
    lines += ["", "**Neighbouring colours with different jobs** (reported, no threshold; the part \"Colours that sit close together\" says how each pair is told apart)", "",
              "| Colour | Colour | Where they can meet | Difference |", "| --- | --- | --- | ---: |"]
    for r in d["sameFamily"]:
        lines.append("| `%s` %s | `%s` %s | %s | %.1f |" % (short(r["a"]), r["aHex"], short(r["b"]), r["bHex"], r["note"], r["deltaE"]))
    bad = distinct_failures(d)
    lines += ["", "%d identity colours, %d accent pairs and %d neighbour pairs measured; %d under the threshold. Self-test of the CIEDE2000 code against published pairs: largest error %.5f." % (
        len(d["identity"]), len(d["accents"]), len(d["sameFamily"]), bad, d["selfTestMaxError"])]
    return "\n".join(lines) + "\n"


def distinct_failures(d):
    return (sum(1 for r in d["identity"] if not r["pass"]) + sum(1 for r in d["lanes"] if not r["pass"])
            + sum(1 for r in d["accents"] if not r["pass"]))


MARKERS = {
    "contrast": ("<!-- contrast:begin -->", "<!-- contrast:end -->"),
    "distinct": ("<!-- distinct:begin -->", "<!-- distinct:end -->"),
}


def write_doc(blocks):
    doc = ROOT / "design-direction.md"
    with open(doc, "r", encoding="utf-8") as fh:
        text = fh.read()
    for name, body in blocks.items():
        begin, end = MARKERS[name]
        start, stop = text.find(begin), text.find(end)
        if start < 0 or stop < start:
            raise SystemExit("%s markers not found in %s" % (name, doc.name))
        text = text[:start + len(begin)] + "\n" + body + "\n" + text[stop:]
    with open(doc, "w", encoding="utf-8", newline="\n") as fh:
        fh.write(text)
    print("updated the measured tables in " + doc.name)


def main(argv):
    tokens = load_tokens()
    rows = measure_pairs(tokens)
    distinct = measure_distinct(tokens)
    failed = sum(1 for r in rows if not r["pass"])
    far = distinct_failures(distinct)
    e1, e2, e3 = colour_self_test()
    self_test_ok = distinct["selfTestMaxError"] < 0.0001 and e2 < 0.01 and e3 < 0.0001
    code = 1 if (failed or far or not self_test_ok) else 0
    if "--md" in argv:
        print(markdown_pairs(rows))
        print(markdown_distinct(distinct))
        return code
    if "--write-doc" in argv:
        write_doc({"contrast": markdown_pairs(rows), "distinct": markdown_distinct(distinct)})
    width = max(len(r["fg"]) for r in rows)
    width2 = max(len(r["bg"]) for r in rows)
    for r in rows:
        mark = "ok  " if r["pass"] else "FAIL"
        print("%s %6.2f (need %3.1f) Lc %6.1f  %-*s %-9s on %-*s %-9s  %s%s" % (
            mark, r["ratio"], r["required"], r["apca"], width, r["fg"], r["fgHex"], width2, r["bg"], r["bgHex"], r["use"],
            ("  [" + "; ".join(r["limits"]) + "]") if r["limits"] and not r["pass"] else ""))
    print("")
    for r in distinct["identity"]:
        print("%s dE min %5.1f  %-24s %s  accents %s  nearest %s %.1f" % (
            "ok  " if r["pass"] else "FAIL", r["min"], r["path"], r["hex"],
            " ".join("%s=%.1f" % kv for kv in r["accents"].items()), r["nearest"], r["nearestDeltaE"]))
    for r in distinct["lanes"]:
        print("%s dE min %5.1f  %-24s %s%s" % ("ok  " if r["pass"] else "FAIL", r["min"], r["path"], r["hex"], "  (a track line)" if r["sharesTrackLine"] else ""))
    for r in distinct["accents"]:
        print("%s dE     %5.1f  %s %s  /  %s %s" % ("ok  " if r["pass"] else "FAIL", r["deltaE"], r["a"], r["aHex"], r["b"], r["bHex"]))
    for r in distinct["sameFamily"]:
        print("     dE     %5.1f  %s %s  /  %s %s  (%s)" % (r["deltaE"], r["a"], r["aHex"], r["b"], r["bHex"], r["note"]))
    out = ROOT / "contrast.json"
    with open(out, "w", encoding="utf-8", newline="\n") as fh:
        json.dump({"standard": "WCAG 2.x relative luminance; APCA-W3 0.0.98G-4g lightness contrast", "pairs": rows, "distinct": distinct}, fh, indent=1, ensure_ascii=False)
        fh.write("\n")
    print("pairs: %d, failed: %d; distinct checks under %.0f: %d; self-test errors: CIEDE2000 %.5f, APCA %.4f, WCAG %.5f" % (
        len(rows), failed, DISTINCT, far, distinct["selfTestMaxError"], e2, e3))
    return code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
