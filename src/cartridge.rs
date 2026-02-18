// NES Cartridge / ROM loader and Mappers

use crate::ppu::MirrorMode;

pub struct Cartridge {
    pub prg_rom: Vec<u8>,
    pub chr_rom: Vec<u8>,
    pub chr_ram: Vec<u8>,
    pub prg_ram: Vec<u8>,
    pub mapper_id: u8,
    pub mirror_mode: MirrorMode,
    
    // Mapper state
    mapper_state: MapperState,
}

enum MapperState {
    Nrom,
    Mmc1 {
        shift_register: u8,
        shift_count: u8,
        control: u8,
        chr_bank0: u8,
        chr_bank1: u8,
        prg_bank: u8,
        prg_ram_enabled: bool,
    },
    UxRom {
        bank_select: u8,
    },
    Cnrom {
        bank_select: u8,
    },
    Mmc3 {
        bank_select: u8,
        bank_registers: [u8; 8],
        prg_ram_enabled: bool,
        irq_counter: u8,
        irq_reload: u8,
        irq_enabled: bool,
        irq_pending: bool,
        reload_flag: bool,
    },
}

impl Cartridge {
    pub fn from_ines(data: &[u8]) -> Result<Self, String> {
        // Verify header
        if data.len() < 16 || &data[0..4] != b"NES\x1A" {
            return Err("Invalid iNES header".to_string());
        }

        let prg_rom_size = data[4] as usize * 16384;
        let chr_rom_size = data[5] as usize * 8192;
        let flags6 = data[6];
        let flags7 = data[7];
        
        let mapper_id = (flags7 & 0xF0) | (flags6 >> 4);
        
        let mirror_mode = if flags6 & 0x08 != 0 {
            MirrorMode::FourScreen
        } else if flags6 & 0x01 != 0 {
            MirrorMode::Vertical
        } else {
            MirrorMode::Horizontal
        };

        let has_trainer = flags6 & 0x04 != 0;
        let prg_start = 16 + if has_trainer { 512 } else { 0 };
        let chr_start = prg_start + prg_rom_size;

        if data.len() < chr_start + chr_rom_size {
            return Err("ROM file too small".to_string());
        }

        let prg_rom = data[prg_start..prg_start + prg_rom_size].to_vec();
        
        let (chr_rom, chr_ram) = if chr_rom_size > 0 {
            (data[chr_start..chr_start + chr_rom_size].to_vec(), vec![])
        } else {
            (vec![], vec![0u8; 8192]) // CHR RAM
        };

        let mapper_state = match mapper_id {
            0 => MapperState::Nrom,
            1 => MapperState::Mmc1 {
                shift_register: 0x10,
                shift_count: 0,
                control: 0x0C,
                chr_bank0: 0,
                chr_bank1: 0,
                prg_bank: 0,
                prg_ram_enabled: false,
            },
            2 => MapperState::UxRom { bank_select: 0 },
            3 => MapperState::Cnrom { bank_select: 0 },
            4 => MapperState::Mmc3 {
                bank_select: 0,
                bank_registers: [0; 8],
                prg_ram_enabled: true,
                irq_counter: 0,
                irq_reload: 0,
                irq_enabled: false,
                irq_pending: false,
                reload_flag: false,
            },
            _ => return Err(format!("Unsupported mapper: {}", mapper_id)),
        };

        Ok(Cartridge {
            prg_rom,
            chr_rom,
            chr_ram,
            prg_ram: vec![0u8; 8192],
            mapper_id,
            mirror_mode,
            mapper_state,
        })
    }

    pub fn cpu_read(&self, addr: u16) -> u8 {
        match &self.mapper_state {
            MapperState::Nrom => self.nrom_cpu_read(addr),
            MapperState::Mmc1 { prg_bank, control, .. } => {
                self.mmc1_cpu_read(addr, *prg_bank, *control)
            }
            MapperState::UxRom { bank_select } => self.uxrom_cpu_read(addr, *bank_select),
            MapperState::Cnrom { .. } => self.nrom_cpu_read(addr),
            MapperState::Mmc3 { bank_registers, bank_select, prg_ram_enabled, .. } => {
                self.mmc3_cpu_read(addr, bank_registers, *bank_select, *prg_ram_enabled)
            }
        }
    }

