// NES PPU (Picture Processing Unit)

use crate::cartridge::Cartridge;

#[derive(Clone, Copy, PartialEq)]
pub enum MirrorMode {
    Horizontal,
    Vertical,
    SingleLower,
    SingleUpper,
    FourScreen,
}

// 2C02 system palette (64 colors, RGB)
const SYSTEM_PALETTE: [(u8, u8, u8); 64] = [
    (84, 84, 84),
    (0, 30, 116),
    (8, 16, 144),
    (48, 0, 136),
    (68, 0, 100),
    (92, 0, 48),
    (84, 4, 0),
    (60, 24, 0),
    (32, 42, 0),
    (8, 58, 0),
    (0, 64, 0),
    (0, 60, 0),
    (0, 50, 60),
    (0, 0, 0),
    (0, 0, 0),
    (0, 0, 0),
    (152, 150, 152),
    (8, 76, 196),
    (48, 50, 236),
    (92, 30, 228),
    (136, 20, 176),
    (160, 20, 100),
    (152, 34, 32),
    (120, 60, 0),
    (84, 90, 0),
    (40, 114, 0),
    (8, 124, 0),
    (0, 118, 40),
    (0, 102, 120),
    (0, 0, 0),
    (0, 0, 0),
    (0, 0, 0),
    (236, 238, 236),
    (76, 154, 236),
    (120, 124, 236),
    (176, 98, 236),
    (228, 84, 236),
    (236, 88, 180),
    (236, 106, 100),
    (212, 136, 32),
    (160, 170, 0),
    (116, 196, 0),
    (76, 208, 32),
    (56, 204, 108),
    (56, 180, 204),
    (60, 60, 60),
    (0, 0, 0),
    (0, 0, 0),
    (236, 238, 236),
    (168, 204, 236),
    (188, 188, 236),
    (212, 178, 236),
    (236, 174, 236),
    (236, 174, 212),
    (236, 180, 176),
    (228, 196, 144),
    (204, 210, 120),
    (180, 222, 120),
    (168, 226, 144),
    (152, 226, 180),
    (160, 214, 228),
    (160, 162, 160),
    (0, 0, 0),
    (0, 0, 0),
];

pub struct Ppu {
    pub cycle: u16,
    pub scanline: u16,
    pub frame: u64,

    // PPU registers
    pub ctrl: u8,     // $2000 PPUCTRL
    pub mask: u8,     // $2001 PPUMASK
    pub oam_addr: u8, // $2003 OAMADDR

    // Internal registers
    pub v: u16,  // Current VRAM address (15 bits)
    pub t: u16,  // Temporary VRAM address (15 bits)
    pub x: u8,   // Fine X scroll (3 bits)
    pub w: bool, // Write toggle

    // NMI
    pub nmi_occurred: bool,
    pub nmi_output: bool,
    pub nmi_triggered: bool,
    pub nmi_suppress: bool,

    // Odd frame flag for odd-frame skip
    pub odd_frame: bool,

    // Sprite
    pub sprite_zero_hit: bool,
    pub sprite_overflow: bool,

    // Rendering state
    pub nametable_byte: u8,
    pub attribute_table_byte: u8,
    pub low_tile_byte: u8,
    pub high_tile_byte: u8,
    pub tile_data: u64,

    // Sprite state
    pub oam: [u8; 256],
    pub sprite_count: u8,
    pub sprite_patterns: [u32; 8],
    pub sprite_positions: [u8; 8],
    pub sprite_priorities: [u8; 8],
    pub sprite_indices: [u8; 8],

    // Memory
    pub nametable_ram: [u8; 2048],
    pub palette_ram: [u8; 32],
    pub data_buffer: u8,
    pub open_bus: u8,
    pub mirror_mode: MirrorMode,

    // Frame buffer (256 x 240 x 4 bytes RGBA)
    pub frame_buffer: Vec<u8>,
}

impl Ppu {
    pub fn new(mirror_mode: MirrorMode) -> Self {
        Ppu {
            cycle: 0,
            scanline: 0,
            frame: 0,
            ctrl: 0,
            mask: 0,
            oam_addr: 0,
            v: 0,
            t: 0,
            x: 0,
            w: false,
            nmi_occurred: false,
            nmi_output: false,
            nmi_triggered: false,
            nmi_suppress: false,
            odd_frame: false,
            sprite_zero_hit: false,
            sprite_overflow: false,
            nametable_byte: 0,
            attribute_table_byte: 0,
            low_tile_byte: 0,
            high_tile_byte: 0,
            tile_data: 0,
            oam: [0; 256],
            sprite_count: 0,
            sprite_patterns: [0; 8],
            sprite_positions: [0; 8],
            sprite_priorities: [0; 8],
            sprite_indices: [0; 8],
            nametable_ram: [0; 2048],
            palette_ram: [0; 32],
            data_buffer: 0,
            open_bus: 0,
            mirror_mode,
            frame_buffer: vec![0u8; 256 * 240 * 4],
        }
    }

