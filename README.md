# NanoVNA-F Studio

NanoVNA-F Studio is a desktop companion for our [alternative NanoVNA-F firmware](https://github.com/danweecc/nanovna-f). Connect over USB to sweep an antenna, compare traces, inspect resonances or capture the instrument screen. Studio checks which commands your firmware supports when it connects.

The **[built-in web server](#remote-web-control)** lets you take a phone to the antenna while the NanoVNA-F stays connected to your computer. Run sweeps, adjust the range and SWR scale, manage markers or operate the instrument’s menus from your browser. The server runs only while Studio is open and sharing is enabled.

![Studio showing a simulated 501-point SWR sweep with the 40 m band highlighted and three coloured markers](docs/screenshots/studio-swr.png)

**Firmware compatibility.** The original NanoVNA firmware is likely incompatible with Studio’s USB acquisition commands. You can explore the analyzer in **Demo** mode without connecting an instrument.

## What’s new in Studio 0.3.50

This version includes the changes since 0.3.46. The desktop app and its built-in web server share the same measurement data and instrument capabilities.

| Feature | How to use it |
| --- | --- |
| [Instrument identification](#usb-connection) | The USB badge and browser show **NanoVNA-F HW3.1** or **DeepVNA 101 HW3.2** when the firmware reports its target. Click the badge for firmware details. |
| [Automatic sweep limits](#usb-connection) | Choose **Max range** to use the limits reported over USB, including 10 kHz to 2.7 GHz on supported builds. Sweep settings and manual markers use the same range on desktop and web. |
| [Saved traces](#instrument-traces) | Open **Files → Instrument traces** and click **Load into Studio** to inspect a saved measurement without running a sweep. The paired browser follows the chart. |
| [Offline viewing](#instrument-traces) | Choose **Files → Open saved trace** to open a local S1P or CSV file. Zoom, use markers and export the chart as a PNG. |
| [HW3.2 clock](#hw32-clock) | Check the clock from Studio or a paired browser. Writable HW3.2 firmware supports manual synchronization with the computer’s local time. |

## Installation

Download an installer from [GitHub Releases](https://github.com/danweecc/nanovna-f-studio/releases).

- **Windows x64** · Run the setup executable. It installs for the current user and adds a Start menu shortcut.
- **macOS** · Open the disk image for your Mac (arm64 for Apple Silicon or x86_64 for Intel), then drag NanoVNA-F Studio to Applications. The app is ad-hoc signed. Gatekeeper may require approval under Privacy & Security.
- **Linux x86-64** · On Ubuntu or Debian, open the downloaded package in your software installer or run `sudo apt install ./nanovna-f-studio_*.deb` from the download directory. Your user needs access to the instrument's serial port.

Choose **Demo** and **Run sweep** to explore a simulated antenna, or choose **Instrument**, select the USB serial port and enter a sweep range. The `--demo` launch option immediately runs the simulated sweep.

### Windows graphics and blank windows

Studio 0.3.46 switched the Windows default to **DirectX 12** to work around an OpenGL compatibility problem observed with **AMD Radeon driver 26.11.2** on a Radeon 890M running Windows 11. Studio 0.3.45 showed a title bar and a blank white window. On the same PC, 0.3.46 displayed the controls and chart normally with DirectX 12. Selecting OpenGL reproduced the blank window.

If you encounter this issue, install version 0.3.46 or later and use the regular **NanoVNA-F Studio** shortcut. On the affected configuration, choose **Software graphics** if you need a fallback.

If the window is still blank, close Studio and try one of the other Start menu shortcuts.

| Shortcut | Command-line option | Renderer |
| --- | --- | --- |
| NanoVNA-F Studio (Software graphics) | `--software` | DirectX 12 using the CPU |
| NanoVNA-F Studio (OpenGL) | `--opengl` | The renderer used in 0.3.45 |

Studio retries with OpenGL if the default renderer reports a wgpu startup error. A blank window can occur without a reported error, so the manual shortcuts remain available. To check which renderer started, open `%LOCALAPPDATA%\NanoVNA-F Studio\startup.log` before starting Studio again. Each normal launch replaces the log. Review its contents before sharing it.

## Remote web control

Leave the analyzer connected to Studio by USB and take your phone out to the antenna. You can start a repeating sweep, make an adjustment and watch the minimum SWR move on the next trace. A second computer can open the same page in a desktop browser. Studio serves the page while sharing is enabled, so there is no separate web app to install.

### Connect a browser

1. Connect both devices to the same trusted local network. In Studio, select the USB instrument or choose **Demo** to try the page without hardware.
2. Open **Remote web control** in the desktop sidebar and select **Share on local network**. If prompted by your firewall, allow access on your private network.
3. Scan the QR code or use **Copy pairing link**. If you type the plain address, enter the eight-digit code shown in Studio.

**Studio online** confirms the browser connection. Check the USB status separately to see whether the analyzer is connected. The page uses HTTP. Anyone with the pairing link can operate Studio while sharing is on. Choose **Turn off sharing** or close Studio to revoke access. Sharing starts off each time Studio opens and each session gets a new link.

### Desktop browser

At widths of 1,024 pixels and above, the sweep controls and live marker table stay beside the chart. Set the start and stop frequencies, choose a point count or a step in Hz, then select **Run sweep**. Each marker row shows its frequency, reading for the selected trace and tracking mode. Choose **Manage** to edit markers or the expand icon to hide the panel. Press Escape to bring it back.

![Desktop browser showing a 501-point demo sweep from 6.8 to 7.4 MHz with a 1–20 SWR scale and live marker values](docs/screenshots/desktop-web.png)

Scroll over the frequency or vertical axis to zoom that axis. Drag to pan and right-click or choose **Reset zoom** to restore the view. The zoom stays in place during repeat sweeps and does not change the instrument grid.

### Phone browser

Tap **Controls** to edit the sweep. Tap **Markers** to open the live readings, **Labels on/off** to change label visibility or **Manage** to edit markers. Close the list to see the full chart. The screenshots show the same demo sweep with **Auto** scaling.

<p>
  <img src="docs/screenshots/remote-sweep.png" width="64%" alt="Landscape phone view with a gold SWR trace and three coloured markers">
  <img src="docs/screenshots/portrait.png" width="30%" alt="Portrait phone view with the live marker table open">
</p>

Pinch horizontally to zoom frequency, vertically to zoom the reading or diagonally for both. Drag with one finger to pan. Double-tap to reset.

### Sweep and instrument views

- **Studio sweep** shows the last completed trace and progress on the next sweep. Choose SWR, S11 or S21. Studio uses the desktop source, channels, calibration and sweep grid unless you change the range or spacing. The browser plots up to 2,048 evenly spaced samples. Studio keeps the full sweep.
- **SWR scale** defaults to linear 1–20 on the desktop and in the browser. Saved preferences take precedence. Choose a preset, **Auto** or **Custom** to change the scale without running another sweep.
- **Controls → Instrument screen** lets you operate the analyzer’s menus on compatible firmware. Enable automatic refresh or use **Save screen PNG** to download the last frame. Switching views keeps a running sweep active.

## Faster antenna sweeps

In **Instrument** mode, leave **Also measure S21** off for antenna work. The USB status menu shows **S11-only hostscan** when the device replies `s11 1` to `hostscan s11`. Studio sends `hostscan s11 START STOP COUNT` for up to 64 points at a time. It shortens a batch if needed to preserve the exact desktop frequencies. A 501-point sweep from 50 kHz to 1 GHz takes eight commands. Each row carries the frequency and two hexadecimal float32 words. The front-panel grid and calibration stay in place. Stop takes effect at the next batch boundary.

Select **Also measure S21** for transmission or Thru calibration. VNA mode always requests both channels. Older point-read firmware continues using two-channel reads even with the box unchecked. For antenna sweeps Studio uses the original two-channel batches when the hostscan help lists start, stop and count. Otherwise it sends individual point commands. The optional decimal compatibility setting is independent of this feature.

To compare hardware timings, first select 50 kHz to 1 GHz and 501 points on the instrument. Close other serial clients, set `NANOVNA_TEST_PORT` and run `cargo test --locked bench_usb_501 -- --ignored --nocapture`. The test checks the existing grid and reports USB-inclusive acquisition times separately from port setup and diagnostics. Set NANOVNA_ANTENNA_ONLY=1 to skip the slower point-by-point comparison.

## Instrument screenshots

Choose **Instrument**, select the USB port and click **Capture LCD** in the top bar. Finish any active Studio sweep first and close numeric editors on the instrument. The preview shows the actual LCD. Click **Save PNG…** and choose a new filename. The original 800 × 480 or 480 × 800 resolution is preserved even when the preview is scaled down. **Export PNG** still saves the Studio chart.

The USB status menu reports whether the firmware advertises `capture`. Studio checks the frame length, checksum and shell prompt before showing the image. Capture leaves the instrument's sweep setting unchanged and does not write to its storage.

On writable firmware with screenshot support, hold the centre button for half a second in a normal instrument view. One beep indicates success. To retrieve saved pictures, mount the bootloader drive and choose **Files > Open instrument screenshot…**. Select a PNG such as **SCREEN/SC0001.PNG**, then use **Save PNG…** to save a local copy. This also works without a serial connection.

## Instrument traces

Select **Instrument** and the USB port, then choose **Files → Instrument traces**. Refresh reads the device's free space and saved trace list. **Save instrument sweep** stores the most recent complete front-panel sweep on the NanoVNA-F. Studio's local sweep export remains separate. SWR and Smith traces use S11 Touchstone (.S1P). VNA traces use complex S21 CSV.

Choose **Load into Studio** beside a saved trace to display it directly over USB. Studio validates the file before replacing the chart. No new sweep starts and the instrument's files, sweep range and calibration stay unchanged. The connected web view follows the loaded trace.

Studio sets its own range and point count to match the file, resets zoom and desktop calibration, and turns repeat off. Use SWR, Smith or S11 magnitude for a reflection trace, or S21 magnitude and phase for a transmission trace. **Run sweep** returns to live acquisition.

Use **Files → Open saved trace** to inspect a Studio CSV, an instrument S21 CSV or a 50 Ω real/imaginary S1P file in Hz offline. **Files → Export S11 Touchstone** writes the displayed reflection data in 50 Ω real/imaginary format. The CSV export includes both measured channels when available.

**Download** checks the file length and FNV-1a checksum before creating a new local file. Choose an unused destination. **Delete** requires confirmation and removes only the selected instrument file. Keep the instrument connected until the operation finishes. Commands can wait for an ongoing sweep.

## HW3.2 clock

**Experimental support.** Studio has been tested against simulated HW3.2 responses. The firmware clock tests ran in an ARM emulator. Verification on a physical DeepVNA 101 is still pending.

Click the USB connection badge to see the firmware target and the last clock reading. On writable HW3.2 firmware, choose **Sync now** to set the instrument to the Studio computer's local date and time. In a paired browser, use **Sweep controls → Device clock → Sync with Studio**. The computer running Studio supplies the time even if the browser is in another time zone.

Sync is manual. Studio rechecks write access, sets the clock and reads it back to verify agreement within two seconds. The clock stores local calendar time without a time zone. Sync again after changing time zones or replacing the RTC battery. An unset clock can be initialized this way.

The USB `info` reply determines which clock controls appear. Connecting never sets the clock.

| Firmware reply | Clock controls |
| --- | --- |
| `target=HW3.2 rtc=write` | Read, initialize or synchronize |
| `target=HW3.2 rtc=read` | Read only |
| `target=HW3.1 rtc=none` or no recognized target | No clock controls |

## USB connection

The connection badge and web controls show **NanoVNA-F HW3.1** or **DeepVNA 101 HW3.2** from the firmware target. Older firmware may report just the model. Studio leaves the revision unknown when it cannot confirm it. The target cannot confirm that the firmware matches the physical board.

Studio reads the sweep limits from the instrument with the read-only `hostscan limits` query. The reply `limits 1 10000 2700000000` advertises 10 kHz to 2.7 GHz. Both endpoints are in Hz. The USB status menu shows the effective range. If the command is missing or the reply is invalid, Studio uses 50 kHz to 1 GHz. Firmware version numbers do not select the range.

Choose **Centre and span → Max range** in Studio or **Range options → Max range** in the browser to fill both frequency fields. Connecting to a device leaves your existing sweep settings in place. Check that your calibration covers the requested range before relying on measurements at the extended frequencies.

Click the coloured port indicator next to **NanoVNA-F Studio** for firmware, acquisition mode, time since the last check and individual capabilities. **Connected** means the selected instrument responded to the protocol checks. **Limited** means the instrument replied without a supported sweep protocol. **Disconnected** means the port is absent. **Unavailable** includes busy ports and unrecognised responses. **Unreported** means Studio could not confirm that capability from the command list or protocol probes.

Studio remembers your port, checks idle connected instruments every five seconds and retries missing ports every two seconds. A NanoVNA product name allows automatic selection. For a generic serial device, select the port and use **Check USB** to start monitoring. The monitor releases the port between checks. During acquisition and settings import it checks operating-system port availability only. Demo mode suspends monitoring.

## Antenna and VNA workspaces

Choose **Antenna** for a single chart and impedance readout. Click the minimum SWR or the interpolated reactance zero nearest that minimum to move the cursor. The 2:1 bandwidth covers the continuous matched interval around the minimum when both crossings are in the sweep.

Choose **VNA** before running a sweep to request both channels. Choose a quantity independently above each graph. Each scale menu supports automatic or manual bounds. Click either plot to move both cursors or double-click to pin a shared marker. The workspace, plot choices and scales are remembered. **Demo → Run sweep** in VNA simulates a band-pass filter.

The peak button moves both cursors to maximum sampled S21. The −3 dB edges use the nearest crossings on either side of that peak with linear interpolation in dB. Missing edges appear as dashes. Group delay uses adjacent S21 phase changes in nanoseconds, with one-sided estimates at the ends. Use close enough frequency spacing to keep the phase change below 180° per step. Phase and delay near transmission nulls can be noisy.

**Capture reference** freezes one displayed sweep in memory before normalization. Repeat the sweep on the same frequency grid for amber overlays and cursor differences. To reuse a saved reference, open its Studio CSV, capture it and then load or measure the next sweep. Keep the same measurement plane and calibration. **Normalize S21** divides the complex transmission by that reference. It hides the transmission overlay and leaves reflection available for direct comparison. Missing or zero reference transmission produces a gap. Changing the grid disables normalization. CSV export in VNA uses the displayed complex values including any active normalization. In Antenna and EFHW views, **Save chart PNG…** saves the plot with its axes, traces and markers. **Files → Save workspace PNG…** includes the readouts and marker table. VNA and Wire comparison offer **Save workspace PNG…** in the toolbar.

**Desktop calibration** provides open, short and load correction for reflection and thru tracking for transmission. Capture each standard after its sweep on the same grid, then enable **Apply calibration**. The VNA workspace uses the forward measurements S11 and S21.

On a desktop frequency plot, scroll up over the bottom frequency labels to zoom in around the pointer. Scroll down to return to the full sweep. The narrowest view spans five measured points, or the whole sweep for shorter traces. Scroll over the left SWR labels to adjust the vertical zoom independently. Left-drag inside the plot to pan the zoomed axes. Right-click the chart to reset its zoom and pan to the full sweep and selected scale. When measured SWR exceeds the selected scale, drag the trace down to see higher values, even before zooming. Subsequent sweeps retain the displayed frequency and SWR window where the new sweep range and resolution permit.

## Instrument front panel

Choose **Instrument front panel** in Studio or on the paired phone, then **Read screen**. Click or tap the displayed LCD to operate the physical instrument’s menus. **Up**, **Down**, **Press** and **Hold** operate its navigation button. Studio reads the screen again after each input. Use **Read screen** after someone changes a setting on the instrument. The panel shares USB access with sweeps and requires firmware that answers the `capture panel` capability probe.

**Save PNG…** saves the displayed LCD frame at its native resolution, including during repeat capture. **Repeat** refreshes the desktop mirror while its window is open. On instruments advertising `tiles 1` in response to `capture codecs`, **Capture LCD** and the front panel request a lossless 32 × 32 tile key frame. Consecutive panel refreshes on the desktop or phone then transfer only tiles redrawn by the instrument. Studio verifies the checksum before displaying a frame and requests a new key frame after an interrupted session. Older capture firmware uses its original full-frame transfer.

The desktop and phone sweep controls share a Studio frequency grid and numbered markers. Set start and stop, or use centre and span. Choose a point count or a step in Hz. Pin a frequency or the lowest measured SWR, move a pin, or remove it. The trace uses the firmware’s Gold colour (#FFD352), and numbered markers use its antenna marker palette. To change markers or settings on the instrument itself, use its mirrored front panel.

## Instrument settings and markers

Select the instrument’s serial port and choose **Read instrument settings**. The read runs in the background. Under **Import options**, choose the frequency range and point count, the supported trace and SWR scale, or the instrument’s enabled markers. Unavailable optional settings keep their desktop values. **Use front-panel range and points** imports the sweep grid and enables the front-panel overlay for comparison. The instrument information line reports the firmware version and sweep state at the time of import.

Choose **Line · Linear** or **Line · Sinc** above the chart. Sinc uses a three-lobe windowed sinc (Lanczos) between samples on a uniformly spaced frequency grid. It can show overshoot between samples. Gaps and phase wraps break the line. Markers, automated searches and CSV exports use the measured samples. Both choices apply to chart PNGs. The browser remembers its own setting; its reduced preview for sweeps over 2,048 points uses straight segments.

Use **SWR scale** above the graph for automatic scaling, or choose **Linear** or **Log** and enter the lower and upper bounds. Presets cover 1–2, 1–3, 1–5, 1–10 and 1–20. The scale applies to the measurement, comparison and exported PNG. Marker readouts and CSV values retain their full range.

The marker readout sits below the trace. Click **Markers** to expand or collapse the comparison table. It opens automatically with three or more markers when the window is tall enough.

Open **Manage markers** in the Acquisition sidebar. Set **Count** from 0 to 8 and select **Dips**, **Peaks** or **Both**. Studio searches the full-resolution SWR trace after each completed sweep and calibration change. Slots without a qualifying local extremum show “waiting for a match”.

Enter a frequency and choose **Add manual**, double-click a trace, or pin the cursor or lowest SWR. Click a marker’s tracking type in the readout below the chart or in **Manage markers** to choose **Manual**, **Auto dip**, **Auto peak** or **Dip or peak**. Selecting Manual holds its current frequency, or uses the cursor frequency if it has no match. Each marker keeps its number when changing type. Each marker has an **On** checkbox and a **Delete** button. Turning a marker off retains its settings. Hover over a plotted marker for frequency, SWR, impedance, S11 and available S21 values.

Under **Marker sets**, enter a name and choose **Save set**. Select a saved name to load, replace or delete it. Sets store manual frequencies, automatic search settings and enabled states in Studio’s preferences. The paired web page edits the same markers under **Studio sweep → Manage markers**. Use **Instrument screen → Markers** for the instrument’s own marker bank.

In **Manage markers → Marker sets**, choose device slot 1, 2 or 3. **Read and load slot** saves a new named Studio set and immediately loads its markers. To export, choose **Current markers** or a saved set under **Write source**, choose **Write to slot**, then confirm only if the slot is occupied. Studio verifies the saved slot by reading it back. Device presets support M1–M8 and one shared automatic search mode. Transfers require firmware supporting the `mset` command.


## Band highlights

Select **Ham bands** above the desktop chart to highlight amateur radio bands in blue. **Edit bands…** lets you change the ranges. The preset includes the nine HF windows from Wire comparison plus 6 m (50–54 MHz), 2 m (144–146 MHz) and 70 cm (430–440 MHz). Each line contains a label, start MHz and stop MHz, for example `40 m, 7, 7.2`. **Load preset** puts the defaults in the editor for review before applying. Edits affect the highlights only. The comparison report keeps its original windows.

Highlights appear on frequency plots and their PNG exports. Hover a sample to see all matching ranges, including on the Smith chart. Applied ranges and toggle states are saved locally.

## Frequency steps

Select **Frequency step** below Start and Stop to enter a spacing in Hz, kHz or MHz. The preview shows the point count and actual last frequency. Only complete steps are included. For instance, 1–30 MHz at 10 kHz gives 2,901 points. The minimum increment is 1 Hz. Switching units preserves the spacing. **Sweep points** includes both endpoints and reports the actual integer-Hz increments. Importing a device grid or opening a saved trace selects point-count mode.

## EFHW antenna analyzer

Open **EFHW** and enter the wire length in metres. **Set 1–30 MHz · 10 kHz** configures an HF sweep. Choose **Run sweep** to acquire a trace. To analyze a saved reflection trace, open it first and then select **EFHW**. For the simulated wire, choose Demo and enter 20 m. Click a best SWR or dip frequency to inspect its sample on the SWR, Smith or S11 chart. The report covers the same bands as Wire comparison and marks partial coverage with an asterisk.

**Tuning guide** defaults to the lowest band with a resolved dip. Select the band you want to tune and edit **Target**. Click the dip and target readouts to compare measured samples. **Adjust wire** reports a temporary extension or foldback at the far end and estimates where each measured dip will move. A foldback can have a different electrical effect from removing the same length. Use **Compare wire changes** to save the baseline first, then repeat the same sweep after a single change. Amber estimates are outside the study band.

**Series coil** estimates a small downward shift on a straight, unloaded EFHW. Measure the suggested location along the radiator from the transformer. The guide searches the feed-end half at 0.5% intervals and favours high current on the selected harmonic while minimizing changes on the others. Choose a band under **Minimize shift** to weight it more heavily. The calculation uses a sinusoidal open-wire current model with an adjustable effective wire impedance of 600 Ω by default. For harmonic n, fractional position x and dip frequency f in MHz, the estimated fractional decrease is 2 f L sin²(nπx) / (n Z₀) with L in µH. This first-order model omits transformer, ground, coupling, coil loss and self-capacitance. Treat results as trial values and remeasure. The guide omits coil estimates for shifts above 3%, upward adjustments and dips outside its harmonic model.

The guide checks for a dip at or below 3:1, with a rise of at least 0.02 SWR on each side within 3% of its frequency. A coarse sweep or weak dip can leave a band without instructions. Try a narrower sweep with a smaller step.

**Band report** shows all covered bands. Each row gives the best sampled in-band SWR, total measured coverage at SWR ≤ 2, and a local SWR minimum. If the band contains no dip, the search extends 5% beyond its edges. A missing dip leaves the estimate blank. Edit the target frequency to see a first-order wire-length estimate using current length × measured dip frequency ÷ target frequency. Treat each band independently. A dip can shift with feedline, transformer and geometry. Use **Compare wire changes** to measure the result against the baseline.

## Measurement

Choose a range within the connected instrument’s sweep limits and a point count of at least two. In point-count mode, frequencies are integer hertz with both endpoints included. Desktop memory, sweep time and the number of distinct frequencies in the range determine the practical limit. With point-read firmware, the computer calculates every frequency and requests one fresh S11/S21 pair at a time. It checks the returned frequency and appends the values to its in-memory table. The chart and exports use the last completed sweep. Older firmware uses segmented acquisition. The sweep controls stay at the bottom of the sidebar. Enable **Repeat sweep** and click **Run sweep** to keep refreshing. Uncheck **Repeat sweep** to finish the current pass. Click **Stop sweep** or press **Esc** to cancel after the current command and turn repeat off. The last completed sweep stays visible. The primary trace uses the dark-theme live trace gold from Usr/antenna.c (RGB565 0xFE8A, desktop #FFD352).

Choose SWR, Smith, S11 magnitude, S21 magnitude or S21 phase. Click or drag on the trace to inspect a sample. The Smith chart and marker impedance use a 50 Ω reference. Export CSV saves every displayed complex S11 and S21 sample. Export PNG saves the displayed measurement panel at window resolution, including axes, marker and source. Enlarge the window for a larger image.

**Use instrument S11 calibration** copies the active directivity, source match and reflection tracking coefficients before acquisition. The desktop caches them for the port and interpolates them across sweeps contained within the calibration span. Each sweep checks for active calibration and refreshes the cached coefficients when available. Clear the cache when swapping instruments on the same port. The marker and CSV retain the measured values. The SWR axis automatically switches to a logarithmic scale for a wide range. Red flags indicate undefined passive SWR and gold flags indicate infinite SWR. **Use front-panel range and points** copies the device grid to the desktop controls and enables **Overlay front-panel S11**. The amber overlay captures the device values before the USB scan and displays samples within the requested span. Desktop calibration takes precedence when enabled.

For desktop calibration, sweep an open, short and load at the measurement plane, capturing each completed sweep under **Desktop calibration**. Capture a thru for transmission normalization. Select **Apply calibration** to use the available corrections in the plot, readout and CSV. These are ideal-standard one-port and thru corrections. Standards stay in memory for the current instrument and frequency grid.

## Wire comparison

Select **Wire comparison**, enter the radiator length in metres, run a sweep and choose **Capture baseline**. After adjusting the wire, enter its new length, run the same sweep and choose **Capture modified**. Use the same source, frequency grid, calibration and physical measurement plane for both. Each capture stays fixed in memory until replaced or the app closes. The marker reads both traces at the same frequency. **Export PNG** saves the visible comparison panel.

The report gives each band’s lowest sampled SWR and its frequency. Shift and bandwidth change are modified minus baseline. Usable bandwidth is the sum of all measured in-band spans at SWR ≤ 2:1, with crossings interpolated in reflection magnitude. Partial rows cover only the swept portion. A dash indicates unavailable data, including bandwidth with fewer than two in-band samples. Sweep a narrower range or use more points to resolve a narrow dip. Preset windows in MHz are 1.8–2.0, 3.5–3.8, 7.0–7.2, 10.1–10.15, 14.0–14.35, 18.068–18.168, 21.0–21.45, 24.89–24.99 and 28.0–29.7.

To try it in **Demo**, use **Wire comparison** and sweep 6.9–7.3 MHz with 401 points. Capture 20.0 m as the baseline and 19.9 m as modified. The simulated 40 m best match moves up by about 36 kHz.

## Device firmware

The optional historical patch in `hostscan.patch` adds the lossless USB command to base14.13 firmware sources. Studio detects supported commands at connection time.

With the extension, a bare `hostscan` returns `hostscan 1`. The desktop then probes `hostscan point`. A reply of `point 1` enables individual reads via `hostscan HZ`. The receiver tunes, settles, measures both channels and replies with one frequency and four float32 words. Each point takes one USB command round trip. The desktop suspends a running front-panel sweep during USB acquisition and requests resume on completion, cancellation or error. A panel already paused stays paused. A disconnected USB cable can prevent restoration. The previous extension uses segmented acquisition. For backward compatibility, `hostscan START STOP COUNT` accepts 2–64 points and returns each frequency followed by four eight-digit hexadecimal words holding the receiver's IEEE-754 float32 S11 and S21 real and imaginary components. This path bypasses the compressed trace buffers and the device's display calibration. It preserves the configured device sweep grid.

Original base14.7 through base14.11 support **Segmented USB compatibility** with the installed firmware. Firmware selection uses the hostscan protocol probe and the advertised USB acquisition commands. The version number is informational. A firmware bump with the same protocol does not require an app update. Changed command semantics or response formats still require validation. Select a running measurement mode on the instrument first. On base14.13, Studio pauses local sweeps during segmented acquisition and restores their previous state afterward. Firmware without the paused-read capability requires a running local sweep. Antenna scans default to S11 only using `settletest 4 0` with up to 501 points per segment (101 in a limited mode). Enable **Also measure S21** for two-channel reads of up to 17 samples per segment. S11-only CSV files have empty S21 fields. The receiver values bypass the compressed display buffers, but USB text rounds them to six decimal places. Changing the grid clears active instrument calibration. Save important calibration to a device slot before enabling this option. The application attempts to restore the starting grid after completion, cancellation or failure. Stock v1.0.5 is unsupported.

## Build

From this directory on Windows or macOS, with a current Rust toolchain and the platform C linker installed, run the following commands. macOS builds require the Xcode Command Line Tools. The Windows release has been exercised locally.

```sh
cargo test --locked
cargo run --release --locked
```

To reproduce the optional instrument image, apply `hostscan.patch` to the indicated firmware commit with `git apply` and use that repository's `tools/build.py` with STM32CubeF1 v1.8.0 and Arm GNU Toolchain 14.2.Rel1. The patch enables link-time optimization for USB, serial and filesystem glue to fit the flash slot. To verify the command in the linked ELF, add the firmware's `tools` directory to `PYTHONPATH`, install Unicorn and pyelftools, and run `python tests/test_firmware.py PATH_TO_ELF`.
