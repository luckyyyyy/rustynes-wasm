// NES APU (Audio Processing Unit) - Full implementation
// Pulse 1 & 2, Triangle, Noise, DMC channels + Frame counter + Mixer

// ====== Lookup Tables ======

const LENGTH_TABLE: [u8; 32] = [
    10, 254, 20, 2, 40, 4, 80, 6, 160, 8, 60, 10, 14, 12, 26, 14, 12, 16, 24, 18, 48, 20, 96, 22,
    192, 24, 72, 26, 16, 28, 32, 30,
];

const DUTY_TABLE: [[u8; 8]; 4] = [
    [0, 1, 0, 0, 0, 0, 0, 0], // 12.5%
    [0, 1, 1, 0, 0, 0, 0, 0], // 25%
    [0, 1, 1, 1, 1, 0, 0, 0], // 50%
    [1, 0, 0, 1, 1, 1, 1, 1], // 75% (inverted 25%)
];

const TRIANGLE_SEQUENCE: [u8; 32] = [
    15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12,
    13, 14, 15,
];

const NOISE_PERIOD_TABLE: [u16; 16] = [
    4, 8, 16, 32, 64, 96, 128, 160, 202, 254, 380, 508, 762, 1016, 2034, 4068,
];

const DMC_RATE_TABLE: [u16; 16] = [
    428, 380, 340, 320, 286, 254, 226, 214, 190, 160, 142, 128, 106, 84, 72, 54,
];

const CPU_FREQ: f64 = 1789773.0;
const SAMPLE_RATE: f64 = 44100.0;

// ====== Envelope ======

struct Envelope {
    start: bool,
    loop_flag: bool,
    constant_volume: bool,
    volume_param: u8,
    decay_level: u8,
    divider: u8,
}

impl Envelope {
    fn new() -> Self {
        Envelope {
            start: false,
            loop_flag: false,
            constant_volume: false,
            volume_param: 0,
            decay_level: 0,
            divider: 0,
        }
    }

    fn clock(&mut self) {
        if self.start {
            self.start = false;
            self.decay_level = 15;
            self.divider = self.volume_param;
        } else if self.divider > 0 {
            self.divider -= 1;
        } else {
            self.divider = self.volume_param;
            if self.decay_level > 0 {
                self.decay_level -= 1;
            } else if self.loop_flag {
                self.decay_level = 15;
            }
        }
    }

    fn output(&self) -> u8 {
        if self.constant_volume {
            self.volume_param
        } else {
            self.decay_level
        }
    }
}

// ====== Pulse Channel ======

struct PulseChannel {
    enabled: bool,
    channel: u8, // 0 = pulse1, 1 = pulse2

    duty_mode: u8,
    duty_pos: u8,

    timer: u16,
    timer_period: u16,

    length_counter: u8,
    length_halt: bool,

    envelope: Envelope,

    // Sweep unit
    sweep_enabled: bool,
    sweep_negate: bool,
    sweep_period: u8,
    sweep_shift: u8,
    sweep_reload: bool,
    sweep_divider: u8,
}

impl PulseChannel {
    fn new(channel: u8) -> Self {
        PulseChannel {
            enabled: false,
            channel,
            duty_mode: 0,
            duty_pos: 0,
            timer: 0,
            timer_period: 0,
            length_counter: 0,
            length_halt: false,
            envelope: Envelope::new(),
            sweep_enabled: false,
            sweep_negate: false,
            sweep_period: 0,
            sweep_shift: 0,
            sweep_reload: false,
            sweep_divider: 0,
        }
    }

    fn sweep_target_period(&self) -> u16 {
        let change = self.timer_period >> self.sweep_shift;
        if self.sweep_negate {
            // Pulse 1 uses one's complement, Pulse 2 uses two's complement
            let sub = self.timer_period.wrapping_sub(change);
            if self.channel == 0 {
                sub.wrapping_sub(1)
            } else {
                sub
            }
        } else {
            self.timer_period.wrapping_add(change)
        }
    }

    fn is_muted(&self) -> bool {
        self.timer_period < 8 || self.sweep_target_period() > 0x7FF
    }