    // ======== Memory access ========

    fn mirror_nametable_addr(&self, addr: u16) -> usize {
        let addr = (addr - 0x2000) as usize;
        let table = addr / 0x400;
        let offset = addr % 0x400;
        let mapped = match self.mirror_mode {
            MirrorMode::Horizontal => (table / 2) * 0x400 + offset,
            MirrorMode::Vertical => (table % 2) * 0x400 + offset,
            MirrorMode::SingleLower => offset,
            MirrorMode::SingleUpper => 0x400 + offset,
            MirrorMode::FourScreen => addr,
        };
        mapped % 2048
    }

    fn mirror_palette_addr(addr: u16) -> usize {
        let addr = (addr & 0x1F) as usize;
        // Mirrors of background color
        match addr {
            0x10 | 0x14 | 0x18 | 0x1C => addr - 0x10,
            _ => addr,
        }
    }

    fn ppu_read(&self, cart: &Cartridge, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => cart.chr_read(addr),
            0x2000..=0x3EFF => self.nametable_ram[self.mirror_nametable_addr(addr)],
            0x3F00..=0x3FFF => self.palette_ram[Self::mirror_palette_addr(addr)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, cart: &mut Cartridge, addr: u16, val: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => cart.chr_write(addr, val),
            0x2000..=0x3EFF => {
                let idx = self.mirror_nametable_addr(addr);
                self.nametable_ram[idx] = val;
            }
            0x3F00..=0x3FFF => {
                let idx = Self::mirror_palette_addr(addr);
                self.palette_ram[idx] = val;
            }
            _ => {}
        }
    }

    // ======== Register I/O ========

    pub fn read_register(&mut self, cart: &Cartridge, addr: u16) -> u8 {
        match addr {
            // PPUSTATUS
            0x2002 => {
                let mut result = self.open_bus & 0x1F;
                if self.sprite_overflow {
                    result |= 0x20;
                }
                if self.sprite_zero_hit {
                    result |= 0x40;
                }
                if self.nmi_occurred {
                    result |= 0x80;
                }
                self.nmi_occurred = false;
                self.update_nmi();
                self.w = false;
                // PPUSTATUS race condition: if read near the exact cycle VBlank is set,
                // suppress the NMI that was (or is about to be) triggered
                if self.scanline == 241 && self.cycle <= 3 {
                    self.nmi_suppress = true;
                    self.nmi_triggered = false;
                }
                self.open_bus = result;
                result
            }
            // OAMDATA
            0x2004 => {
                self.open_bus = self.oam[self.oam_addr as usize];
                self.open_bus
            }
            // PPUDATA
            0x2007 => {
                let addr = self.v & 0x3FFF;
                let mut val = self.ppu_read(cart, addr);

                // Buffered read for non-palette addresses
                if addr < 0x3F00 {
                    let buffered = self.data_buffer;
                    self.data_buffer = val;
                    val = buffered;
                } else {
                    // Palette reads return immediately, but buffer gets nametable underneath
                    self.data_buffer = self.ppu_read(cart, addr.wrapping_sub(0x1000));
                }

                self.v = self
                    .v
                    .wrapping_add(if self.ctrl & 0x04 != 0 { 32 } else { 1 });
                self.open_bus = val;
                val
            }
            _ => self.open_bus,
        }
    }

