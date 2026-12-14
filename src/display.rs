//! SSD1306 transport and the 128x64 screen layout.
//!
//! The driver is deliberately small: a page-addressed 1 KiB framebuffer, an
//! init sequence, and eight I2C writes per flush. Drawing uses
//! `embedded-graphics`, so text metrics and primitives are not reinvented.
//!
//! Screen priority, from the project description: when something is happening,
//! the alert banner replaces the history sparkline and appears before any
//! number. When nothing is happening, the last six hours of pressure are drawn
//! in that same strip.

use core::fmt::Write;
use core::net::Ipv4Addr;

use barnowl_core::alerts::Alerts;
use barnowl_core::battery::PowerMode;
use barnowl_core::fmt as bfmt;
use barnowl_core::history::History;
use barnowl_core::trend::Trend;
use embedded_graphics::{
    mono_font::{
        MonoTextStyle, MonoTextStyleBuilder,
        ascii::{FONT_5X7, FONT_6X10, FONT_10X20},
    },
    pixelcolor::BinaryColor,
    prelude::*,
    primitives::{Line, PrimitiveStyle, Rectangle},
    text::{Baseline, Text, TextStyleBuilder},
};
use embedded_hal::i2c::I2c;

use crate::board::{OLED_ADDRESS, OLED_HEIGHT, OLED_WIDTH};

const PAGES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetState {
    Off,
    AccessPoint,
    Connecting,
    Online,
}

impl NetState {
    const fn label(self) -> &'static str {
        match self {
            Self::Off => "-",
            Self::AccessPoint => "AP",
            Self::Connecting => "..",
            Self::Online => "WIFI",
        }
    }
}

/// Everything the screen needs, gathered in one place so drawing never reaches
/// into the application state.
pub struct UiData {
    pub now: u32,
    pub time_known: bool,
    pub time_synced: bool,
    pub tz_offset_min: i16,
    pub temp_c: Option<f32>,
    pub rh_pct: Option<f32>,
    pub pressure_hpa: Option<f32>,
    pub temp_trend: Trend,
    pub rh_trend: Trend,
    pub pressure_trend: Trend,
    pub battery_pct: Option<u8>,
    pub battery_days: Option<f32>,
    pub usb_powered: bool,
    pub alerts: Alerts,
    pub mode: PowerMode,
    pub net: NetState,
    pub ip: Option<Ipv4Addr>,
}

/// 1 bit per pixel, laid out exactly like the SSD1306 GDDRAM: eight pages of
/// 128 bytes, least significant bit at the top of each page.
pub struct FrameBuffer {
    data: [u8; (OLED_WIDTH as usize) * (OLED_HEIGHT as usize) / 8],
}

impl FrameBuffer {
    pub const fn new() -> Self {
        Self {
            data: [0; (OLED_WIDTH as usize) * (OLED_HEIGHT as usize) / 8],
        }
    }

    pub fn clear(&mut self) {
        self.data.fill(0);
    }

    fn set_pixel(&mut self, x: u32, y: u32, on: bool) {
        if x >= OLED_WIDTH || y >= OLED_HEIGHT {
            return;
        }
        let index = (y as usize / 8) * OLED_WIDTH as usize + x as usize;
        let bit = 1u8 << (y % 8);
        if on {
            self.data[index] |= bit;
        } else {
            self.data[index] &= !bit;
        }
    }

    pub fn page(&self, page: usize) -> &[u8] {
        let start = page * OLED_WIDTH as usize;
        &self.data[start..start + OLED_WIDTH as usize]
    }
}

impl Default for FrameBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl OriginDimensions for FrameBuffer {
    fn size(&self) -> Size {
        Size::new(OLED_WIDTH, OLED_HEIGHT)
    }
}

impl DrawTarget for FrameBuffer {
    type Color = BinaryColor;
    type Error = core::convert::Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        for Pixel(point, color) in pixels {
            if point.x >= 0 && point.y >= 0 {
                self.set_pixel(point.x as u32, point.y as u32, color.is_on());
            }
        }
        Ok(())
    }
}

