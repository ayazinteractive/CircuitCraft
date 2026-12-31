# Outputs and panels

## Write the files

1. In **PCB**, open the tab **Output** and press **Export for manufacturing**.
2. Choose the folder. The window shows the state of the board.
3. Press **Export everything**.

![The export window](images/export.png)

With errors or open connections the program stops first and offers **Export anyway**. It asks again before it replaces
files.

| Folder | Files | Who needs them |
|---|---|---|
| `gerber` | Gerber X2 for copper, mask, paste, silkscreen and outline; drill files, plated and not plated | The board maker |
| `assembly` | Parts list as CSV and HTML, pick and place, STEP | The assembler |
| `fab` | IPC-2581, ODB++, IPC-D-356 netlist | A maker who asks for them |
| `docs` | Schematic and board as PDF | You, and whoever reviews the board |
| the folder itself | The board for KiCad with its rules, and `README.txt` | Checking in KiCad |

Most makers want the folder `gerber` as one ZIP file.

A part that is not fitted gets no solder paste here. KiCad does plot paste for it, so the paste layers of the two
programs differ on such a board.

The answer of an export names older files of ours that are still in the folder. Delete them before you send it: a layer
that the board no longer has would be made with the others.

## Before you order

An error on a board costs money and weeks. Check these every time:

1. *The state*: the bar at the bottom says **DRC passed** and **All routed**, and **Update PCB** in the schematic finds
   nothing to change.
2. *The rules*: they are those of this board maker, not the built-in ones.
3. *The Gerber files in another program*, such as the Gerber viewer of KiCad or the preview of the board maker. Look at
   each layer: outline, cut-outs, drill holes on their pads, mask openings, text that is not mirrored.
4. *The footprints*: compare each part you made yourself, and each connector, with its datasheet. Print the board PDF
   at 100 % and put the real parts on it.
5. *Polarity*: pin 1, diodes, electrolytic capacitors, and the order of the pins of transistors and connectors.
6. *The parts list*: every part has a part number that you can buy, and its package fits the footprint.
7. *Pick and place*: compare a few positions and rotations in the preview of the assembler. Assemblers count rotations
   in different ways. Ours are those of KiCad: counterclockwise, seen from the top. A top part at 0 degrees lies as it is
   drawn in the library. A bottom part at 0 degrees lies as if it was flipped over its top edge.
8. *Mechanics*: hole positions and heights fit the enclosure.
9. *The order form*: number of layers, thickness, copper weight and color match your **Layer stack**.

IPC-2581, ODB++ and panels have not been tried in a manufacturer's CAM program yet. Order with the Gerber files, and use
the others only if the maker confirms them.

## Panels

A panel holds several copies of a small board, so that the assembler can handle them as one.

![A panel of four boards](images/panel.png)

1. Press **Export for manufacturing**, then **Panel…**, then **Make a panel**.
2. Set the **Columns** and **Rows**, or type the largest size your maker takes and press **Fill it with boards**.
3. Choose **V-score** for straight edges, or **Tabs** for boards of any shape.
4. Look at the note about copper and parts near the cuts. Move parts on the board if one is too close.
5. Press **Export panel**.

The distances to the cuts are typical values. Compare them, the rails and the fiducials with what your maker asks for.
Many makers make the panel themselves: ask first.

[Back to the guide](README.md)