    pub fn write_register(&mut self, cart: &mut Cartridge, addr: u16, val: u8) {
        self.open_bus = val;
        match addr {
            // PPUCTRL
            0x2000 => {
                self.ctrl = val;
                self.nmi_output = val & 0x80 != 0;
                self.update_nmi();
                // t: ...GH.. ........ = d: ......GH
                self.t = (self.t & 0xF3FF) | ((val as u16 & 0x03) << 10);
            }
            // PPUMASK
            0x2001 => {
                self.mask = val;
            }
            // OAMADDR
            0x2003 => {
                self.oam_addr = val;
            }
            // OAMDATA
            0x2004 => {
                self.oam[self.oam_addr as usize] = val;
                self.oam_addr = self.oam_addr.wrapping_add(1);
            }
            // PPUSCROLL
            0x2005 => {
                if !self.w {
                    // First write: X scroll
                    self.t = (self.t & 0xFFE0) | ((val as u16) >> 3);
                    self.x = val & 0x07;
                    self.w = true;
                } else {
                    // Second write: Y scroll
                    self.t = (self.t & 0x8C1F)
                        | ((val as u16 & 0x07) << 12)
                        | ((val as u16 & 0xF8) << 2);
                    self.w = false;
                }
            }
            // PPUADDR
            0x2006 => {
                if !self.w {
                    // First write: high byte
                    self.t = (self.t & 0x00FF) | ((val as u16 & 0x3F) << 8);
                    self.w = true;
                } else {
                    // Second write: low byte
                    self.t = (self.t & 0xFF00) | val as u16;
                    self.v = self.t;
                    self.w = false;
                }
            }
            // PPUDATA
            0x2007 => {
                let addr = self.v & 0x3FFF;
                self.ppu_write(cart, addr, val);
                self.v = self
                    .v
                    .wrapping_add(if self.ctrl & 0x04 != 0 { 32 } else { 1 });
            }
            _ => {}
        }
    }

    // ======== NMI ========

    fn update_nmi(&mut self) {
        let nmi = self.nmi_output && self.nmi_occurred;
        if nmi && !self.nmi_triggered {
            self.nmi_triggered = true;
        }
        if !nmi {
            self.nmi_triggered = false;
        }
    }

    // ======== Rendering helpers ========

    pub fn rendering_enabled(&self) -> bool {
        self.mask & 0x18 != 0
    }

    fn background_visible(&self) -> bool {
        self.mask & 0x08 != 0
    }

    fn sprites_visible(&self) -> bool {
        self.mask & 0x10 != 0
    }

    fn show_left_bg(&self) -> bool {
        self.mask & 0x02 != 0
    }

    fn show_left_sp(&self) -> bool {
        self.mask & 0x04 != 0
    }

    // Scroll helpers
    fn increment_x(&mut self) {
        if self.v & 0x001F == 31 {
            self.v &= !0x001F;
            self.v ^= 0x0400;
        } else {
            self.v += 1;
        }
    }

    fn increment_y(&mut self) {
        if (self.v & 0x7000) != 0x7000 {
            self.v += 0x1000;
        } else {
            self.v &= !0x7000;
            let mut y = (self.v & 0x03E0) >> 5;
            if y == 29 {
                y = 0;
                self.v ^= 0x0800;
            } else if y == 31 {
                y = 0;
            } else {
                y += 1;
            }
            self.v = (self.v & !0x03E0) | (y << 5);
        }
    }

    fn copy_x(&mut self) {
        // v: ....A.. ...BCDEF = t: ....A.. ...BCDEF
        self.v = (self.v & 0xFBE0) | (self.t & 0x041F);
    }

    fn copy_y(&mut self) {
        // v: GHIA.BC DEF..... = t: GHIA.BC DEF.....
        self.v = (self.v & 0x841F) | (self.t & 0x7BE0);
    }

    // ======== Tile fetching ========

    fn fetch_nametable_byte(&mut self, cart: &Cartridge) {
        let addr = 0x2000 | (self.v & 0x0FFF);
        self.nametable_byte = self.ppu_read(cart, addr);
    }

    fn fetch_attribute_table_byte(&mut self, cart: &Cartridge) {
        let addr = 0x23C0 | (self.v & 0x0C00) | ((self.v >> 4) & 0x38) | ((self.v >> 2) & 0x07);
        let val = self.ppu_read(cart, addr);
        let shift = ((self.v >> 4) & 4) | (self.v & 2);
        self.attribute_table_byte = ((val >> shift) & 3) << 2;
    }

    fn fetch_low_tile_byte(&mut self, cart: &Cartridge) {
        let fine_y = (self.v >> 12) & 7;
        let table = if self.ctrl & 0x10 != 0 { 0x1000u16 } else { 0 };
        let addr = table + self.nametable_byte as u16 * 16 + fine_y;
        self.low_tile_byte = self.ppu_read(cart, addr);
    }

    fn fetch_high_tile_byte(&mut self, cart: &Cartridge) {
        let fine_y = (self.v >> 12) & 7;
        let table = if self.ctrl & 0x10 != 0 { 0x1000u16 } else { 0 };
        let addr = table + self.nametable_byte as u16 * 16 + fine_y + 8;
        self.high_tile_byte = self.ppu_read(cart, addr);
    }

    fn store_tile_data(&mut self) {
        let mut data: u32 = 0;
        let attr = self.attribute_table_byte;
        for _ in 0..8 {
            let p1 = (self.low_tile_byte & 0x80) >> 7;
            let p2 = (self.high_tile_byte & 0x80) >> 6;
            self.low_tile_byte <<= 1;
            self.high_tile_byte <<= 1;
            data <<= 4;
            data |= (attr | p1 | p2) as u32;
        }
        self.tile_data |= data as u64;
    }

