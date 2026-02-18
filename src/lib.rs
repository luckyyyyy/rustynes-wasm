use wasm_bindgen::prelude::*;

mod apu;
mod cartridge;
mod cpu;
mod joypad;
mod nes;
mod ppu;

use crate::cartridge::Cartridge;
use crate::nes::Nes;

#[wasm_bindgen]
pub struct WasmNes {
    nes: Nes,
    // Persistent audio buffer to return pointer to JS
    audio_out: Vec<f32>,
}

#[wasm_bindgen]
impl WasmNes {
    #[wasm_bindgen(constructor)]
    pub fn new(rom_data: &[u8]) -> Result<WasmNes, JsValue> {
        let cartridge = Cartridge::from_ines(rom_data).map_err(|e| JsValue::from_str(&e))?;
        let mut nes = Nes::new(cartridge);
        nes.reset();
        Ok(WasmNes {
            nes,
            audio_out: Vec::new(),
        })
    }

    pub fn step_frame(&mut self) {
        self.nes.step_frame();
    }

    pub fn frame_buffer_ptr(&self) -> *const u8 {
        self.nes.get_frame_buffer().as_ptr()
    }

    pub fn frame_buffer_len(&self) -> usize {
        self.nes.get_frame_buffer().len()
    }

    /// Get pointer to audio sample buffer (f32 PCM samples at 44100 Hz)
    pub fn audio_buffer_ptr(&self) -> *const f32 {
        self.audio_out.as_ptr()
    }

    /// Get number of audio samples available
    pub fn audio_buffer_len(&self) -> usize {
        self.audio_out.len()
    }

    /// Drain the APU's audio buffer into our persistent buffer for JS access
    pub fn drain_audio(&mut self) {
        self.audio_out = self.nes.take_audio_buffer();
    }

    /// Set button state for joypad 1
    /// button: 0=A, 1=B, 2=Select, 3=Start, 4=Up, 5=Down, 6=Left, 7=Right
    pub fn set_button(&mut self, button: u8, pressed: bool) {
        if button < 8 {
            self.nes.joypad1.set_button(button as usize, pressed);
        }
    }

    /// Set button state for joypad 2
    /// button: 0=A, 1=B, 2=Select, 3=Start, 4=Up, 5=Down, 6=Left, 7=Right
    pub fn set_button_p2(&mut self, button: u8, pressed: bool) {
        if button < 8 {
            self.nes.joypad2.set_button(button as usize, pressed);
        }
    }

    pub fn reset(&mut self) {
        self.nes.reset();
    }
}
