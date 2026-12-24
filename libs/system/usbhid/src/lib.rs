//! USB input devices (HID 1.11), the part that needs no hardware: which bits of its reports a mouse,
//! a tablet or a touch screen has its position, wheels and buttons in, from the report descriptor.
//! The device wrote that descriptor, so nothing in it is taken for granted.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::vec::Vec;

/// Usages as (page << 16 | id).
const USAGE_X: u32 = 0x0001_0030;
const USAGE_Y: u32 = 0x0001_0031;
const USAGE_WHEEL: u32 = 0x0001_0038;
/// Consumer page AC Pan: the horizontal wheel or tilt.
const USAGE_AC_PAN: u32 = 0x000C_0238;
const PAGE_BUTTON: u32 = 0x0009;

/// More than a pointer has. A descriptor could ask for hundreds of thousands.
const MAX_FIELDS: usize = 1024;
/// No report is as long as this many bits.
const MAX_BITS: u32 = 8 * 1024;

/// One input field of a report.
#[derive(Clone, Copy, Debug, Default)]
pub struct Field {
    pub report_id: u8,
    /// Bit offset within the report (after the report id byte).
    pub bit: u32,
    pub size: u32,
    pub usage: u32,
    pub relative: bool,
    pub min: i32,
    pub max: i32,
}

impl Field {
    /// Its value in a report without the id; `None` if the report is too short.
    pub fn extract(&self, data: &[u8]) -> Option<i32> {
        if self.size == 0 || self.size > 32 || self.bit.checked_add(self.size)?.div_ceil(8) as usize > data.len() {
            return None;
        }
        let mut v: u64 = 0;
        for i in 0..self.size {
            let b = self.bit + i;
            if data[(b / 8) as usize] >> (b % 8) & 1 != 0 {
                v |= 1 << i;
            }
        }
        if self.min < 0 && self.size < 32 && v & (1 << (self.size - 1)) != 0 {
            v |= !0u64 << self.size; // sign-extend
        }
        Some(v as i64 as i32)
    }
}

#[derive(Clone, Copy, Default)]
struct Globals {
    page: u32,
    lmin: i32,
    lmax: i32,
    size: u32,
    count: u32,
    id: u8,
}

/// Parse the variable input fields of a report descriptor. Returns the
/// fields and whether the device uses report ids.
pub fn parse_report_desc(d: &[u8]) -> (Vec<Field>, bool) {
    let mut fields = Vec::new();
    let mut g = Globals::default();
    let mut stack: Vec<Globals> = Vec::new();
    let mut usages: Vec<u32> = Vec::new();
    let (mut umin, mut umax): (Option<u32>, Option<u32>) = (None, None);
    let mut offsets = [0u32; 256];
    let mut uses_ids = false;
    let mut i = 0;
    while i < d.len() {
        let b = d[i];
        if b == 0xfe {
            // long item
            let n = d.get(i + 1).copied().unwrap_or(0) as usize;
            i += 3 + n;
            continue;
        }
        let size = [0, 1, 2, 4][(b & 3) as usize];
        if i + 1 + size > d.len() {
            break;
        }
        let data = &d[i + 1..i + 1 + size];
        let mut u: u32 = 0;
        for (k, &x) in data.iter().enumerate() {
            u |= (x as u32) << (8 * k);
        }
        let s: i32 = match size {
            1 => u as u8 as i8 as i32,
            2 => u as u16 as i16 as i32,
            _ => u as i32,
        };
        let full_usage = |u: u32, page: u32| if size == 4 { u } else { page << 16 | u };
        match ((b >> 2) & 3, b >> 4) {
            (0, 8) => {
                // Input
                let constant = u & 1 != 0;
                let variable = u & 2 != 0;
                let relative = u & 4 != 0;
                for k in 0..g.count {
                    let bit = offsets[g.id as usize].saturating_add(k.saturating_mul(g.size));
                    if constant || !variable || !(1..=32).contains(&g.size) || bit > MAX_BITS - g.size || fields.len() == MAX_FIELDS {
                        break;
                    }
                    let usage = if let (Some(lo), Some(hi)) = (umin, umax) {
                        lo.saturating_add(k).min(hi)
                    } else {
                        usages.get(k as usize).or(usages.last()).copied().unwrap_or(0)
                    };
                    fields.push(Field { report_id: g.id, bit, size: g.size, usage, relative, min: g.lmin, max: g.lmax });
                }
                let offset = &mut offsets[g.id as usize];
                *offset = offset.saturating_add(g.size.saturating_mul(g.count));
                usages.clear();
                (umin, umax) = (None, None);
            }
            (0, _) => {
                // Output, Feature, Collection, End Collection
                usages.clear();
                (umin, umax) = (None, None);
            }
            (1, 0) => g.page = u,
            (1, 1) => g.lmin = s,
            (1, 2) => g.lmax = if g.lmin < 0 { s } else { u as i32 },
            (1, 7) => g.size = u,
            (1, 8) => {
                g.id = u as u8;
                uses_ids = true;
            }
            (1, 9) => g.count = u.min(256),
            (1, 10) => stack.push(g),
            (1, 11) => g = stack.pop().unwrap_or(g),
            (2, 0) => usages.push(full_usage(u, g.page)),
            (2, 1) => umin = Some(full_usage(u, g.page)),
            (2, 2) => umax = Some(full_usage(u, g.page)),
            _ => {}
        }
        i += 1 + size;
    }
    (fields, uses_ids)
}

/// Where the pointer data lives in a report.
#[derive(Clone, Debug)]
pub struct PointerLayout {
    pub report_id: u8,
    pub uses_ids: bool,
    pub x: Field,
    pub y: Field,
    pub wheel: Option<Field>,
    pub pan: Option<Field>,
    /// Button fields (usage 1 = left, 2 = right, 3 = middle).
    pub buttons: Vec<Field>,
}

impl PointerLayout {
    pub fn from_fields(fields: &[Field], uses_ids: bool) -> Option<PointerLayout> {
        let x = *fields.iter().find(|f| f.usage == USAGE_X)?;
        let y = *fields.iter().find(|f| f.usage == USAGE_Y && f.report_id == x.report_id)?;
        let wheel = fields.iter().find(|f| f.usage == USAGE_WHEEL && f.report_id == x.report_id).copied();
        let pan = fields.iter().find(|f| f.usage == USAGE_AC_PAN && f.report_id == x.report_id).copied();
        let buttons = fields.iter().filter(|f| f.usage >> 16 == PAGE_BUTTON && f.report_id == x.report_id).copied().collect();
        Some(PointerLayout { report_id: x.report_id, uses_ids, x, y, wheel, pan, buttons })
    }

    /// QEMU usb-tablet: buttons(8), x(16), y(16), wheel(8), no report id.
    pub fn qemu_tablet() -> PointerLayout {
        let f = |bit, size, usage, relative, min, max| Field { report_id: 0, bit, size, usage, relative, min, max };
        PointerLayout {
            report_id: 0,
            uses_ids: false,
            x: f(8, 16, USAGE_X, false, 0, 0x7fff),
            y: f(24, 16, USAGE_Y, false, 0, 0x7fff),
            wheel: Some(f(40, 8, USAGE_WHEEL, true, -127, 127)),
            pan: None,
            buttons: (0..3).map(|i| f(i, 1, PAGE_BUTTON << 16 | (i + 1), false, 0, 1)).collect(),
        }
    }
}
