# Board

![A selected transistor on the blinker board](images/board.png)

## From the schematic to the board

1. In the schematic, press **Update PCB**. Every part with a footprint arrives beside the board, in groups that follow
   the schematic. Do this again after each change: it adds, removes and renames, and leaves the rest where it is.
2. In **PCB**, type **Width** and **Height** on the right and press **Set the outline**. **Draw outline** makes any other
   shape.
3. Open **Layer stack** if you need more than two copper layers. Choose **4 layers** or **6 layers**, compare the
   thicknesses with your board maker's, and press **Apply stack**.
4. Set the [rules](#rules) before you route.

## Place the parts

- Drag a part. `R` turns it, `F` flips it to the other side, the arrow keys move it by one grid step.
- Its tracks follow. Hold `Alt` while you drag to leave them behind.
- **Place parts one by one** hangs the parts on the pointer in the order of the schematic.
- **Place automatically: a starting point** places every part that is not locked and has no tracks yet. It keeps
  connections short, and knows nothing about heat, noise or your enclosure.
- **Align left** and its neighbors line up what you have selected. **Array in a grid or circle** repeats it.
- Lock what must not move, such as connectors, with **Lock or unlock**.

The thin lines show what has to be connected. Place the parts so that these lines are short and cross little: it saves
more work in routing than anything else.

## Route

1. In the tab **Route**, click **Route track** (`T`), then a pad, then point after point. End on a pad or on copper of
   the same net.
2. On the way, `V` changes the layer with a via, `Tab` sets the width, `Space` bends the other way, and `Backspace` takes
   back a point.
3. Other tracks move aside if there is room. **Push other tracks aside** on the right turns that off.

**Autoroute** routes everything that is open. It keeps the tracks you have made and tells you which nets it could not
finish and why. Route by hand first what matters: supplies, fast signals, analog inputs. Then lock it, so that
**Remove unlocked tracks and vias** leaves it alone.

**Route differential pair** draws two nets side by side. **Tune length** adds meanders to a track until it has the length
you type.

## Copper zones

1. Click **Copper zone** and choose the net and the layer on the right. Ground is the usual one.
2. Click the corners. `Enter`, or a click on the first corner, closes the zone.
3. Press `B` to fill the zones again after you have changed copper. The program tells you when they are out of date, and
   does not export before they are filled.

**Stitch zones with vias** connects the ground areas of the layers. **Keepout** keeps an area free of copper.
**Teardrops** widens tracks where they meet pads and vias.

## Rules

**Rules** on the right opens the design rules. Compare the limits with those of your board maker first: clearance,
smallest width, via and drill.

- Without a rule, the built-in limits hold. The window shows them.
- **Net classes** give several nets the same limits, for example wider tracks for the supplies.
- **New rule** limits the whole board, one net, a pair or an area. **Rule for an area** draws the area.
- A net or a class goes before an area, and both before the whole board.

![A net class](images/net-class.png)

**Layer stack** also calculates the track width for an impedance. It does so with formulas for simple cases; for a
controlled impedance, ask your board maker.

![The layer stack with the impedance calculator](images/layer-stack.png)

## Vias

`V` places a via, or changes the layer while you route. Select a via to set its **Diameter**, its **Drill** and its
**Type**. Blind and buried vias cost more; ask the board maker first.

**Mask, front** and **Mask, back** cover a via with solder mask or leave it open, and **Hole** says if it has to be
plugged or filled. Under **Vias** on the right, with nothing selected, you set this for the whole board.

## Check

The design rules are checked in the background. The bar at the bottom must say both **DRC passed** and **All routed**.
Click it, or open **Checks** on the left, to see the findings. Click one to go there.

![A board with open connections and one warning](images/checks.png)

## Currents and fast signals

**Power and signal integrity** in the tab **Check** answers two questions.

**Power**: is there enough copper?

1. Choose the net. Add the pad where the current comes in as a **Source**, with its voltage.
2. Add the pads that take current, each as a **Load** with its current.
3. Do the same for the ground net, with sources of 0 V. Otherwise the way back is not counted.
4. Press **Solve**. The result shows the voltage at each load and the tracks and vias that are near their limit.

![The voltage drop in the supply of the blinker board](images/power.png)

**Signals**: set the **Rise time** of your fastest signals and press **Check signals**. It lists impedance and delay, and
finds stubs, missing return vias and crosstalk. These are estimates from formulas: good for finding a mistake, but no
replacement for a field solver or a measurement.

## What a check cannot do

Read the warnings too. A passed check means that the copper keeps your rules. It does not know if a decoupling capacitor
is too far from its pin.

Next: [3D and mechanics](mechanical.md) · [Outputs and panels](outputs.md) · [Back to the guide](README.md)