    /// Read the current background pixel from the tile_data shift register.
    /// Pixels are stored MSB-first (pixel 0 at bits [31:28]).
    /// Fine X scroll selects which pixel to display.
    fn fetch_tile_data(&self) -> u32 {
        // Upper 32 bits hold the current tile row.
        // Pixel 0 (leftmost) is at bits [31:28], pixel 7 at [3:0].
        // With fine x=0, we want pixel 0 → shift right by 28 = (7-0)*4.
        // With fine x=N, we want pixel N → shift right by (7-N)*4.
        ((self.tile_data >> 32) as u32) >> ((7 - self.x as u32) * 4)
    }

    fn background_pixel(&self) -> u8 {
        if !self.background_visible() {
            return 0;
        }
        let data = self.fetch_tile_data();
        (data & 0x0F) as u8
    }

    // ======== Sprite evaluation ========

    fn evaluate_sprites(&mut self, cart: &Cartridge) {
        let sprite_height = if self.ctrl & 0x20 != 0 { 16 } else { 8 };
        let mut count = 0u8;

        for i in 0..64 {
            let y = self.oam[i * 4] as u16;
            let row = self.scanline.wrapping_sub(y);
            if row >= sprite_height {
                continue;
            }
            if count < 8 {
                self.sprite_patterns[count as usize] =
                    self.fetch_sprite_pattern(cart, i, row as i32);
                self.sprite_positions[count as usize] = self.oam[i * 4 + 3];
                self.sprite_priorities[count as usize] = (self.oam[i * 4 + 2] >> 5) & 1;
                self.sprite_indices[count as usize] = i as u8;
                count += 1;
            } else {
                self.sprite_overflow = true;
                break;
            }
        }
        self.sprite_count = count;
    }

    fn fetch_sprite_pattern(&self, cart: &Cartridge, index: usize, mut row: i32) -> u32 {
        let tile = self.oam[index * 4 + 1];
        let attributes = self.oam[index * 4 + 2];
        let flip_v = attributes & 0x80 != 0;
        let flip_h = attributes & 0x40 != 0;
        // Sprite palette: attributes bits 0-1 select among the 4 sprite palettes.
        // We store just the palette index in bits [3:2] of each pixel nibble.
        // The 0x10 offset for sprite palettes is applied in render_pixel via `| 0x10`.
        let palette = attributes & 0x03;

        let sprite_height = if self.ctrl & 0x20 != 0 { 16 } else { 8 };

        if flip_v {
            row = sprite_height as i32 - 1 - row;
        }

        let (table, tile_index) = if sprite_height == 16 {
            let table = (tile as u16 & 1) * 0x1000;
            let base_tile = tile & 0xFE;
            if row < 8 {
                (table, base_tile as u16)
            } else {
                row -= 8;
                (table, base_tile as u16 + 1)
            }
        } else {
            let table = if self.ctrl & 0x08 != 0 { 0x1000u16 } else { 0 };
            (table, tile as u16)
        };

        let addr = table + tile_index * 16 + row as u16;
        let low = self.ppu_read(cart, addr);
        let high = self.ppu_read(cart, addr + 8);

        let mut pattern: u32 = 0;
        for bit in 0..8u8 {
            let (p1, p2) = if flip_h {
                ((low >> bit) & 1, (high >> bit) & 1)
            } else {
                ((low >> (7 - bit)) & 1, (high >> (7 - bit)) & 1)
            };
            let color_index = p1 | (p2 << 1);
            pattern <<= 4;
            pattern |= ((palette << 2) | color_index) as u32;
        }
        pattern
    }

    fn sprite_pixel(&self) -> (u8, u8, bool) {
        if !self.sprites_visible() {
            return (0, 0, false);
        }
        let x = (self.cycle - 1) as u8;
        for i in 0..self.sprite_count as usize {
            let offset = x.wrapping_sub(self.sprite_positions[i]);
            if offset > 7 {
                continue;
            }
            // Pixel 0 (leftmost) is at bits [31:28]
            let shift = (7 - offset) * 4;
            let color = ((self.sprite_patterns[i] >> shift) & 0x0F) as u8;
            if color & 0x03 == 0 {
                continue;
            }
            return (
                color,
                self.sprite_priorities[i],
                self.sprite_indices[i] == 0,
            );
        }
        (0, 0, false)
    }

    // ======== Pixel composition ========

