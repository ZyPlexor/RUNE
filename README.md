# RUNE — Local AI Assistant

🇺🇸 [**English**](./README.md) | 🇪🇸 [**Español**](./README.es.md)

RUNE is a 100% local AI assistant for Windows, written in Rust with a Vulkan-accelerated ggml/llama-cpp engine and an eframe/egui pixel-art interface. It runs entirely on your machine — no cloud, no telemetry, no external dependencies beyond your GPU.

[![Rust](https://img.shields.io/badge/rust-1.85+-orange?logo=rust)](https://www.rust-lang.org/)
[![Vulkan](https://img.shields.io/badge/Vulkan-1.3-blue?logo=vulkan)](https://www.vulkan.org/)
[![egui](https://img.shields.io/badge/egui-0.31-purple)](https://github.com/emilk/egui)
[![llama-cpp](https://img.shields.io/badge/llama--cpp-2-green)](https://github.com/ggerganov/llama.cpp)
[![Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](./LICENSE)
[![Windows](https://img.shields.io/badge/platform-Windows%2011-blue?logo=windows)](https://www.microsoft.com/windows)

## Fine-tuned GGUFs and manifests (new local build)

RUNE supports GGUFs exported by [finetune_rune_colab.ipynb](scripts/finetune_rune_colab.ipynb). When a model is missing, it resolves the profile's official repository to a Git revision and retrieves `rune-alpha.manifest.json` or `rune-pro.manifest.json` and the weights from that same revision. Profile, filename, supported architecture, size and SHA-256 are checked. Only a manifest HTTP 404 allows the legacy pinned size/hash fallback; invalid manifests and network errors never disable verification. Trust comes from the official repository and HTTPS, not an independent manifest signature.

- **Existing weights:** never replaced automatically. Use [actualizar_modelo_local.ps1](scripts/actualizar_modelo_local.ps1) with RUNE closed for a backed-up replacement. That script does not update the executable.
- **Actual architecture:** reads GGUF `general.architecture`. CPU/RAM expert overrides apply only to MoE models, not dense PRO. Supported: `qwen3`, `qwen35`, `qwen35moe`.
- **Initial context:** RUNE ALPHA uses 204800 tokens (200K) and RUNE PRO 131072 (128K), always bounded by the GGUF. The UI shows the loaded settings; it does not claim 128K for a model that declares less. Training at 4096 does not establish long-context quality.
- **Optional settings:** `RUNE_CONTEXT_TOKENS` (2048 up to native context, maximum 262144) and `RUNE_GPU_LAYERS` (0–999, default 99 requested). These are requests, not a guarantee of VRAM fit. Restart RUNE after changes.
- **Distribution:** build and install this client/installer once. Future manifest-published hashes require no per-model rebuild. Old clients still use fixed hashes and must be updated. These changes are not automatically published.

Example with fewer GPU layers, from the repository root:

```powershell
$env:RUNE_GPU_LAYERS = '16'; .\target\release\rune.exe
```

## Features

- **100% local** — the model runs on your hardware; nothing leaves your machine.
- **Vulkan GPU inference** (AMD / NVIDIA / Intel) via llama-cpp-2; 99 layers requested by default, configurable for the model and available VRAM.
- **Dual model profiles `[ ALPHA | PRO ]`** — switch from the pixel-art toggle in the Core panel:
  - **RUNE ALPHA** (`models/rune-alpha.gguf`): original or fine-tuned, default 200K context (`RUNE ALPHA · 200K`), Q4_0 KV cache, batch 512.
  - **RUNE PRO** (`models/rune-pro.gguf`): legacy MoE or fine-tuned dense model, default 128K context (`RUNE PRO · 128K`), Q4_0 KV cache, batch 512. CPU/RAM expert overrides and physical-core thread settings apply only to actual MoE GGUFs.
- **Heavy-model warning** — selecting RUNE PRO before its model is downloaded shows a bilingual amber/red pixel-art warning panel with the real requirements; the download only starts after you confirm.
- **Natural identity** — the system prompt adapts to the active profile (RUNE ALPHA or RUNE PRO). The model answers naturally without repeating its name in every message, and only introduces itself when asked; identity is protected with `logit_bias`.
- **Pixel-art UI** — six-frame animated cosmic-cat mascot, VA-11 Hall-A style cabina, pixel frames and dithered starfield background.
- **Bilingual interface** — runtime `[ ES | EN ]` toggle in the HUD and installer; localized system prompts and labels.
- **Custom installer** — `RUNE-Setup.exe` with a 3-step flow (Configure → Installing → Complete), Start menu + desktop shortcuts, portable-friendly layout.
- **Portable by design** — all data (memory, logs, cargo cache, assets, workspace) stays inside the executable's directory using relative paths; nothing is written to `C:\`.

## Requirements (Steam-style)

### RUNE ALPHA (default, ~2.9 GB download)

| Component | Minimum | Recommended |
|-----------|---------|-------------|
| OS | Windows 10 / 11 (64-bit) | Windows 11 (64-bit) |
| RAM | 8 GB | 16–32 GB |
| GPU | Vulkan 1.1 capable, 4 GB VRAM | Vulkan 1.3, 8 GB VRAM (NVIDIA RTX / AMD Radeon / Intel Arc) |
| Disk | 4 GB free | 6 GB free (model + installer) |
| CPU | x86-64, 4 cores | x86-64, 8+ cores |

### Legacy MoE PRO — estimates, not measurements for dense PRO

The figures below refer to the historical ~16.9 GB weights, not the notebook's fine-tuned GGUFs. Size, context and memory depend on the version; 8 GB VRAM does not guarantee loading or inference. The published manifest determines the actual download size.

> ⚠ **WARNING — HEAVY MODEL (~17 GB):** RUNE PRO requires at least **24–32 GB RAM**, an **8 GB VRAM Vulkan GPU**, and **~22 GB of free disk space**.

| Component | Minimum | Recommended |
|-----------|---------|-------------|
| OS | Windows 10 / 11 (64-bit) | Windows 11 (64-bit) |
| RAM | 24 GB | 32 GB |
| GPU | Vulkan 1.1+ capable, 8 GB VRAM (attention and KV cache) | Vulkan 1.3, 8 GB+ VRAM |
| Disk | ~22 GB free | ~24 GB free |
| CPU | x86-64, 8 cores (MoE experts run on CPU/RAM) | x86-64, 8+ physical cores |

RUNE PRO keeps the attention layers and KV cache on the GPU and offloads the mixture-of-experts tensors (`.*_exps.*`) to system RAM using `tensor_buft_overrides` (`add_cpu_moe_override` in llama-cpp-2). It is a much heavier model than RUNE ALPHA.

## Installation

### Option 1: Installer (recommended)

Download `RUNE-Setup.exe` from the [Releases](../../releases) page, run it, and follow the 3 steps:

1. **Configure** — choose install folder (default: `%LOCALAPPDATA%\Programs\RUNE`) and language (ES/EN).
2. **Installing** — extracts `rune.exe` and creates Start menu + desktop shortcuts.
3. **Complete** — launch RUNE from the shortcut.

### Option 2: From source

```bash
# Clone the repo
git clone https://github.com/your-org/RUNE.git
cd RUNE

# Set up the local Vulkan SDK path expected by compilar.ps1
# (adjust .tools\vulkan-sdk to your installation)

# Build
.\compilar.ps1

# The binary appears at target/release/rune.exe
# The installer appears at target/release/RUNE-Setup.exe and is copied to dist\
```

## First launch

1. Run `rune.exe` (or the Start menu shortcut). RUNE starts with the **ALPHA** profile and, if `models/rune-alpha.gguf` is missing, starts downloading it automatically.
2. Use the pixel-art `[ ALPHA | PRO ]` toggle in the Core panel to switch profiles.
3. Selecting **PRO** without `models/rune-pro.gguf` shows the heavy-model warning panel; confirm with `[ Continue download ]` to start the ~17 GB download, or select a local GGUF with `[ Choose GGUF ]`.
4. Toggle the interface language with `[ ES | EN ]` in the top HUD.

## Project layout

```
RUNE/
├── Cargo.toml              # Rust manifest (rune.exe)
├── Cargo.lock
├── build.rs                # Embeds assets/rune.ico as the Windows icon
├── compilar.ps1            # Build script (sets CARGO_HOME, VULKAN_SDK, etc.)
├── src/                    # Application source
│   ├── main.rs
│   ├── config.rs           # Profiles, engine constants, runtime paths, system prompt
│   ├── brain.rs            # Inference engine thread (ALPHA / PRO profiles)
│   ├── tools.rs            # Local tool execution
│   ├── ui.rs               # eframe/egui pixel-art interface, [ ALPHA | PRO ] switch
│   └── model_setup.rs      # GGUF download / local selection per profile
├── scripts/                # GGUF branding helper scripts
│   ├── brand_rune_pro.py   # Safe header-only RUNE PRO metadata rewrite + verification
│   └── brand_rune_pro.ps1  # PowerShell wrapper
├── installer/              # RUNE-Setup.exe source (separate crate)
│   ├── Cargo.toml
│   ├── build.rs
│   └── src/main.rs
├── assets/                 # logo.png, cat sprites, rune.ico (generated by build.rs)
├── models/                 # rune-alpha.gguf / rune-pro.gguf (excluded from git)
├── data/                   # Persistent memory (excluded from git)
├── logs/                   # Engine logs (excluded from git)
├── workspace/              # User working directory (excluded from git)
├── LICENSE                 # Apache 2.0
├── NOTICE                  # Third-party attributions
├── README.md               # This file (English)
└── README.es.md            # Versión en español
```

## License

RUNE is licensed under the Apache License 2.0. See [`LICENSE`](./LICENSE) and [`NOTICE`](./NOTICE) for third-party attributions (Qwen / Alibaba Cloud base models for RUNE ALPHA and RUNE PRO, Unsloth quantization).

## Contributing

Pull requests are welcome. Please open an issue first to discuss major changes.

## Disclaimer

RUNE is a local reasoning and coding assistant. It may produce incorrect or incomplete information. Always verify critical outputs. The authors are not responsible for how the software is used.