    fn clock_timer(&mut self) {
        if self.timer == 0 {
            self.timer = self.timer_period;
            self.duty_pos = (self.duty_pos + 1) % 8;
        } else {
            self.timer -= 1;
        }
    }

    fn clock_length(&mut self) {
        if !self.length_halt && self.length_counter > 0 {
            self.length_counter -= 1;
        }
    }

    fn clock_sweep(&mut self) {
        // Decrement divider; when it reaches 0, adjust period if conditions met
        if self.sweep_divider == 0 && self.sweep_enabled && self.sweep_shift > 0 && !self.is_muted()
        {
            let target = self.sweep_target_period();
            if target <= 0x7FF {
                self.timer_period = target;
            }
        }
        if self.sweep_divider == 0 || self.sweep_reload {
            self.sweep_divider = self.sweep_period;
            self.sweep_reload = false;
        } else {
            self.sweep_divider -= 1;
        }
    }

    fn output(&self) -> u8 {
        if !self.enabled {
            return 0;
        }
        if self.length_counter == 0 {
            return 0;
        }
        if DUTY_TABLE[self.duty_mode as usize][self.duty_pos as usize] == 0 {
            return 0;
        }
        if self.is_muted() {
            return 0;
        }
        self.envelope.output()
    }

    fn write_reg0(&mut self, val: u8) {
        // $4000 / $4004: DDLC VVVV
        self.duty_mode = (val >> 6) & 3;
        self.length_halt = val & 0x20 != 0;
        self.envelope.loop_flag = val & 0x20 != 0;
        self.envelope.constant_volume = val & 0x10 != 0;
        self.envelope.volume_param = val & 0x0F;
    }

    fn write_reg1(&mut self, val: u8) {
        // $4001 / $4005: EPPP NSSS
        self.sweep_enabled = val & 0x80 != 0;
        self.sweep_period = (val >> 4) & 7;
        self.sweep_negate = val & 0x08 != 0;
        self.sweep_shift = val & 0x07;
        self.sweep_reload = true;
    }

    fn write_reg2(&mut self, val: u8) {
        // $4002 / $4006: TTTT TTTT (timer low)
        self.timer_period = (self.timer_period & 0x0700) | val as u16;
    }

    fn write_reg3(&mut self, val: u8) {
        // $4003 / $4007: LLLL LTTT (length + timer high)
        self.timer_period = (self.timer_period & 0x00FF) | ((val as u16 & 0x07) << 8);
        if self.enabled {
            self.length_counter = LENGTH_TABLE[(val >> 3) as usize];
        }
        self.duty_pos = 0;
        self.envelope.start = true;
    }
}

// ====== Triangle Channel ======

struct TriangleChannel {
    enabled: bool,

    timer: u16,
    timer_period: u16,

    length_counter: u8,
    length_halt: bool, // also controls linear counter reload behavior

    linear_counter: u8,
    linear_counter_reload: u8,
    linear_counter_reload_flag: bool,

    step: u8, // position in 32-step sequence
}

impl TriangleChannel {
    fn new() -> Self {
        TriangleChannel {
            enabled: false,
            timer: 0,
            timer_period: 0,
            length_counter: 0,
            length_halt: false,
            linear_counter: 0,
            linear_counter_reload: 0,
            linear_counter_reload_flag: false,
            step: 0,
        }
    }

    fn clock_timer(&mut self) {
        if self.timer == 0 {
            self.timer = self.timer_period;
            // Only advance if both counters are nonzero
            if self.length_counter > 0 && self.linear_counter > 0 {
                self.step = (self.step + 1) % 32;
            }
        } else {
            self.timer -= 1;
        }
    }

    fn clock_length(&mut self) {
        if !self.length_halt && self.length_counter > 0 {
            self.length_counter -= 1;
        }
    }

    fn clock_linear(&mut self) {
        if self.linear_counter_reload_flag {
            self.linear_counter = self.linear_counter_reload;
        } else if self.linear_counter > 0 {
            self.linear_counter -= 1;
        }
        // If length halt (control flag) is clear, clear reload flag
        if !self.length_halt {
            self.linear_counter_reload_flag = false;
        }
    }

