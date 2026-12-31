# Simulation

You need [ngspice](getting-started.md#install-what-it-works-with), a `GND` in the circuit, and a source.

![The transient run of the blinker](images/simulation.png)

## Run an analysis

Open **Simulate**, choose the analysis in **Setup** and press **Run** (`F5`).

| Analysis | What it tells you | What to enter |
|---|---|---|
| **Operating point** | The DC voltages and currents | Nothing |
| **Transient** | The signals over time | Step and stop time |
| **AC sweep** | Gain and phase over frequency | From, to, points per decade. One source needs an **AC amplitude**, usually 1 |
| **DC sweep** | The circuit while a source changes | The source, from, to, step |
| **Noise** | Noise over frequency, and the parts that make most of it | Output net and source |
| **Transfer function** | DC gain, input and output resistance | Output net and source |
| **Spectrum (FFT)** | The harmonics of a signal, and its distortion | Step, stop and window |

Write numbers as in SPICE: `10u`, `4.7k`, `100n`. Mega is `1meg`; `1m` is a thousandth.

**Source value** at the bottom of **Setup** sets the wave of a source without typing SPICE: constant, sine, pulse and
others. The settings are saved with the project.

## Read the result

- Click a signal in the list to show or hide it, or click a wire in the small schematic. Currents are named by the pin
  they flow into, such as `i(r1.1)`.
- Drag across a plot to zoom into that part, or turn the wheel. `Shift`+drag moves the view, and a double click or
  **Fit** shows everything again.
- Click a plot for cursor A, `Shift`+click for cursor B. The tab **Results** shows the difference between them.
- **Results** also lists the measurements of the selected signal, such as rise time, bandwidth or phase margin.
- **Add a calculated trace** takes a formula such as `db(v(out)/v(in))`.
- **Keep as reference** leaves the present curves in the plot, so that you can compare the next run with them.
- **Export** in **Results** writes the curves you see into a CSV file.

If the result says **Out of date**, the circuit has changed since the run. Run it again.

## Save a measurement

1. Select the signal and open **Results**.
2. Under **Saved measurements**, choose the **Measure**, such as **-3 dB, upper**, and check **Of signal**.
3. Press **Save measurement**.

It is kept in the project, and every later run reports it, also sweeps and Monte Carlo.

![A saved bandwidth over 100 random circuits](images/monte-carlo.png)

## Repeat with other values

Under **Repeat**, set **Runs** to:

- **Sweep**: choose the part to **Vary**, then **From**, **To** and **Points**. The range starts around the present
  value. The temperature can be swept too, and **Vary a second value too** runs every pair of two values.
  For a part with a model, **Parameter** varies one figure of the model, such as `BF` of a transistor.
- **Monte Carlo**: each run gives every part a random value within its tolerance. A part takes it from its field
  `tolerance`, such as `1%`. Without one, resistors vary by 1 %, capacitors by 10 % and inductors by 20 %. The same
  **Seed** gives the same circuits again.

- **Find a value**: choose a saved **Measurement**, the part to **Vary** and the **Wanted number**, such as `2k` for a
  corner at 2 kHz. The log says which value gives it. Choose a real part near it and run once more.
- **Impedance of a net**: with an **AC sweep**, shows the impedance that the circuit has at that net.

The table below the plots shows the **Statistics** and each of the **Runs**. Click a run to mark its curve.

## When it does not run

The log says what the solver met and what to do about it. The usual causes:

- A net has no DC path to ground, for example between two capacitors. Add a large resistor, such as `1G`.
- A part has no model. It is left out, and the log names it.
- The steps are too large for fast edges. Use a smaller step.
- It does not settle. **Advanced** has tolerances and the method **Gear**, with values to try.

A simulation is only as good as its models: a built-in `OPAMP` has no supply current and no real limits of a part you can
buy.

[Back to the guide](README.md)
