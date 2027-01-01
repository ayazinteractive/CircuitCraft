# Interface design

CircuitCraft should feel like a precise instrument: the drawing is the bright, busy part, everything around it is quiet.
This document replaces the ribbon layout in `SPEC.md` §4.1 and §4.3. The SolidCraft palette and icon style stay.

## Layout

```
┌ top bar 46 ─ home · project name • ─────── Schematic PCB 3D Simulate Library ─────── search ⌘K · assistant · settings ┐
├ toolbar 44 ─ tab names │ tools as 28 pt icons in groups │ … ───────────────────────────── one labelled main action ───┤
│ left dock 264      │ canvas                                                              │ right dock 312             │
│ what is in the     │ nothing floats over it except the zoom buttons, the cursor          │ Properties of the          │
│ project            │ hint of the active tool and short notices                           │ selection, always there    │
├ status bar 34 ─ sheet or layer tabs ──────────────────────── checks · selection · cursor position · grid · zoom ──────┤
```

- Two rows of chrome, not three. Docks are resizable, can be hidden (`Cmd+1`, `Cmd+2`) and never cover the canvas.
- The right dock always shows something useful: the selection's properties, or the document's when nothing is selected.
  It edits in place: a value applies on Enter or focus loss. There is no Cancel / Apply / Done there; undo is the way
  back. Multi-step tools (autoroute, exports, annotate) keep a form with one labelled button.
- Check results live in the status bar and open a list in the left dock.
- Every list with more than ten rows has a filter that works per keystroke.

## Look

- One accent color. It marks the active tool, the selection and the one main action. Icons are single-color (`text_dim`,
  `text` on hover, `accent` when active).
- No text lies loose. The window is a quiet ground (`app_bar`); docks, the assistant and the canvas are rounded sheets on
  it with 8 pt between them; rows that belong together lie in a card with their title (`dock::section`, `dock::rows`).
  There is never a card inside a card. Messages are tinted strips (`dock::note`), status entries have their own plate,
  and words over a canvas stand on a plate (`dock::caption`, `dock::placeholder`, `dock::on_canvas`).
- Corners are soft: 12 for sheets and windows, 10 for cards, 8 for controls. Shadows only under what floats.
- Every choice between views is the same strip with a raised pill (`base::segments`): workspaces, tabs, options.
- Spacing is 4, 8, 12, 16, 24. Controls are 28 pt high, rows in lists 24 pt.
- Text is 13 (body), 11.5 (secondary), 14 semibold (panel titles), 26 semibold (start page). Numbers and net names use the monospace face. Sentence
  case everywhere. Labels say what a thing is, buttons say what will happen.
- The interface font is the system font when it can be read (San Francisco on macOS), otherwise the egui default.
- Empty states tell the user the next step in one line and offer the button for it.
- Motion is limited to 120 ms fades and slides, and is off when the system asks for reduced motion.
- Contrast: text 4.5:1, icons and control edges 3:1, in both themes. Color never carries a meaning alone.

## Canvas

- Line widths are in points and do not grow without limit: symbols 1.5, wires 1.75, junction dots 3.5 radius at most.
  At low zoom they get thinner, down to 1.
- Pin ends show a mark only when they are unconnected or a wiring tool is active.
- The grid is faint dots that fade in and out by zoom; one level of major dots. It must never compete with the drawing.
- Hover shows a 1 pt outline, selection a 2 pt accent outline plus handles where something can be dragged.
- The PCB canvas is dark in both themes, because layer colors need it. The active layer is drawn on top at full strength,
  others are dimmed.
- The cursor hint next to the pointer shows what a tool needs now ("Click a pad to start"), length and net while routing.

## Quality bar

A screen is finished when: it works at 1280x720 and 1920x1080 without clipping; every action has a tooltip with its
shortcut; it can be used from the keyboard; loading, empty and error states exist; both themes were looked at as pictures.
