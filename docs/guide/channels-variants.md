# Channels and variants

## Channels: draw once, use many times

For circuits that repeat, such as four equal amplifiers.

1. Draw the circuit on a [child sheet](schematic.md#several-sheets) with a short name, such as `CH`.
2. Select the box of the sheet and set **Channels** to `4`.

![A sheet used as four channels](images/channels.png)

The parts are now called `U1_CH1` to `U1_CH4`, and the nets inside `CH1/OUT` and so on. Inside the sheet, the bar at the
bottom shows which channel you see; click it to choose another. A change of the drawing changes all channels.

### One channel that differs

Inside the sheet, choose the channel and select a part. **Edits change** at the right sets
whether an edit is for **Every channel** or for this one only. If its circuit has to differ too, select the box on the
parent sheet, choose the channel under **Finished**, and press the button that gives it a sheet of its own.

### Ports

- A port with a normal name, such as `VREF`, joins all channels to the same net.
- A port named `Repeat(IN)` gives each channel its own net. Outside it is the bus `IN[1..4]`.

**Use this sheet again** makes a second box of the same drawing, with its own place and name.

### The board

1. Press **Update PCB**. The parts of all channels arrive.
2. Place and route one channel.
3. In the schematic, select the box. Under **Board layout**, choose the **Finished** channel and press **Copy layout to
   other channels**.

Then look at the copies and at the check: copper that would break a clearance is left out and listed.

## Variants: one board, several versions

A variant has the same copper, but other parts fitted or other values.

1. Open **Parts table** in the tab **Tools** of the schematic.
2. Click the plus sign beside **Variant** and give the variant a name.
3. Clear **Fitted** for the parts that this version does not have, or type another value. A dot marks what differs from
   the **Base design**.

![A variant without one LED](images/variant.png)

The variant you have chosen is the active one: its name is in the bar at the bottom. The schematic marks its missing
parts, and the simulation, the parts list and the pick and place file follow it. Export the files once for each
variant, into different folders.

Designators, footprints and everything outside this table belong to the base design. Choose **Base design** to change
them.

[Back to the guide](README.md)