/// A tiny no-allocation string buffer for composing numbers and labels.
struct StrBuf<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> StrBuf<N> {
    const fn new() -> Self {
        Self {
            bytes: [0; N],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}

impl<const N: usize> Write for StrBuf<N> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let bytes = s.as_bytes();
        if self.len + bytes.len() > N {
            return Err(core::fmt::Error);
        }
        self.bytes[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
        Ok(())
    }
}

pub struct Display {
    address: u8,
    ready: bool,
}

impl Display {
    pub const fn new() -> Self {
        Self {
            address: OLED_ADDRESS,
            ready: false,
        }
    }

    fn command<I: I2c>(&mut self, i2c: &mut I, command: u8) -> Result<(), I::Error> {
        i2c.write(self.address, &[0x00, command])
    }

    fn command2<I: I2c>(&mut self, i2c: &mut I, command: u8, value: u8) -> Result<(), I::Error> {
        i2c.write(self.address, &[0x00, command, value])
    }

    /// Power-on init sequence for a 128x64 panel with the internal charge pump.
    pub fn init<I: I2c>(&mut self, i2c: &mut I) -> Result<(), I::Error> {
        self.command(i2c, 0xAE)?; // display off
        self.command2(i2c, 0xD5, 0x80)?; // clock divide
        self.command2(i2c, 0xA8, 0x3F)?; // multiplex 64
        self.command2(i2c, 0xD3, 0x00)?; // no offset
        self.command(i2c, 0x40)?; // start line 0
        self.command2(i2c, 0x8D, 0x14)?; // charge pump on
        self.command2(i2c, 0x20, 0x00)?; // horizontal addressing
        self.command(i2c, 0xA1)?; // segment remap
        self.command(i2c, 0xC8)?; // COM scan descending
        self.command2(i2c, 0xDA, 0x12)?; // COM pins
        self.command2(i2c, 0x81, 0xCF)?; // contrast
        self.command2(i2c, 0xD9, 0xF1)?; // precharge
        self.command2(i2c, 0xDB, 0x40)?; // VCOMH
        self.command(i2c, 0xA4)?; // resume from RAM
        self.command(i2c, 0xA6)?; // normal (not inverted)
        self.command(i2c, 0x2E)?; // no scroll
        self.command(i2c, 0xAF)?; // display on
        self.ready = true;
        Ok(())
    }

    pub fn flush<I: I2c>(&mut self, i2c: &mut I, fb: &FrameBuffer) -> Result<(), I::Error> {
        if !self.ready {
            return Ok(());
        }
        for page in 0..PAGES {
            self.command(i2c, 0xB0 | page as u8)?;
            self.command(i2c, 0x00)?;
            self.command(i2c, 0x10)?;
            // The ESP32 I2C driver rejects very long single transfers; 32-byte
            // 16-byte chunks are safe for every target and still take only ~10 ms for
            // the whole panel. The SSD1306 advances its GDDRAM pointer itself.
            for chunk in fb.page(page).chunks(16) {
                let mut transfer = [0u8; 17];
                transfer[0] = 0x40;
                transfer[1..1 + chunk.len()].copy_from_slice(chunk);
                i2c.write(self.address, &transfer[..1 + chunk.len()])?;
            }
        }
        Ok(())
    }

    /// Turn the panel (and its charge pump) off before a battery sleep.
    pub fn power<I: I2c>(&mut self, i2c: &mut I, on: bool) -> Result<(), I::Error> {
        self.command(i2c, if on { 0xAF } else { 0xAE })
    }
}

impl Default for Display {
    fn default() -> Self {
        Self::new()
    }
}

fn text_style(
    font: &'static embedded_graphics::mono_font::MonoFont<'static>,
) -> MonoTextStyle<'static, BinaryColor> {
    MonoTextStyleBuilder::new()
        .font(font)
        .text_color(BinaryColor::On)
        .build()
}

fn text_style_inverted(
    font: &'static embedded_graphics::mono_font::MonoFont<'static>,
) -> MonoTextStyle<'static, BinaryColor> {
    MonoTextStyleBuilder::new()
        .font(font)
        .text_color(BinaryColor::Off)
        .background_color(BinaryColor::On)
        .build()
}

