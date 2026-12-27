# Ally FrameGen Next (0.5.6 experimental)

Experimental MIT-licensed development fork based on [Ally FrameGen v0.4.4](https://github.com/sdil87/ally-fg) by SDil.

A new controller-first GPU settings panel, experimental bounded predictive mode, adaptive motion refinement, overload protection and better benchmark diagnostics. Existing capture-based NPU backend retained. No native FSR hook or new trained model is included yet.

**Source only. Not compiled or validated on actual Windows/NPU hardware.** See [DEVELOPMENT.md](DEVELOPMENT.md) for build, safety, runtime prerequisites and roadmap.

See [UPSTREAM_README.md](UPSTREAM_README.md) for the original documentation and [LICENSE](LICENSE) for attribution. The original screenshots are hosted in the upstream repository.

## Interface preview

![Illustrative interface mockup (not a hardware screenshot)](ui-preview.png)

## Windows test builds

Open the **Actions** tab and choose **Windows build and tests**. Download the **ally-fg-next-installer** artifact from a successful run, extract it and run the setup EXE. It includes the checksum-verified upstream XDNA 2 runtime pack. The upstream runtime-v1 pack includes the base motion model, not the optional block1 refinement model. Adaptive refinement remains unavailable without that matching optional model. The AMD NPU driver and Windows ML AMD execution provider must already be installed; Setup does not install drivers or alter Windows settings.

Setup installs per-user in LocalAppData and creates Start menu shortcuts, with an optional desktop shortcut. Launch starts with frame generation disabled in the tray; use View + R3 to enable, View + Menu for settings. Quit the original Ally FrameGen and disable its BOOT option before switching. Both versions use the same single-instance lock, but Next now uses a separate startup entry. Uninstall via Windows Settings; user-created configuration files are kept. The installer is unsigned.

The **ally-fg-next-windows** artifact remains available as a replacement executable for portable testing.

## Controller menu focus
Opening the menu requests normal Windows foreground focus; closing with B or View + Menu waits until the buttons are released before restoring the previous foreground window. Switching to another window closes the menu without stealing focus. The menu displays whether foreground focus was obtained. Windows can deny foreground activation, and games using background XInput can still receive input; this is not device-exclusive input capture. Use borderless windowed mode, or launch with `--no-menu-focus` if a game does not tolerate focus changes.

## Automatic Next update channel
From v0.5.3, the installed app checks the public Rage212/ally-fg experimental releases while frame generation is off (startup and every six hours idle), or right-click the tray icon and choose **Check for updates (Next channel)**. The updater compares numeric versions, validates the GitHub release asset SHA-256 and size, and asks before downloading/installing. It asks the running app to exit, runs the verified installer and restarts with FG off. No GitHub login/token is needed. Use `--no-update-check` to disable automatic checks. Only newer, published `next-vX.Y.Z` prereleases are eligible. Installers are unsigned; asset hashes establish integrity, not independent publisher authentication.

## Tile HUD and predictive diagnostics
The menu uses a two-column grid: D-pad moves, A changes, X goes to the previous multiplier, B closes. The three HUD tiles show captured FPS, successful overlay submissions (not displayed/unique FPS), and generated or predicted submissions per second. Prediction allows up to 90% of the measured interval, capped at 30ms. The flow must still match the latest captured frame, and scene cuts/static content fall back to raw. Split-screen now supports prediction; the right side is raw. The menu shows the dominant prediction rejection reason if no prediction succeeded. A local last-session-stats.json is written when the app exits normally; no diagnostic upload.

## 60-second comparison benchmark
Enable FG, choose a fixed multiplier (e.g. 3x), stay in the same scene and press View + X or use the tray Start/stop 60s benchmark. Repeat the same camera movement for both halves: 5s warm-up + 25s balanced, then 5s warm-up + 25s predictive. It holds the requested multiplier and motion refinement constant (predictive load protection may reduce actual presentation cadence), temporarily turns off split comparison and adaptive refinement, and restores preferences afterwards. A second View + X or opening settings cancels the run. The HUD shows phase and remaining seconds; after **BENCH REPORT SAVED**, right-click the tray icon and select **Open benchmark reports**. Share benchmark-latest.json manually if you want help. The game executable name and timing counters are local only (no screenshots, input recordings, uploads, TDP or measured power/latency).

## Motion stability (v0.5.6)
Predictive mode treats the chosen multiplier as a ceiling and drops to at most 2x when motion readiness consumes too much of the source interval. The capture loop checks more frequently in predictive mode, and the scheduler avoids catch-up bursts. Both warp paths attenuate unreliable motion; difficult regions can retain real-frame pixels instead of stretching. These are experimental heuristics, not a new model or a guarantee of improved image quality or power. For a 36–44 FPS game, test Balanced 2x first, uncapped, and compare to Predictive.