    fn render_pixel(&mut self) {
        let x = (self.cycle - 1) as usize;
        if x >= 256 {
            return;
        }

        let mut bg = self.background_pixel();
        let (mut sp, priority, sprite_zero) = self.sprite_pixel();

        // Left-column clipping
        if x < 8 {
            if !self.show_left_bg() {
                bg = 0;
            }
            if !self.show_left_sp() {
                sp = 0;
            }
        }

        let bg_opaque = bg & 0x03 != 0;
        let sp_opaque = sp & 0x03 != 0;

        // Sprite zero hit detection
        if bg_opaque && sp_opaque && sprite_zero && x < 255 {
            self.sprite_zero_hit = true;
        }

        // Priority multiplexer
        let color_index = if !bg_opaque && !sp_opaque {
            0u16
        } else if !bg_opaque && sp_opaque {
            sp as u16 | 0x10
        } else if bg_opaque && !sp_opaque {
            bg as u16
        } else {
            // Both opaque
            if priority == 0 {
                sp as u16 | 0x10
            } else {
                bg as u16
            }
        };

        let palette_index =
            self.palette_ram[Self::mirror_palette_addr(0x3F00 + color_index)] as usize & 0x3F;
        let (r, g, b) = SYSTEM_PALETTE[palette_index];

        let base = (self.scanline as usize * 256 + x) * 4;
        if base + 3 < self.frame_buffer.len() {
            self.frame_buffer[base] = r;
            self.frame_buffer[base + 1] = g;
            self.frame_buffer[base + 2] = b;
            self.frame_buffer[base + 3] = 255;
        }
    }

    // ======== Main step ========

    pub fn step(&mut self, cart: &Cartridge) -> bool {
        let rendering = self.rendering_enabled();
        let visible_line = self.scanline < 240;
        let pre_render_line = self.scanline == 261;
        let render_line = visible_line || pre_render_line;

        let fetch_cycle = self.cycle >= 1 && self.cycle <= 256;
        let prefetch_cycle = self.cycle >= 321 && self.cycle <= 336;
        let fetch_active = fetch_cycle || prefetch_cycle;

        let mut frame_complete = false;

        // ---- Visible scanlines: render pixels ----
        if rendering && visible_line && fetch_cycle {
            self.render_pixel();
        }

        // ---- Background tile fetching ----
        if rendering && render_line && fetch_active {
            self.tile_data <<= 4;

            match self.cycle % 8 {
                1 => self.fetch_nametable_byte(cart),
                3 => self.fetch_attribute_table_byte(cart),
                5 => self.fetch_low_tile_byte(cart),
                7 => self.fetch_high_tile_byte(cart),
                0 => {
                    self.store_tile_data();
                    self.increment_x();
                }
                _ => {}
            }
        }

        // ---- Sprite evaluation at cycle 257 ----
        if rendering && visible_line && self.cycle == 257 {
            self.evaluate_sprites(cart);
        }

        // ---- Scroll updates ----
        if rendering && render_line {
            if self.cycle == 256 {
                self.increment_y();
            }
            if self.cycle == 257 {
                self.copy_x();
            }
        }

        // ---- Pre-render line: copy Y ----
        if rendering && pre_render_line && self.cycle >= 280 && self.cycle <= 304 {
            self.copy_y();
        }

        // ---- VBlank ----
        if self.scanline == 241 && self.cycle == 1 {
            if self.nmi_suppress {
                // PPUSTATUS race: read happened near VBlank edge, suppress NMI
                self.nmi_suppress = false;
            } else {
                self.nmi_occurred = true;
                self.update_nmi();
            }
        }

        // ---- Pre-render line: clear flags ----
        if pre_render_line && self.cycle == 1 {
            self.nmi_occurred = false;
            self.nmi_triggered = false;
            self.sprite_zero_hit = false;
            self.sprite_overflow = false;
            self.update_nmi();
        }

        // ---- Odd-frame skip ----
        // On odd frames, when rendering is enabled, the pre-render line
        // is one cycle shorter (skip the last idle cycle).
        if pre_render_line && rendering && self.cycle == 339 && self.odd_frame {
            self.cycle = 0;
            self.scanline = 0;
            self.frame += 1;
            self.odd_frame = !self.odd_frame;
            return true;
        }

        // ---- Advance cycle/scanline counters ----
        self.cycle += 1;
        if self.cycle > 340 {
            self.cycle = 0;
            self.scanline += 1;
            if self.scanline > 261 {
                self.scanline = 0;
                self.frame += 1;
                self.odd_frame = !self.odd_frame;
                frame_complete = true;
            }
        }

        frame_complete
    }
}
