# Schematic

![A selected resistor and its properties](images/schematic.png)

## Place parts

- `P` opens the **Library** panel with the cursor in its search. Type, look which row is marked, press `Enter`, and
  click on the sheet as often as you like. See [Parts and libraries](libraries.md).
- The common parts have buttons of their own: **Resistor**, **Capacitor**, **Inductor**, **Diode**, **Transistor**.
- While a part hangs on the pointer, `R` turns it. `Esc` ends.
- **Power port** offers `GND`, `VCC` and, with KiCad's libraries, supplies such as `+3V3`. Every power port with one name
  is one net, on all sheets. A circuit needs a `GND` to be simulated.

## Connect them

1. Press `W` and click a pin, then the pin or wire it goes to. `Space` bends the wire the other way.
2. A wire ends where it meets a pin or another wire. Wires that only cross are *not* connected; a dot shows a
   connection.
3. Click a wire to give its net a name on the right. Wires with the same name on one sheet are one net, drawn or not.
4. A pin that stays open on purpose gets **No connect**.

A bus is a wire named like `D[0..7]`. A wire that touches it and is named `D3` belongs to it. For signals with different
names, define a harness: click an empty place, and under **Harnesses** enter a name such as `SPI` and its signals. A wire
named `FLASH{SPI}` then carries `FLASH.SCK` and the others.

When you move a part, its wires follow. The program refuses a move that would join or cut a net.

## Change parts

Select a part to see **Designator**, **Value**, **Footprint**, **Datasheet**, **Fields** and **Simulation** on the
right. Select several to change them together. A right-click opens a menu with the same tools as the bar.

In the tab **Tools**:

- **Annotate** numbers the parts: only the ones without a number, or all of them.
- **Find and replace** changes values, fields and net names.
- **Parts table** lists every part. Click a cell and type; `Cmd+D` fills down; copy and paste work with a spreadsheet.
  **Group equal parts** shows one row for each kind, which is the quickest way to enter part numbers.

![The parts table](images/parts-table.png)

## Several sheets

1. Click **Sheet**, then two corners on the sheet. The box is a child sheet.
2. Double-click the box to go inside, and draw there. **To the parent sheet** leads back.
3. Give a net inside a name, such as `OUT`.
4. On the parent, click **Port**, type the same name and click the edge of the box. A wire that touches this port is now
   connected to `OUT` inside.

Names of nets belong to their sheet; only power ports go through all sheets. To use one sheet many times, see
[Channels and variants](channels-variants.md).

## Paper and text

Click an empty place. On the right you choose the **Paper** and fill in the **Title block**. **Text**, **Line** and
**Rectangle** draw things that have no electrical meaning.

## Check it

The rules are checked all the time. The bar at the bottom says **ERC passed**, or how many errors and warnings there are;
click it, or **Electrical rule check** in the tab **Tools**, to see them. Click a finding to go there.

A passed check means the drawing breaks no rule. It cannot know that you connected the wrong pin.

Then press **Update PCB** to bring the changes to the [board](board.md). Do so after every change of the schematic.

[Back to the guide](README.md)
