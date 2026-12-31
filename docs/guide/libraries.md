# Parts and libraries

![A timer from the installed libraries, placed on the sheet](images/library.png)

## Find a part

Press `P` in the schematic. Type a few words or a part number, such as `ne555p`. The buttons below the search narrow the
list by kind, and **Package, pins** by package and number of pins. The preview shows the symbol, the footprint and the
3D body.

Below the preview you choose the footprint. The menu lists the ones that fit; type in it to search all of them.
**Favorite** keeps a part in the filter **Favorites**.

Placing a part copies it into the project. The project therefore stays complete on a computer without these libraries,
and an update of KiCad does not change it.

## Make a part

Use the workspace **Library**.

1. Click **New part**.
2. Click **Footprint wizard** and choose the **Package**, such as **SOIC, SSOP, TSSOP**.
3. Type the dimensions from the datasheet, in mm. Type a range as `5.8-6.2`: the pads depend on the tolerances.
4. Compare the drawing and the figures below it with the datasheet, then press **Use this footprint**. It also draws a
   symbol with a pin for every pad if there is none yet.
5. Set the **Name** and the **Prefix** of the part on the right. The tab **Pin table** at the bottom is the quickest way
   to name the pins and give each its type; **Paste a table** there takes the pins from a spreadsheet or a datasheet.
6. Press **Save**. The part is now in this project; **Place in the schematic** takes it there.

![The footprint wizard](images/footprint-wizard.png)

> [!IMPORTANT]
> Compare every number the wizard gives you with the land pattern in the datasheet before you order: pad size, pad
> positions, the numbering of the pins, and pin 1. The wizard starts with typical values, not with those of your part.
> It follows IPC-7351, but its figures have not been checked against the standard itself.

You can also draw by hand: **Add pin** and **Add pad**, several at once with **Add several pins** and **Add several
pads**, lines and shapes, and **Courtyard around the pads**.

**Import KiCad file** reads the parts of a `.kicad_sym` file or one `.kicad_mod` footprint into the project.

## Keep parts for other projects

1. Save the part in the project.
2. Click **My libraries**, type a **Name** and press **Create library**. For another one later, press **New library**.
3. Press **Save to library**. In **What changed** you can write a note for later. You can also drag a part of the project
   into this panel.

The panel lists the parts of the library. **Add to project** takes one into the project; **Copy to**, **Move to** and
**Remove** keep the libraries in order.

Your libraries are KiCad files in `Documents/CircuitCraft/Libraries`, so KiCad reads them too. When you replace a part,
the old one stays under **Old versions**. **Compare all parts** shows which parts of the project differ from their library
and can update them. A changed footprint reaches the board with the next **Update PCB**.

## Models for the simulation

KiCad's parts often have no SPICE model, and such a part is left out of the simulation. Get the `.lib` or `.mod` file
from the manufacturer, select the part in the schematic and press **Attach a model…**. For a subcircuit, choose which pin
of the symbol belongs to which node. The model is copied into the part.

[Back to the guide](README.md)