    fn output(&self) -> u8 {
        if !self.enabled {
            return 0;
        }
        if self.length_counter == 0 {
            return 0;
        }
        if self.linear_counter == 0 {
            return 0;
        }
        TRIANGLE_SEQUENCE[self.step as usize]
    }

    fn write_reg0(&mut self, val: u8) {
        // $4008: CRRR RRRR
        self.length_halt = val & 0x80 != 0;
        self.linear_counter_reload = val & 0x7F;
    }

    fn write_reg2(&mut self, val: u8) {
        // $400A: TTTT TTTT (timer low)
        self.timer_period = (self.timer_period & 0x0700) | val as u16;
    }

    fn write_reg3(&mut self, val: u8) {
        // $400B: LLLL LTTT (length + timer high)
        self.timer_period = (self.timer_period & 0x00FF) | ((val as u16 & 0x07) << 8);
        if self.enabled {
            self.length_counter = LENGTH_TABLE[(val >> 3) as usize];
        }
        self.linear_counter_reload_flag = true;
    }
}

// ====== Noise Channel ======

struct NoiseChannel {
    enabled: bool,

    timer: u16,
    timer_period: u16,

    length_counter: u8,
    length_halt: bool,

    envelope: Envelope,

    mode: bool,          // Short mode (bit 7 of $400E)
    shift_register: u16, // 15-bit LFSR
}

impl NoiseChannel {
    fn new() -> Self {
        NoiseChannel {
            enabled: false,
            timer: 0,
            timer_period: 0,
            length_counter: 0,
            length_halt: false,
            envelope: Envelope::new(),
            mode: false,
            shift_register: 1, // initial value per nesdev
        }
    }

    fn clock_timer(&mut self) {
        if self.timer == 0 {
            self.timer = self.timer_period;
            // Feedback bit: XOR of bit 0 and (bit 6 in short mode, bit 1 in long mode)
            let feedback_bit = if self.mode { 6 } else { 1 };
            let feedback = (self.shift_register & 1) ^ ((self.shift_register >> feedback_bit) & 1);
            self.shift_register >>= 1;
            self.shift_register |= feedback << 14;
        } else {
            self.timer -= 1;
        }
    }

    fn clock_length(&mut self) {
        if !self.length_halt && self.length_counter > 0 {
            self.length_counter -= 1;
        }
    }

    fn output(&self) -> u8 {
        if !self.enabled {
            return 0;
        }
        if self.length_counter == 0 {
            return 0;
        }
        // Bit 0 of shift register: 0 = output, 1 = silence
        if self.shift_register & 1 != 0 {
            return 0;
        }
        self.envelope.output()
    }

    fn write_reg0(&mut self, val: u8) {
        // $400C: --LC VVVV
        self.length_halt = val & 0x20 != 0;
        self.envelope.loop_flag = val & 0x20 != 0;
        self.envelope.constant_volume = val & 0x10 != 0;
        self.envelope.volume_param = val & 0x0F;
    }

    fn write_reg2(&mut self, val: u8) {
        // $400E: M--- PPPP
        self.mode = val & 0x80 != 0;
        self.timer_period = NOISE_PERIOD_TABLE[(val & 0x0F) as usize];
    }

    fn write_reg3(&mut self, val: u8) {
        // $400F: LLLL L---
        if self.enabled {
            self.length_counter = LENGTH_TABLE[(val >> 3) as usize];
        }
        self.envelope.start = true;
    }
}

// ====== DMC Channel ======

struct DmcChannel {
    enabled: bool,
    irq_enabled: bool,
    loop_flag: bool,

    rate: u16,
    timer: u16,

    output_level: u8,

    // Sample address and length (set by registers)
    sample_address: u16,
    sample_length: u16,

    // Current read state
    current_address: u16,
    bytes_remaining: u16,

    // Sample buffer
    sample_buffer: u8,
    sample_buffer_empty: bool,

    // Output shift register
    shift_register: u8,
    bits_remaining: u8,
    silence: bool,

    pub irq: bool,
}

