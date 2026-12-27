# Ally FrameGen Next — development snapshot

Based on sdil87/ally-fg 0.4.4, commit 6508f16a64cc3a725286e91a7c7fcf1a0887f45e. MIT upstream attribution is retained. This is an experimental development branch of Rage212/ally-fg. Experimental v0.5.6.

## Implemented in this source
- New GPU-rendered, antialiased font HUD with eight controller rows, dark card styling, explicit labels and live capture/submission counters.
- Low Latency / Predict: no intentional interpolation hold in steady-state mode; uses only a recent matching pair, a half-source-frame prediction limit, existing GPU disocclusion/HUD checks, and latest-real-frame fallback. This can produce fewer synthetic frames and may jitter. Default OFF.
- Motion quality: FAST (block0), REFINE (existing optional block1) or ADAPTIVE (switches block1 with measured pipeline headroom and hysteresis). Unavailable if the matching optional model is missing. This does not create new model resolutions.
- Adaptive output overload guard; fixed 2x/3x/4x remain selectable.
- Fixed --mult 4, closes blocked NPU output receiver before joining at shutdown.
- JSON diagnostic output includes recent motion worker p95, submitted FPS, present errors, and average source age. Source age is not input-to-photon latency; CPU submission timing is not GPU execution time.
- Windows CI and policy/shader unit tests; not executed in this Linux environment.

## Build / test on Windows
Install Rust with MSVC build tools, then run:
```powershell
cargo test --locked
cargo build --release --locked
```
Copy the new ally_fg.exe into a **copy** of the upstream v0.4.4 runtime directory; keep the matched ONNX model and runtime DLLs from that release. Do not mix versions. Back up original files. This source package contains no proprietary/precompiled NPU model or executable. View + Menu opens the new panel; D-pad navigates, A changes, B closes. View + R3 toggles FG.

Optional diagnostic run:
```powershell
.\target\release\ally_fg.exe --duration 60 --mult 4 --stats baseline.json
.\target\release\ally_fg.exe --duration 60 --mult 4 --low-latency --stats predictive.json
```
Run from a directory where compatible runtime files sit alongside the executable (or copy the exe into the runtime folder first). Disable other frame generation. Compare identical gameplay at stable 13W/17W/25W, 900p/1080p, fixed camera movement, same render settings. Use PresentMon on the game and overlay separately and external high-speed input-to-photon measurement; overlays may submit more frames than display actually shows.

## Native FSR mode — not implemented
Existing app uses D3D11 Desktop Duplication; native FSR requires a distinct in-process D3D12 backend. No external capture in this mode. Build an authorized offline FSR SDK sample first:
1. Capture API descriptors at ffxConfigure (HUDLessColor, callback, frame ID), ffxDispatch prepare (motionVectors, depth, scale, jitter, reset), and frame generation dispatch (presentColor, output target). Respect resource lifetimes, queue ownership and barriers.
2. Downsample validated color/geometry buffers to a fixed shape, pack an NPU tensor and dispatch a trained flow residual network. Preserve D3D12 synchronization; no proven VitisAI zero-copy interop. Existing RIFE expects color only, so depth and motion input need model modification/training rather than silently feeding wrong tensors.
3. Return compact flow/confidence to GPU; reconstruction and HUD composition at full output size using swapchain pacing. Native FSR 3.1 stock path is 2x; supporting 3x/4x means owning additional output surfaces and scheduling/pruning presents, not simply setting numGeneratedFrames to 3.
4. Support resets, scene cuts, resize, HDR, multiple context lifetimes, correct UI composition and fallback to original FSR. Start only with explicitly supported single-player titles. Never use mods with protected multiplayer.
References: https://gpuopen.com/manuals/fsr_sdk/techniques/frame-interpolation-api/ ; https://github.com/OptiScaler/OptiScaler

## Remaining experiments
- New fixed-resolution models (256x144, 512x288, 640x384): train/export and benchmark; require compatible precompiled EP contexts. No fake UI options before they work.
- Test BF16 GridSample, Conv, Resize, DepthToSpace and assignments with VitisAI EP report (the current documented operator support is not a guarantee for every shape). Combine encode/block0, compare host copies and preallocated ORT outputs; preserve temporal feature cache. No verified direct GPU-to-NPU zero-copy.
- Move CPU bilinear warp/refinement graph to NPU if all ops compile, measure p95 and power at same real FPS. Do not replace working backend without evidence.
- Add reliable API-level telemetry, physical testing and WinHanced integration once backend stable.

## Installer package

Build and smoke-test using `installer/build-installer.ps1` on Windows after compiling the release executable. Requires Inno Setup 6. The script pins the upstream runtime SHA-256 and validates the extracted model files, then builds a per-user installer and exercises silent install, upgrade and uninstall without launching the NPU application. The startup value `Ally_FG_Next` is isolated from original Ally FrameGen. No driver installation or elevation is performed.

## Controller focus verification
On the Ally, open the overlay in a borderless single-player game, ensure menu foreground status appears, tap D-pad/A, close by releasing B, verify prior focus and no repeated action. Repeat with View + Menu, keyboard, inactive FG, Alt-Tab, controller disconnect, exit and a game that reads background XInput (expected limitation). No system driver, device hiding, injection, thread attachment or anti-cheat bypass is used.

## Update release process
Windows CI publishes a uniquely versioned prerelease only after Rust/shader, updater and installer smoke tests pass. Never reuse a released version. Updater self-test uses local fixtures (version sorting, incorrect URLs and hashes, draft releases and downgrade rejection); GUI prompt/actual update handoff need handheld testing. Updater PowerShell execution policy is scoped to its child process; no global security settings are changed.

## Prediction v0.5.4
The prior half-frame bound could reject current motion estimates before they could be presented (e.g. 12.5ms at 40 FPS). Widened to 90% of one interval capped at 30ms. This trades more extrapolation risk for coverage, not guaranteed reduced latency. Still rejects stale frame IDs, scene cuts/static motion, nonfinite data and incorrect intervals. HUD distinguishes output submissions from predicted/warped submissions; physical displayed FPS and latency require hardware measurement. Compare identical 30/40/60 FPS motion at 17W, capture stats, and compare distortion in split-screen.

## Local paired benchmark
The UI benchmark measures two equal 25s periods separated by 5s warmups, tracking captured/submitted/generated/raw repeats, prediction rejection counts, accepted motion-worker timing, CPU-side flow-ready age, source age and successful submission gaps. Reported p50/p95/p99 are not scan-out timing or input latency. No measurement of TDP or NPU utilization is implied. Keep the gameplay path and render settings identical and manually record TDP, base cap and game version. Run the comparison more than once to reduce order bias. No automatic upload.

## v0.5.6 motion stability
Cyberpunk v0.5.5 report showed ~19 ms median flow-ready age against ~29 ms source cadence, 18 predicted submissions/s and 1,262 repeated raw submissions in 25 s. Predictive load guard uses 55%/42% hysteresis to cap output to 2x, without limiting the game. Shorter capture waits, no catch-up bursts, and motion-confidence shader fallbacks aim to reduce choppy or rubber-sheet motion. Benchmark multiplier is the requested ceiling, not necessarily the effective rate. Shader fallbacks can increase raw-looking pixels or introduce local discontinuities. Hardware A/B and actual display/latency/power measurements remain required.
