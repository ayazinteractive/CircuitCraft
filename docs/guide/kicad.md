# KiCad projects

## Open one

Press **Open…** on the start page and choose the `.kicad_pro` file, or drop it on the window. A single `.kicad_sch` or
`.kicad_pcb` works too. Projects from KiCad 6 and later can be read.

The project opens as a new CircuitCraft project. Your KiCad files are not changed; saving asks for a new place.

A window lists what could not be carried over. Read it: it names, for example, board limits that have no counterpart
here. Fonts, line styles and the places of text are never kept.

Then compare:

1. *Nets*: the lists of nets in **Project** and in **PCB** are those you know.
2. *Rules*: open the rules and compare the limits.
3. *Check*: the bar at the bottom shows what the rules of this program find. Look at new findings before you trust the
   board.
4. *Zones*: fill them again with `B` and look at the result.

## Go back

**Export KiCad PCB only** in the tab **Output** writes the board as `.kicad_pcb`, with a `.kicad_pro` and a
`.kicad_dru` that hold its design rules. Your board can therefore be checked with KiCad's own check, which is a good
second opinion before an order.

The schematic cannot be written for KiCad.

## Altium Designer

Altium's files are not read. Open them in KiCad first, save there, and open the result here. Check it twice as carefully.

[Back to the guide](README.md)