impl DmcChannel {
    fn new() -> Self {
        DmcChannel {
            enabled: false,
            irq_enabled: false,
            loop_flag: false,
            rate: DMC_RATE_TABLE[0],
            timer: DMC_RATE_TABLE[0],
            output_level: 0,
            sample_address: 0xC000,
            sample_length: 1,
            current_address: 0xC000,
            bytes_remaining: 0,
            sample_buffer: 0,
            sample_buffer_empty: true,
            shift_register: 0,
            bits_remaining: 0,
            silence: true,
            irq: false,
        }
    }

    fn clock_timer(&mut self) {
        if self.timer == 0 {
            self.timer = self.rate;

            if !self.silence {
                // Adjust output level by bit 0 of shift register
                if self.shift_register & 1 != 0 {
                    if self.output_level <= 125 {
                        self.output_level += 2;
                    }
                } else if self.output_level >= 2 {
                    self.output_level -= 2;
                }
                self.shift_register >>= 1;
            }

            self.bits_remaining = self.bits_remaining.saturating_sub(1);
            if self.bits_remaining == 0 {
                self.bits_remaining = 8;
                if self.sample_buffer_empty {
                    self.silence = true;
                } else {
                    self.silence = false;
                    self.shift_register = self.sample_buffer;
                    self.sample_buffer_empty = true;
                }
            }
        } else {
            self.timer -= 1;
        }
    }

    /// Returns true if the DMC needs a byte from CPU memory
    fn needs_byte(&self) -> bool {
        self.sample_buffer_empty && self.bytes_remaining > 0
    }

    /// Provide a byte from CPU memory
    fn provide_byte(&mut self, byte: u8) {
        self.sample_buffer = byte;
        self.sample_buffer_empty = false;
        self.current_address = if self.current_address == 0xFFFF {
            0x8000
        } else {
            self.current_address + 1
        };
        self.bytes_remaining -= 1;
        if self.bytes_remaining == 0 {
            if self.loop_flag {
                self.restart();
            } else if self.irq_enabled {
                self.irq = true;
            }
        }
    }

    fn restart(&mut self) {
        self.current_address = self.sample_address;
        self.bytes_remaining = self.sample_length;
    }

    fn output(&self) -> u8 {
        self.output_level
    }

    fn write_reg0(&mut self, val: u8) {
        // $4010: IL-- RRRR
        self.irq_enabled = val & 0x80 != 0;
        self.loop_flag = val & 0x40 != 0;
        self.rate = DMC_RATE_TABLE[(val & 0x0F) as usize];
        if !self.irq_enabled {
            self.irq = false;
        }
    }

    fn write_reg1(&mut self, val: u8) {
        // $4011: -DDD DDDD (direct load)
        self.output_level = val & 0x7F;
    }

    fn write_reg2(&mut self, val: u8) {
        // $4012: AAAA AAAA (sample address)
        self.sample_address = 0xC000 | ((val as u16) << 6);
    }

    fn write_reg3(&mut self, val: u8) {
        // $4013: LLLL LLLL (sample length)
        self.sample_length = ((val as u16) << 4) | 1;
    }
}

// ====== APU ======

pub struct Apu {
    pulse1: PulseChannel,
    pulse2: PulseChannel,
    triangle: TriangleChannel,
    noise: NoiseChannel,
    dmc: DmcChannel,

    // Frame counter
    frame_mode: u8, // 0 = 4-step, 1 = 5-step
    frame_cycle: usize,
    frame_irq_inhibit: bool,
    pub frame_irq: bool,

    // Audio output
    pub audio_buffer: Vec<f32>,
    sample_counter: f64,
    cycles_per_sample: f64,

    // Internal
    cycle: u64,
    even_cycle: bool,

    // Filter state for high-pass and low-pass (simple first-order IIR)
    filter_hp1: f64,
    filter_hp2: f64,
    filter_lp: f64,
}

impl Apu {
    pub fn new() -> Self {
        Apu {
            pulse1: PulseChannel::new(0),
            pulse2: PulseChannel::new(1),
            triangle: TriangleChannel::new(),
            noise: NoiseChannel::new(),
            dmc: DmcChannel::new(),
            frame_mode: 0,
            frame_cycle: 0,
            frame_irq_inhibit: false,
            frame_irq: false,
            audio_buffer: Vec::with_capacity(4096),
            sample_counter: 0.0,
            cycles_per_sample: CPU_FREQ / SAMPLE_RATE,
            cycle: 0,
            even_cycle: false,
            filter_hp1: 0.0,
            filter_hp2: 0.0,
            filter_lp: 0.0,
        }
    }

