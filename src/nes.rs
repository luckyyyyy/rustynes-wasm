// NES system integration: ties CPU, PPU, APU, Cartridge, Joypads together

use crate::apu::Apu;
use crate::cartridge::Cartridge;
use crate::cpu::{Cpu, CpuBus};
use crate::joypad::Joypad;
use crate::ppu::Ppu;

pub struct Nes {
    pub cpu: Cpu,
    pub ppu: Ppu,
    pub apu: Apu,
    pub cartridge: Cartridge,
    pub joypad1: Joypad,
    pub joypad2: Joypad,
    ram: [u8; 2048],

    // DMA
    dma_page: u8,
    dma_addr: u8,
    dma_data: u8,
    dma_transfer: bool,
    dma_dummy: bool,

    // Clock
    clock_count: u64,
}

struct NesBus<'a> {
    ppu: &'a mut Ppu,
    apu: &'a mut Apu,
    cartridge: &'a mut Cartridge,
    joypad1: &'a mut Joypad,
    joypad2: &'a mut Joypad,
    ram: &'a mut [u8; 2048],
    dma_page: &'a mut u8,
    dma_transfer: &'a mut bool,
    dma_dummy: &'a mut bool,
}

impl<'a> CpuBus for NesBus<'a> {
    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x0000..=0x1FFF => self.ram[(addr & 0x07FF) as usize],
            0x2000..=0x3FFF => {
                let reg = 0x2000 + (addr & 0x07);
                self.ppu.read_register(&*self.cartridge, reg)
            }
            0x4015 => self.apu.read_status(),
            0x4016 => self.joypad1.read(),
            0x4017 => self.joypad2.read(),
            0x4000..=0x4014 | 0x4018..=0x401F => 0, // Other APU/IO
            0x6000..=0xFFFF => self.cartridge.cpu_read(addr),
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, val: u8) {
        match addr {
            0x0000..=0x1FFF => {
                self.ram[(addr & 0x07FF) as usize] = val;
            }
            0x2000..=0x3FFF => {
                let reg = 0x2000 + (addr & 0x07);
                self.ppu.write_register(&mut *self.cartridge, reg, val);
            }
            0x4014 => {
                *self.dma_page = val;
                *self.dma_transfer = true;
                *self.dma_dummy = true;
            }
            0x4016 => {
                self.joypad1.write(val);
                self.joypad2.write(val);
            }
            0x4000..=0x4013 | 0x4015 | 0x4017 => {
                self.apu.write_register(addr, val);
            }
            0x6000..=0xFFFF => {
                self.cartridge.cpu_write(addr, val);
            }
            _ => {}
        }
    }
}

impl Nes {
    pub fn new(cartridge: Cartridge) -> Self {
        let mirror_mode = cartridge.mirror_mode;
        Nes {
            cpu: Cpu::new(),
            ppu: Ppu::new(mirror_mode),
            apu: Apu::new(),
            cartridge,
            joypad1: Joypad::new(),
            joypad2: Joypad::new(),
            ram: [0; 2048],
            dma_page: 0,
            dma_addr: 0,
            dma_data: 0,
            dma_transfer: false,
            dma_dummy: false,
            clock_count: 0,
        }
    }

    pub fn reset(&mut self) {
        let mut bus = NesBus {
            ppu: &mut self.ppu,
            apu: &mut self.apu,
            cartridge: &mut self.cartridge,
            joypad1: &mut self.joypad1,
            joypad2: &mut self.joypad2,
            ram: &mut self.ram,
            dma_page: &mut self.dma_page,
            dma_transfer: &mut self.dma_transfer,
            dma_dummy: &mut self.dma_dummy,
        };
        self.cpu.reset(&mut bus);
    }

    fn clock(&mut self) -> bool {
        // Sync mirror mode from cartridge (mapper may change it)
        self.ppu.mirror_mode = self.cartridge.mirror_mode;

        // PPU runs every cycle
        let frame_done = self.ppu.step(&self.cartridge);

        // Trigger MMC3 scanline counter at the right time
        if self.ppu.rendering_enabled() && self.ppu.scanline < 240 && self.ppu.cycle == 260 {
            self.cartridge.step_scanline();
        }

        // CPU runs every 3rd PPU cycle
        if self.clock_count % 3 == 0 {
            // APU step (runs at CPU rate)
            self.apu.step();

            // DMC DMA: feed byte to DMC when needed (stalls CPU ~4 cycles)
            if self.apu.dmc_needs_byte() {
                let addr = self.apu.dmc_read_address();
                let byte = match addr {
                    0x0000..=0x1FFF => self.ram[(addr & 0x07FF) as usize],
                    0x6000..=0xFFFF => self.cartridge.cpu_read(addr),
                    _ => 0,
                };
                self.apu.dmc_provide_byte(byte);
                // DMC DMA stalls CPU for ~4 cycles
                self.cpu.stall += 4;
            }

            if self.dma_transfer {
                self.handle_dma();
            } else {
                // Forward NMI/IRQ signals to CPU
                if self.ppu.nmi_triggered {
                    self.ppu.nmi_triggered = false;
                    self.cpu.nmi_pending = true;
                }
                if self.cartridge.irq_pending() {
                    self.cpu.irq_pending = true;
                    self.cartridge.clear_irq();
                }
                // APU frame counter and DMC can also assert IRQ
                if self.apu.irq_pending() {
                    self.cpu.irq_pending = true;
                }

                let mut bus = NesBus {
                    ppu: &mut self.ppu,
                    apu: &mut self.apu,
                    cartridge: &mut self.cartridge,
                    joypad1: &mut self.joypad1,
                    joypad2: &mut self.joypad2,
                    ram: &mut self.ram,
                    dma_page: &mut self.dma_page,
                    dma_transfer: &mut self.dma_transfer,
                    dma_dummy: &mut self.dma_dummy,
                };
                self.cpu.step(&mut bus);
            }
        }

        self.clock_count += 1;
        frame_done
    }

    fn handle_dma(&mut self) {
        if self.dma_dummy {
            // Wait for even cycle alignment
            if self.clock_count % 2 == 1 {
                self.dma_dummy = false;
            }
        } else {
            if self.clock_count % 2 == 0 {
                // Read cycle
                let addr = (self.dma_page as u16) << 8 | self.dma_addr as u16;
                self.dma_data = match addr {
                    0x0000..=0x1FFF => self.ram[(addr & 0x07FF) as usize],
                    0x6000..=0xFFFF => self.cartridge.cpu_read(addr),
                    _ => 0,
                };
            } else {
                // Write cycle
                self.ppu.oam[self.dma_addr as usize] = self.dma_data;
                self.dma_addr = self.dma_addr.wrapping_add(1);
                if self.dma_addr == 0 {
                    self.dma_transfer = false;
                }
            }
        }
    }

    pub fn step_frame(&mut self) {
        loop {
            let frame_done = self.clock();
            if frame_done {
                break;
            }
        }
    }

    pub fn get_frame_buffer(&self) -> &[u8] {
        &self.ppu.frame_buffer
    }

    pub fn take_audio_buffer(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.apu.audio_buffer)
    }
}