    pub fn cpu_write(&mut self, addr: u16, val: u8) {
        match self.mapper_id {
            0 => {
                if (0x6000..=0x7FFF).contains(&addr) {
                    self.prg_ram[(addr - 0x6000) as usize] = val;
                }
            }
            1 => self.mmc1_cpu_write(addr, val),
            2 => {
                if addr >= 0x8000 {
                    self.mapper_state = MapperState::UxRom { bank_select: val & 0x0F };
                } else if (0x6000..=0x7FFF).contains(&addr) {
                    self.prg_ram[(addr - 0x6000) as usize] = val;
                }
            }
            3 => {
                if addr >= 0x8000 {
                    self.mapper_state = MapperState::Cnrom { bank_select: val & 0x03 };
                }
            }
            4 => self.mmc3_cpu_write(addr, val),
            _ => {}
        }
    }

    pub fn chr_read(&self, addr: u16) -> u8 {
        let addr = addr as usize;
        match &self.mapper_state {
            MapperState::Cnrom { bank_select } => {
                let offset = *bank_select as usize * 0x2000;
                if !self.chr_rom.is_empty() {
                    self.chr_rom[(offset + addr) % self.chr_rom.len()]
                } else {
                    self.chr_ram[addr % self.chr_ram.len()]
                }
            }
            MapperState::Mmc1 { chr_bank0, chr_bank1, control, .. } => {
                self.mmc1_chr_read(addr as u16, *chr_bank0, *chr_bank1, *control)
            }
            MapperState::Mmc3 { bank_registers, bank_select, .. } => {
                self.mmc3_chr_read(addr as u16, bank_registers, *bank_select)
            }
            _ => {
                if !self.chr_rom.is_empty() {
                    self.chr_rom[addr % self.chr_rom.len()]
                } else if !self.chr_ram.is_empty() {
                    self.chr_ram[addr % self.chr_ram.len()]
                } else {
                    0
                }
            }
        }
    }

    pub fn chr_write(&mut self, addr: u16, val: u8) {
        if !self.chr_ram.is_empty() {
            let addr = addr as usize;
            let len = self.chr_ram.len();
            self.chr_ram[addr % len] = val;
        }
    }

    pub fn irq_pending(&self) -> bool {
        match &self.mapper_state {
            MapperState::Mmc3 { irq_pending, .. } => *irq_pending,
            _ => false,
        }
    }

    pub fn clear_irq(&mut self) {
        if let MapperState::Mmc3 { irq_pending, .. } = &mut self.mapper_state {
            *irq_pending = false;
        }
    }

    pub fn step_scanline(&mut self) {
        if let MapperState::Mmc3 { irq_counter, irq_reload, irq_enabled, irq_pending, reload_flag, .. } = &mut self.mapper_state {
            if *irq_counter == 0 || *reload_flag {
                *irq_counter = *irq_reload;
                *reload_flag = false;
            } else {
                *irq_counter -= 1;
            }
            if *irq_counter == 0 && *irq_enabled {
                *irq_pending = true;
            }
        }
    }

