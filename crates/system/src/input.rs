//! The numbers of input events. An event that follows from another, as the focus that a press gives,
//! carries the other's number and an index of its own.

pub mod abi {
    pub fn derived_serial(source: u64, index: u32) -> Option<u64> {
        if source == 0 || source >= 1 << 40 || index == 0 || index >= 1 << 22 {
            return None;
        }
        Some((3 << 62) | (source << 22) | index as u64)
    }
    pub fn derived_source(serial: u64) -> Option<(u64, u32)> {
        if serial >> 62 != 3 {
            return None;
        }
        let source = (serial & ((1 << 62) - 1)) >> 22;
        let index = (serial & ((1 << 22) - 1)) as u32;
        (source != 0 && index != 0).then_some((source, index))
    }
    /// Where a number stands in the order of the input. One that the system made by itself has no place.
    pub fn source_order(serial: u64) -> Option<(u64, u32)> {
        derived_source(serial).or_else(|| (serial != 0 && serial >> 63 == 0).then_some((serial, 0)))
    }
    pub fn advance_watermark(previous: u64, handled: u64) -> u64 {
        if source_order(handled) > source_order(previous) { handled } else { previous }
    }
}
