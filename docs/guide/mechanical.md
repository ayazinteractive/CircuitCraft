# 3D and mechanics

![The blinker board in 3D](images/board-3d.png)

Open the workspace **3D**. Drag to turn the board, drag with the right or middle button to move it, turn the wheel to
zoom.

- **Front**, **Back** and **Isometric** are fixed views, and **Fit** shows the whole board.
- Click a part to select it. **Hide selected parts** shows what is below it.
- **Solder mask** and **Pad finish** on the right set the colors of the board. They are kept in the project.
- **Transparent board** shows the inner copper.
- **Measure between two points** gives a distance.
- **Highest, front** and **Highest, back** name the tallest part of each side.
- Type the height your enclosure allows into **Height limit**. Parts that are too high are listed, and so are parts that
  run into each other or reach over the edge of the board.

The bodies of KiCad's parts are the real 3D models. The built-in parts, and your own without a model, are simple boxes
with the height you gave them. So check that a height is right before you trust a clearance.

## Mechanical design

- **Mounting hole** in the tab **Layout** of **PCB** places a hole. **Cut-out in the board** makes an opening.
- **Dimension** draws a dimension that follows what it measures.
- Press **Export for manufacturing** in the tab **Output**, then **STEP** for a 3D file of the board with its parts, for
  any mechanical CAD program. The window names the parts whose 3D model could not be read.
- **Open in SolidCraft** hands the board to SolidCraft on macOS, if it is installed.

[Back to the guide](README.md)