    // === NROM (Mapper 0) ===
    fn nrom_cpu_read(&self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.prg_ram[(addr - 0x6000) as usize],
            0x8000..=0xFFFF => {
                let mapped = (addr - 0x8000) as usize % self.prg_rom.len();
                self.prg_rom[mapped]
            }
            _ => 0,
        }
    }

    // === MMC1 (Mapper 1) ===
    fn mmc1_cpu_read(&self, addr: u16, prg_bank: u8, control: u8) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.prg_ram[(addr - 0x6000) as usize],
            0x8000..=0xFFFF => {
                let prg_mode = (control >> 2) & 0x03;
                let bank = prg_bank as usize & 0x0F;
                let bank_count = self.prg_rom.len() / 0x4000;
                let last_bank = bank_count.saturating_sub(1);
                
                match prg_mode {
                    0 | 1 => {
                        // 32KB mode
                        let offset = (bank & 0xFE) * 0x4000 + (addr as usize - 0x8000);
                        self.prg_rom[offset % self.prg_rom.len()]
                    }
                    2 => {
                        // Fix first bank, switch second
                        if addr < 0xC000 {
                            self.prg_rom[(addr as usize - 0x8000) % self.prg_rom.len()]
                        } else {
                            let offset = bank * 0x4000 + (addr as usize - 0xC000);
                            self.prg_rom[offset % self.prg_rom.len()]
                        }
                    }
                    3 => {
                        // Switch first bank, fix last
                        if addr < 0xC000 {
                            let offset = bank * 0x4000 + (addr as usize - 0x8000);
                            self.prg_rom[offset % self.prg_rom.len()]
                        } else {
                            let offset = last_bank * 0x4000 + (addr as usize - 0xC000);
                            self.prg_rom[offset % self.prg_rom.len()]
                        }
                    }
                    _ => 0,
                }
            }
            _ => 0,
        }
    }

    fn mmc1_chr_read(&self, addr: u16, chr_bank0: u8, chr_bank1: u8, control: u8) -> u8 {
        let chr_mode = (control >> 4) & 1;
        let addr = addr as usize;
        
        if !self.chr_rom.is_empty() {
            let mapped = if chr_mode == 0 {
                // 8KB mode
                let bank = (chr_bank0 as usize & 0x1E) * 0x1000;
                bank + addr
            } else {
                // 4KB mode
                if addr < 0x1000 {
                    chr_bank0 as usize * 0x1000 + addr
                } else {
                    chr_bank1 as usize * 0x1000 + (addr - 0x1000)
                }
            };
            self.chr_rom[mapped % self.chr_rom.len()]
        } else {
            self.chr_ram[addr % self.chr_ram.len()]
        }
    }

    fn mmc1_cpu_write(&mut self, addr: u16, val: u8) {
        if (0x6000..=0x7FFF).contains(&addr) {
            self.prg_ram[(addr - 0x6000) as usize] = val;
            return;
        }
        
        if addr < 0x8000 {
            return;
        }

        if let MapperState::Mmc1 { shift_register, shift_count, control, chr_bank0, chr_bank1, prg_bank, prg_ram_enabled } = &mut self.mapper_state {
            if val & 0x80 != 0 {
                *shift_register = 0x10;
                *shift_count = 0;
                *control |= 0x0C;
                return;
            }

            *shift_register >>= 1;
            *shift_register |= (val & 1) << 4;
            *shift_count += 1;

            if *shift_count == 5 {
                let value = *shift_register;
                match addr {
                    0x8000..=0x9FFF => {
                        *control = value;
                        self.mirror_mode = match value & 0x03 {
                            0 => MirrorMode::SingleLower,
                            1 => MirrorMode::SingleUpper,
                            2 => MirrorMode::Vertical,
                            3 => MirrorMode::Horizontal,
                            _ => unreachable!(),
                        };
                    }
                    0xA000..=0xBFFF => *chr_bank0 = value,
                    0xC000..=0xDFFF => *chr_bank1 = value,
                    0xE000..=0xFFFF => {
                        *prg_bank = value & 0x0F;
                        *prg_ram_enabled = value & 0x10 == 0;
                    }
                    _ => {}
                }
                *shift_register = 0x10;
                *shift_count = 0;
            }
        }
    }

    // === UxROM (Mapper 2) ===
    fn uxrom_cpu_read(&self, addr: u16, bank_select: u8) -> u8 {
        match addr {
            0x8000..=0xBFFF => {
                let offset = bank_select as usize * 0x4000 + (addr as usize - 0x8000);
                self.prg_rom[offset % self.prg_rom.len()]
            }
            0xC000..=0xFFFF => {
                let last_bank = (self.prg_rom.len() / 0x4000).saturating_sub(1);
                let offset = last_bank * 0x4000 + (addr as usize - 0xC000);
                self.prg_rom[offset % self.prg_rom.len()]
            }
            _ => 0,
        }
    }

    // === MMC3 (Mapper 4) ===
    fn mmc3_cpu_read(&self, addr: u16, bank_registers: &[u8; 8], bank_select: u8, prg_ram_enabled: bool) -> u8 {
        match addr {
            0x6000..=0x7FFF => {
                if prg_ram_enabled {
                    self.prg_ram[(addr - 0x6000) as usize]
                } else {
                    0
                }
            }
            0x8000..=0xFFFF => {
                let prg_mode = (bank_select >> 6) & 1;
                let bank_count = self.prg_rom.len() / 0x2000;
                let last_bank = bank_count.saturating_sub(1);
                let second_last = bank_count.saturating_sub(2);
                
                let bank = match (addr, prg_mode) {
                    (0x8000..=0x9FFF, 0) => bank_registers[6] as usize & 0x3F,
                    (0x8000..=0x9FFF, _) => second_last,
                    (0xA000..=0xBFFF, _) => bank_registers[7] as usize & 0x3F,
                    (0xC000..=0xDFFF, 0) => second_last,
                    (0xC000..=0xDFFF, _) => bank_registers[6] as usize & 0x3F,
                    (0xE000..=0xFFFF, _) => last_bank,
                    _ => 0,
                };
                
                let offset = bank * 0x2000 + (addr as usize & 0x1FFF);
                self.prg_rom[offset % self.prg_rom.len()]
            }
            _ => 0,
        }
    }

    fn mmc3_chr_read(&self, addr: u16, bank_registers: &[u8; 8], bank_select: u8) -> u8 {
        let chr_mode = (bank_select >> 7) & 1;
        let addr_usize = addr as usize;
        
        let bank = match (addr, chr_mode) {
            (0x0000..=0x03FF, 0) => (bank_registers[0] & 0xFE) as usize,
            (0x0400..=0x07FF, 0) => (bank_registers[0] | 1) as usize,
            (0x0800..=0x0BFF, 0) => (bank_registers[1] & 0xFE) as usize,
            (0x0C00..=0x0FFF, 0) => (bank_registers[1] | 1) as usize,
            (0x1000..=0x13FF, 0) => bank_registers[2] as usize,
            (0x1400..=0x17FF, 0) => bank_registers[3] as usize,
            (0x1800..=0x1BFF, 0) => bank_registers[4] as usize,
            (0x1C00..=0x1FFF, 0) => bank_registers[5] as usize,
            // Inverted mode
            (0x0000..=0x03FF, _) => bank_registers[2] as usize,
            (0x0400..=0x07FF, _) => bank_registers[3] as usize,
            (0x0800..=0x0BFF, _) => bank_registers[4] as usize,
            (0x0C00..=0x0FFF, _) => bank_registers[5] as usize,
            (0x1000..=0x13FF, _) => (bank_registers[0] & 0xFE) as usize,
            (0x1400..=0x17FF, _) => (bank_registers[0] | 1) as usize,
            (0x1800..=0x1BFF, _) => (bank_registers[1] & 0xFE) as usize,
            (0x1C00..=0x1FFF, _) => (bank_registers[1] | 1) as usize,
            _ => 0,
        };

        let offset = bank * 0x400 + (addr_usize & 0x3FF);
        if !self.chr_rom.is_empty() {
            self.chr_rom[offset % self.chr_rom.len()]
        } else {
            self.chr_ram[offset % self.chr_ram.len()]
        }
    }

    fn mmc3_cpu_write(&mut self, addr: u16, val: u8) {
        if (0x6000..=0x7FFF).contains(&addr) {
            self.prg_ram[(addr - 0x6000) as usize] = val;
            return;
        }

        if addr < 0x8000 {
            return;
        }

        if let MapperState::Mmc3 { bank_select, bank_registers, prg_ram_enabled, irq_reload, irq_enabled, irq_pending, reload_flag, .. } = &mut self.mapper_state {
            let even = addr & 1 == 0;
            match addr {
                0x8000..=0x9FFF => {
                    if even {
                        *bank_select = val;
                    } else {
                        let reg = (*bank_select & 0x07) as usize;
                        bank_registers[reg] = val;
                    }
                }
                0xA000..=0xBFFF => {
                    if even {
                        self.mirror_mode = if val & 1 == 0 {
                            MirrorMode::Vertical
                        } else {
                            MirrorMode::Horizontal
                        };
                    } else {
                        *prg_ram_enabled = val & 0x80 != 0;
                    }
                }
                0xC000..=0xDFFF => {
                    if even {
                        *irq_reload = val;
                    } else {
                        *reload_flag = true;
                    }
                }
                0xE000..=0xFFFF => {
                    if even {
                        *irq_enabled = false;
                        *irq_pending = false;
                    } else {
                        *irq_enabled = true;
                    }
                }
                _ => {}
            }
        }
    }
}
