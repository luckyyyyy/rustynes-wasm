# RustyNES-WASM

A cycle-stepping NES (Nintendo Entertainment System) emulator written from scratch in Rust, compiled to WebAssembly, and playable directly in the browser.

![Rust](https://img.shields.io/badge/Rust-000000?style=flat&logo=rust&logoColor=white)
![WebAssembly](https://img.shields.io/badge/WebAssembly-654FF0?style=flat&logo=webassembly&logoColor=white)
![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)

## Features

### CPU — MOS 6502
- All 151 official opcodes + common unofficial opcodes (LAX, SAX, DCP, ISB, SLO, RLA, SRE, RRA, NOPs)
- Instruction-level emulation with accurate cycle counting
- Stall counter for multi-cycle instruction timing
- Page-crossing cycle penalties
- Indirect JMP page-boundary hardware bug emulation
- NMI / IRQ handling with correct mutual exclusion

### PPU — 2C02 Picture Processing Unit
- Scanline-accurate renderer (262 scanlines × 341 cycles)
- Background rendering via tile shift register
- Sprite evaluation (8 per scanline, overflow detection)
- 8×8 and 8×16 sprite modes with H/V flip
- Priority multiplexer (BG/sprite priority, sprite zero hit)
- Full scroll register emulation (v/t/x/w)
- Correct nametable mirroring (Horizontal / Vertical / Single-screen / Four-screen)
- Odd-frame skip (pre-render line shortened on odd frames)
- PPUSTATUS read race condition handling near VBlank edge

### APU — Audio Processing Unit
- **Pulse 1 & 2** — duty cycle, envelope, sweep unit
- **Triangle** — linear counter, 32-step sequencer
- **Noise** — 15-bit LFSR, short/long mode, envelope
- **DMC** — delta modulation channel with DMA sample fetch
- 4-step / 5-step frame counter with IRQ support
- Non-linear mixer (nesdev wiki formula)
- High-pass / low-pass audio filters
- 44.1 kHz PCM output → Web Audio API playback

### Mappers
| # | Name | Description |
|---|------|-------------|
| 0 | NROM | 16K/32K PRG, fixed CHR |
| 1 | MMC1 (SxROM) | Shift register, bank switching, 4 mirror modes |
| 2 | UxROM | Switchable 16K PRG lower + fixed upper |
| 3 | CNROM | CHR bank switching |
| 4 | MMC3 (TxROM) | 8 bank registers, scanline counter IRQ |

### Other
- **iNES ROM format** parser (with trainer support)
- **Two-player input** — full joypad 1 + joypad 2 support
- **OAM DMA** with even-cycle alignment
- **DMC DMA** with CPU stall

## Architecture

```
┌─────────────────────────────────────────────────┐
│                    Browser                       │
│  ┌───────────┐  ┌──────────┐  ┌──────────────┐  │
│  │  Canvas    │  │ Keyboard │  │  Web Audio   │  │
│  │  256×240   │  │  Input   │  │  AudioCtx    │  │
│  └─────▲─────┘  └────┬─────┘  └──────▲───────┘  │
│        │              │               │          │
│  ══════╪══════ WASM Boundary ═════════╪══════    │
│        │              │               │          │
│  ┌─────┴──────────────┴───────────────┴───────┐  │
│  │                  lib.rs                     │  │
│  │               (wasm-bindgen)                │  │
│  └─────────────────────┬──────────────────────┘  │
│                        │                         │
│  ┌─────────────────────▼──────────────────────┐  │
│  │                  nes.rs                     │  │
│  │            (System Bus + Clock)             │  │
│  ├───────┬────────┬────────┬─────────┬────────┤  │
│  │ cpu.rs│ ppu.rs │ apu.rs │cartridge│joypad  │  │
│  │ 6502  │ 2C02   │ Audio  │ Mappers │ ×2     │  │
│  │1811 L │ 743 L  │ 880 L  │ 483 L   │ 41 L  │  │
│  └───────┴────────┴────────┴─────────┴────────┘  │
└─────────────────────────────────────────────────┘
              ~4,300 lines of Rust
```

## Getting Started

### Prerequisites

- [Rust](https://rustup.rs/) (stable)
- [wasm-pack](https://rustwasm.github.io/wasm-pack/installer/) (≥ 0.13)
- A local HTTP server (Python, Node, etc.)

### Build

```bash
# Clone the repository
git clone https://github.com/luckyyyyy/rustynes-wasm.git
cd rustynes-wasm

# Build WASM package
wasm-pack build --target web --out-dir www/pkg

# Serve locally
cd www
python3 -m http.server 8080
```

Then open **http://localhost:8080** in your browser and load a `.nes` ROM file.

## Controls

### Player 1

| NES Button | Keyboard |
|------------|----------|
| D-Pad      | Arrow keys |
| A          | Z |
| B          | X |
| Start      | Enter |
| Select     | Shift |

### Player 2

| NES Button | Keyboard |
|------------|----------|
| D-Pad      | W / A / S / D |
| A          | J |
| B          | K |
| Start      | U |
| Select     | I |

## Screenshots

> Load any `.nes` ROM to play. The emulator supports Mapper 0–4 which covers a large portion of the NES library including Super Mario Bros., The Legend of Zelda, Mega Man 2, Contra, and many more.

## Technical Details

- **CPU:PPU ratio** — 1:3 (CPU ticks every 3rd PPU cycle)
- **Audio sample rate** — 44,100 Hz, mono
- **Frame buffer** — 256×240 RGBA, rendered to HTML Canvas at 512×480 with nearest-neighbor scaling
- **Audio output** — PCM float32 via `AudioBufferSourceNode`
- **Build output** — optimized with `opt-level = 3` and LTO

## Project Structure

```
├── Cargo.toml          # Rust project config
├── src/
│   ├── lib.rs          # WASM entry point (wasm-bindgen)
│   ├── nes.rs          # System bus, clock, DMA
│   ├── cpu.rs          # 6502 CPU (all opcodes)
│   ├── ppu.rs          # Picture Processing Unit
│   ├── apu.rs          # Audio Processing Unit
│   ├── cartridge.rs    # iNES parser + Mappers 0-4
│   └── joypad.rs       # Controller input
└── www/
    ├── index.html      # Frontend (Canvas + Web Audio)
    └── pkg/            # Generated WASM output
```

## References

- [NESDev Wiki](https://www.nesdev.org/wiki/) — the authoritative NES hardware reference
- [6502 Instruction Set](https://www.masswerk.at/6502/6502_instruction_set.html)
- [Nesdev APU Reference](https://www.nesdev.org/wiki/APU)

## License

[MIT](LICENSE)