    // ====== Step (called once per CPU cycle) ======

    pub fn step(&mut self) {
        self.cycle += 1;
        self.even_cycle = !self.even_cycle;

        // Triangle timer clocks every CPU cycle
        self.triangle.clock_timer();

        // DMC timer clocks every CPU cycle
        self.dmc.clock_timer();

        // Pulse and noise timers clock every other CPU cycle
        if self.even_cycle {
            self.pulse1.clock_timer();
            self.pulse2.clock_timer();
            self.noise.clock_timer();
        }

        // Frame counter
        self.step_frame_counter();

        // Downsample: generate an audio sample at ~44100 Hz
        self.sample_counter += 1.0;
        if self.sample_counter >= self.cycles_per_sample {
            self.sample_counter -= self.cycles_per_sample;
            let sample = self.mix();
            let filtered = self.apply_filters(sample);
            self.audio_buffer.push(filtered as f32);
        }
    }

    // ====== Frame Counter ======

    fn step_frame_counter(&mut self) {
        self.frame_cycle += 1;

        if self.frame_mode == 0 {
            // Mode 0: 4-step sequence
            match self.frame_cycle {
                3729 => self.quarter_frame(),
                7457 => {
                    self.quarter_frame();
                    self.half_frame();
                }
                11186 => self.quarter_frame(),
                14914 => {
                    self.quarter_frame();
                    self.half_frame();
                    if !self.frame_irq_inhibit {
                        self.frame_irq = true;
                    }
                }
                14915 => {
                    self.frame_cycle = 0;
                }
                _ => {}
            }
        } else {
            // Mode 1: 5-step sequence
            match self.frame_cycle {
                3729 => self.quarter_frame(),
                7457 => {
                    self.quarter_frame();
                    self.half_frame();
                }
                11186 => self.quarter_frame(),
                18641 => {
                    self.quarter_frame();
                    self.half_frame();
                    self.frame_cycle = 0;
                }
                _ => {}
            }
        }
    }

    fn quarter_frame(&mut self) {
        // Clock envelopes and triangle linear counter
        self.pulse1.envelope.clock();
        self.pulse2.envelope.clock();
        self.noise.envelope.clock();
        self.triangle.clock_linear();
    }

    fn half_frame(&mut self) {
        // Clock length counters and sweep units
        self.pulse1.clock_length();
        self.pulse2.clock_length();
        self.triangle.clock_length();
        self.noise.clock_length();
        self.pulse1.clock_sweep();
        self.pulse2.clock_sweep();
    }

    // ====== Mixer ======

    fn mix(&self) -> f64 {
        let p1 = self.pulse1.output() as f64;
        let p2 = self.pulse2.output() as f64;
        let tri = self.triangle.output() as f64;
        let noise = self.noise.output() as f64;
        let dmc = self.dmc.output() as f64;

        // Non-linear mixing (nesdev wiki)
        let pulse_out = if p1 + p2 > 0.0 {
            95.88 / ((8128.0 / (p1 + p2)) + 100.0)
        } else {
            0.0
        };

        let tnd_sum = tri / 8227.0 + noise / 12241.0 + dmc / 22638.0;
        let tnd_out = if tnd_sum > 0.0 {
            159.79 / ((1.0 / tnd_sum) + 100.0)
        } else {
            0.0
        };

        pulse_out + tnd_out
    }

    /// Simple first-order high-pass + low-pass filters to shape the audio.
    /// Removes DC offset and tames harsh high frequencies.
    fn apply_filters(&mut self, sample: f64) -> f64 {
        // High-pass filter 1 (removes DC, ~90 Hz cutoff)
        // y[n] = x[n] - x[n-1] + 0.9995 * y[n-1]
        let hp1 = sample - self.filter_hp1 + 0.999 * self.filter_hp2;
        self.filter_hp1 = sample;
        self.filter_hp2 = hp1;

        // Low-pass filter (~14 kHz cutoff)
        let alpha = 0.815686;
        self.filter_lp = alpha * self.filter_lp + (1.0 - alpha) * hp1;

        self.filter_lp
    }

