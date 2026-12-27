# Third-Party Notices

Ally FrameGen incorporates or links against the following third-party open-source components:

## Runtime Components (distributed in release runtime packages)

1. **ONNX Runtime (`onnxruntime.dll`)**
   - Copyright (c) Microsoft Corporation. All rights reserved.
   - License: MIT License (`https://github.com/microsoft/onnxruntime/blob/main/LICENSE`)
   - Third-party notices: `https://github.com/microsoft/onnxruntime/blob/main/ThirdPartyNotices.txt`

2. **RIFE (Real-Time Intermediate Flow Estimation — Practical-RIFE v4.25 Lite)**
   - Copyright (c) 2020–2025 Zhewei Huang / Megvii Research (`https://github.com/hzwer/Practical-RIFE`)
   - License: MIT License (`https://github.com/hzwer/Practical-RIFE/blob/main/LICENSE`)

## Rust Crates (compiled into `ally_fg.exe`, see `Cargo.lock`)

- **`windows` (`windows-rs`)** — Copyright (c) Microsoft Corporation — Dual-licensed under MIT OR Apache-2.0 (`https://github.com/microsoft/windows-rs`)
- **`libloading`** — Copyright (c) Simonas Kazlauskas — ISC License (`https://github.com/nagisa/rust_libloading`)
- **`winresource`** (build-time only) — MIT License (`https://github.com/mxre/winres`)


- HUD atlas: DejaVu Sans Mono (generated raster glyphs); see assets/FONT-LICENSE.txt.