/// Render one complete frame. No I2C here: this is pure drawing, unit-testable
/// on a host if needed.
pub fn render(fb: &mut FrameBuffer, ui: &UiData, history: &History) {
    fb.clear();

    // Header: identity/network/power mode/clock. Once an IP is available it
    // replaces the identity block so the address is visible on the main screen
    // (AP displays "AP 192.168.4.1").
    let mut clock = StrBuf::<8>::new();
    if ui.time_known && ui.now > 0 {
        let _ = bfmt::fmt_hhmm(&mut clock, ui.now, ui.tz_offset_min);
    } else {
        let _ = clock.write_str("--:--");
    }

    let mut ip_text = StrBuf::<24>::new();
    let ip_visible = match (ui.ip, ui.net) {
        (Some(ip), NetState::Online) => write!(ip_text, "{}", ip).is_ok(),
        (Some(ip), NetState::AccessPoint) => write!(ip_text, "AP {}", ip).is_ok(),
        _ => false,
    };
    if ip_visible {
        draw(fb, ip_text.as_str(), 0, 2, &FONT_5X7);
        if ui.mode != PowerMode::Normal {
            draw(
                fb,
                if ui.mode == PowerMode::Eco {
                    "ECO"
                } else {
                    "SOS"
                },
                76,
                2,
                &FONT_6X10,
            );
        }
        if ui.time_known && !ui.time_synced {
            draw(fb, "~", 94, 2, &FONT_5X7);
        }
        draw(fb, clock.as_str(), 100, 2, &FONT_5X7);
    } else {
        draw(fb, "BARNOWL", 0, 2, &FONT_6X10);
        draw(fb, ui.net.label(), 44, 2, &FONT_6X10);
        if ui.mode != PowerMode::Normal {
            draw(
                fb,
                if ui.mode == PowerMode::Eco {
                    "ECO"
                } else {
                    "SOS"
                },
                70,
                2,
                &FONT_6X10,
            );
        }
        if ui.time_known && !ui.time_synced {
            draw(fb, "~", 90, 2, &FONT_6X10);
        }
        draw(fb, clock.as_str(), 96, 2, &FONT_6X10);
    }

    // Temperature: the biggest number on the screen.
    let mut temp = StrBuf::<12>::new();
    match ui.temp_c {
        Some(value) => {
            let _ = bfmt::fmt_temp(&mut temp, value);
            let _ = temp.write_str("C");
        }
        None => {
            let _ = temp.write_str("--.-C");
        }
    }
    draw(fb, temp.as_str(), 0, 10, &FONT_10X20);
    let temp_arrow_x = 2 + temp.as_str().len() as i32 * 10;
    draw(fb, ui.temp_trend.arrow(), temp_arrow_x, 15, &FONT_6X10);

    // Pressure, absolute station pressure in whole hPa (the declared error is
    // +/-1 hPa, so tenths would be false precision).
    let mut pressure = StrBuf::<12>::new();
    match ui.pressure_hpa {
        Some(value) => {
            let _ = write!(pressure, "{}", barnowl_core::round_i32(value));
        }
        None => {
            let _ = pressure.write_str("----");
        }
    }
    draw(fb, pressure.as_str(), 70, 15, &FONT_6X10);
    draw(fb, "hPa", 96, 15, &FONT_6X10);
    draw(fb, ui.pressure_trend.arrow(), 116, 15, &FONT_6X10);

    // Humidity and battery share the middle row.
    let mut humidity = StrBuf::<12>::new();
    match ui.rh_pct {
        Some(value) => {
            let _ = write!(humidity, "HR {}%", barnowl_core::round_i32(value));
        }
        None => {
            let _ = humidity.write_str("HR --%");
        }
    }
    draw(fb, humidity.as_str(), 0, 34, &FONT_6X10);
    draw(fb, ui.rh_trend.arrow(), 44, 34, &FONT_6X10);

    let mut battery = StrBuf::<16>::new();
    if let Some(pct) = ui.battery_pct {
        let _ = write!(battery, "BAT {pct}%");
    } else if ui.usb_powered {
        let _ = battery.write_str("USB");
    } else {
        let _ = battery.write_str("SIN BAT");
    }
    draw(fb, battery.as_str(), 58, 34, &FONT_6X10);
    if let Some(days) = ui.battery_days {
        let mut days_buf = StrBuf::<8>::new();
        let _ = bfmt::fmt_days(&mut days_buf, days);
        let _ = days_buf.write_str("d");
        draw(fb, days_buf.as_str(), 108, 34, &FONT_6X10);
    }

    // Bottom strip: alerts win over history.
    if let Some(alert) = ui.alerts.primary() {
        Rectangle::new(Point::new(0, 46), Size::new(OLED_WIDTH, 18))
            .into_styled(PrimitiveStyle::with_fill(BinaryColor::On))
            .draw(fb)
            .ok();
        let mut banner = StrBuf::<28>::new();
        let _ = write!(banner, "! {}", alert.message);
        draw_inverted(fb, banner.as_str(), 2, 50, &FONT_6X10);
        if ui.alerts.count() > 1 {
            let mut count = StrBuf::<8>::new();
            let _ = write!(count, "+{}", ui.alerts.count() - 1);
            draw_inverted(fb, count.as_str(), 116, 50, &FONT_6X10);
        }
    } else {
        draw_pressure_history(fb, history, ui.now);
    }
}

