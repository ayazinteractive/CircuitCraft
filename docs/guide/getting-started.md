# Getting started

## Install CircuitCraft

Take the package for your system from the [releases page](https://github.com/ayazinteractive/CircuitCraft/releases/latest):

| System | What to do |
|---|---|
| macOS 11 or later | Open the `.dmg` and drag CircuitCraft to Applications. The program is not notarized, so macOS stops it at the first start: open *System Settings*, *Privacy & Security*, and choose *Open Anyway*. |
| Windows | Unpack the `.zip` and start `circuitcraft.exe`. It is not signed, so Windows warns at the first start. Keep the other files of the folder beside it: the simulator and the assistant need them. |
| Linux | Unpack the `.tar.gz` and run `./install.sh` in it. It installs for you alone, in `~/.local`. |

Without a package, build it. You need [Rust](https://rustup.rs) and git:

```bash
git clone https://github.com/ayazinteractive/CircuitCraft.git && cd CircuitCraft
```

```bash
cargo build --release -p circuitcraft -p circuitcraft-cli
```

The programs are then in `target/release`.

## Install what it works with

The packages bring their simulator, ngspice. KiCad's libraries are optional. The start page says what is missing and has a
button **Check again**.

**Parts**: more than 400 common ones are built in, from resistors and transistors to USB connectors, an ESP32 and the
chips of the Arduino and the Raspberry Pi Pico. KiCad's libraries add about 23,000 with 3D bodies. Install [KiCad](https://www.kicad.org);
CircuitCraft finds its libraries by itself. If they are in an unusual place, add the folder under **Preferences**,
**Libraries**.

**ngspice** runs the simulations. Only a CircuitCraft that you built yourself needs it installed:

| System | How |
|---|---|
| macOS | `brew install ngspice` |
| Linux | `sudo apt install ngspice`, or the same package of your distribution |
| Windows | Get it from [ngspice.sourceforge.io](https://ngspice.sourceforge.io) and set the environment variable `NGSPICE_PATH` to its program file |

An `NGSPICE_PATH` of yours is used before the one in the package.

![The start page with the examples](images/start.png)

## Ten minutes with the examples

### A circuit that runs

1. On the start page, click **LED blinker**. The schematic opens.
2. Click **Simulate** at the top.
3. The settings on the right are those of the example: a **Transient** run of 3 seconds. Press **Run**.
   The two transistors switch each other about twice a second.
4. Press the play button below the small schematic to see the voltages move on the wires.

![The blinker after three simulated seconds](images/simulation.png)

### A finished board

1. Click the house at the top left to go back to the start page, and click **Blinker board**.
2. Click a part, a track or a zone. Its properties are on the right.
3. Click **3D** and drag to turn the board.
4. Go back to **PCB** and open the tab **Output**.
5. Press **Export for manufacturing**. The window lists the files and the state of the board.
6. Choose a folder and press **Export everything**.

![The export window](images/export.png)

You get 24 files in one folder; `README.txt` in it says what each one is. The note about parts without a 3D model is
right here: the built-in parts have simple bodies only.

## Your first own circuit

An LED with its resistor, from an empty sheet to files. It uses built-in parts only.

1. Click the house, then **New project**.
2. Press `P`. The search on the left is ready to type: type `voltage`, look that the voltage source `V` is marked, and
   press `Enter`. Click on the sheet to place it, then press `Esc` twice.
3. Do the same with `resistor` and with `led`. Place them to the right of the source,
   the LED below the resistor.
4. Click **Power port**, choose `GND`, and place it below the source.
5. Press `W` and click two pins to connect them: the top of the source to the top of the resistor, the bottom of the
   resistor to the top of the LED, the bottom of the LED to the bottom of the source, and the source to ground.
6. Click the resistor, and set **Value** on the right to `330`.
7. The bar at the bottom should say **ERC passed**. If not, click it to see why.
8. In **Simulate**, choose the analysis **Operating point** and press **Run**. The current through the LED is about 9 mA.
9. Back in **Schematic**, press **Update PCB**, then open **PCB**.
10. On the right, set **Width** to `30` and **Height** to `20`, and press **Set the outline**.
11. In the tab **Layout**, click **Place automatically: a starting point**.
12. Press **Autoroute**. The bar at the bottom should say **All routed** and **DRC passed**.
13. Open the tab **Output**, press **Export for manufacturing** and then **Export everything**.

![The finished first circuit](images/first-circuit.png)

The program has a short tour: **Show the tour** in the search. If text is too small, change **Text size** under
**Preferences**, **General**. There, **Export…** and **Import…** take your settings to another computer.

Save with `Cmd+S`. The first time you choose a name and a place; the project is a folder with that name.

Next: [Schematic](schematic.md) · [Board](board.md) · [Back to the guide](README.md)