    // ====== Register I/O ======

    pub fn write_register(&mut self, addr: u16, val: u8) {
        match addr {
            // Pulse 1
            0x4000 => self.pulse1.write_reg0(val),
            0x4001 => self.pulse1.write_reg1(val),
            0x4002 => self.pulse1.write_reg2(val),
            0x4003 => self.pulse1.write_reg3(val),

            // Pulse 2
            0x4004 => self.pulse2.write_reg0(val),
            0x4005 => self.pulse2.write_reg1(val),
            0x4006 => self.pulse2.write_reg2(val),
            0x4007 => self.pulse2.write_reg3(val),

            // Triangle
            0x4008 => self.triangle.write_reg0(val),
            0x400A => self.triangle.write_reg2(val),
            0x400B => self.triangle.write_reg3(val),

            // Noise
            0x400C => self.noise.write_reg0(val),
            0x400E => self.noise.write_reg2(val),
            0x400F => self.noise.write_reg3(val),

            // DMC
            0x4010 => self.dmc.write_reg0(val),
            0x4011 => self.dmc.write_reg1(val),
            0x4012 => self.dmc.write_reg2(val),
            0x4013 => self.dmc.write_reg3(val),

            // Status ($4015 write)
            0x4015 => {
                self.pulse1.enabled = val & 0x01 != 0;
                if !self.pulse1.enabled {
                    self.pulse1.length_counter = 0;
                }

                self.pulse2.enabled = val & 0x02 != 0;
                if !self.pulse2.enabled {
                    self.pulse2.length_counter = 0;
                }

                self.triangle.enabled = val & 0x04 != 0;
                if !self.triangle.enabled {
                    self.triangle.length_counter = 0;
                }

                self.noise.enabled = val & 0x08 != 0;
                if !self.noise.enabled {
                    self.noise.length_counter = 0;
                }

                self.dmc.enabled = val & 0x10 != 0;
                self.dmc.irq = false;
                if !self.dmc.enabled {
                    self.dmc.bytes_remaining = 0;
                } else if self.dmc.bytes_remaining == 0 {
                    self.dmc.restart();
                }
            }

            // Frame counter ($4017)
            0x4017 => {
                self.frame_mode = if val & 0x80 != 0 { 1 } else { 0 };
                self.frame_irq_inhibit = val & 0x40 != 0;
                if self.frame_irq_inhibit {
                    self.frame_irq = false;
                }
                self.frame_cycle = 0;
                // Mode 1: clock immediately
                if self.frame_mode == 1 {
                    self.quarter_frame();
                    self.half_frame();
                }
            }

            _ => {}
        }
    }

    /// Read $4015 (APU status)
    pub fn read_status(&mut self) -> u8 {
        let mut status = 0u8;
        if self.pulse1.length_counter > 0 {
            status |= 0x01;
        }
        if self.pulse2.length_counter > 0 {
            status |= 0x02;
        }
        if self.triangle.length_counter > 0 {
            status |= 0x04;
        }
        if self.noise.length_counter > 0 {
            status |= 0x08;
        }
        if self.dmc.bytes_remaining > 0 {
            status |= 0x10;
        }
        if self.frame_irq {
            status |= 0x40;
        }
        if self.dmc.irq {
            status |= 0x80;
        }
        // Reading $4015 clears the frame IRQ flag
        self.frame_irq = false;
        status
    }

    /// Check if any APU IRQ is pending
    pub fn irq_pending(&self) -> bool {
        self.frame_irq || self.dmc.irq
    }

    /// Check if DMC needs a byte from CPU memory
    pub fn dmc_needs_byte(&self) -> bool {
        self.dmc.needs_byte()
    }

    /// Get the address DMC wants to read from
    pub fn dmc_read_address(&self) -> u16 {
        self.dmc.current_address
    }

    /// Provide a byte to the DMC from CPU memory
    pub fn dmc_provide_byte(&mut self, byte: u8) {
        self.dmc.provide_byte(byte);
    }
}