fn draw(
    fb: &mut FrameBuffer,
    value: &str,
    x: i32,
    y: i32,
    font: &'static embedded_graphics::mono_font::MonoFont<'static>,
) {
    Text::with_text_style(
        value,
        Point::new(x, y),
        text_style(font),
        TextStyleBuilder::new().baseline(Baseline::Top).build(),
    )
    .draw(fb)
    .ok();
}

fn draw_inverted(
    fb: &mut FrameBuffer,
    value: &str,
    x: i32,
    y: i32,
    font: &'static embedded_graphics::mono_font::MonoFont<'static>,
) {
    Text::with_text_style(
        value,
        Point::new(x, y),
        text_style_inverted(font),
        TextStyleBuilder::new().baseline(Baseline::Top).build(),
    )
    .draw(fb)
    .ok();
}

/// Six hours of pressure as a sparkline in the bottom 13 pixels.
fn draw_pressure_history(fb: &mut FrameBuffer, history: &History, now: u32) {
    let cutoff = now.saturating_sub(6 * 3600);
    let mut values = [0i32; 96];
    let mut count = 0usize;
    for sample in history.iter() {
        if count >= values.len() {
            break;
        }
        if sample.ts != 0 && sample.ts >= cutoff && sample.sensor_ok() {
            values[count] = barnowl_core::round_i32(sample.press_hpa() * 10.0);
            count += 1;
        }
    }
    if count < 2 {
        draw(fb, "sin historial", 2, 51, &FONT_6X10);
        return;
    }
    let mut min = values[0];
    let mut max = values[0];
    for value in &values[..count] {
        min = min.min(*value);
        max = max.max(*value);
    }
    if max - min < 5 {
        // Less than 0.5 hPa of variation: draw a flat line instead of
        // amplifying sensor noise into a dramatic mountain range.
        max = min + 5;
    }
    let left = 0i32;
    let right = 127i32;
    let top = 48i32;
    let bottom = 62i32;
    let span = (max - min).max(1);
    let mut previous: Option<Point> = None;
    for index in 0..count {
        let x = left + (index as i32 * (right - left)) / (count as i32 - 1).max(1);
        let y = bottom - ((values[index] - min) * (bottom - top)) / span;
        let point = Point::new(x, y);
        if let Some(previous) = previous {
            Line::new(previous, point)
                .into_styled(PrimitiveStyle::with_stroke(BinaryColor::On, 1))
                .draw(fb)
                .ok();
        }
        previous = Some(point);
    }
    if let Some(last) = previous {
        Rectangle::new(
            Point::new(last.x.saturating_sub(1), last.y.saturating_sub(1)),
            Size::new(3, 3),
        )
        .into_styled(PrimitiveStyle::with_fill(BinaryColor::On))
        .draw(fb)
        .ok();
    }
}
