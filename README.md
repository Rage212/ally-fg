# Ally FrameGen Next (0.5.0 experimental)

Experimental MIT-licensed development fork based on [Ally FrameGen v0.4.4](https://github.com/sdil87/ally-fg) by SDil.

A new controller-first GPU settings panel, experimental bounded predictive mode, adaptive motion refinement, overload protection and better benchmark diagnostics. Existing capture-based NPU backend retained. No native FSR hook or new trained model is included yet.

**Source only. Not compiled or validated on actual Windows/NPU hardware.** See [DEVELOPMENT.md](DEVELOPMENT.md) for build, safety, runtime prerequisites and roadmap.

See [UPSTREAM_README.md](UPSTREAM_README.md) for the original documentation and [LICENSE](LICENSE) for attribution. The original screenshots are hosted in the upstream repository.

## Interface preview

![Illustrative interface mockup (not a hardware screenshot)](ui-preview.png)

## Windows test builds

Open the **Actions** tab, choose **Windows build and tests**, and download the artifact from a successful run. It contains the replacement executable and checksums, not the upstream runtime. Follow DEVELOPMENT.md to test it using a copy of the matching upstream v0.4.4 runtime.
