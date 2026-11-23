//! RCSP opcodes.

pub const DATA: u8 = 0x01;
pub const GET_TARGET_INFO: u8 = 0x03;
pub const GET_SYS_INFO: u8 = 0x07;
pub const SET_SYS_INFO: u8 = 0x08;
pub const SYS_INFO_AUTO_UPDATE: u8 = 0x09;
pub const SET_ADV_INFO: u8 = 0xC0;
pub const GET_ADV_INFO: u8 = 0xC1;
pub const ADV_DEVICE_NOTIFY: u8 = 0xC2;
pub const ADV_NOTIFY_SETTINGS: u8 = 0xC3;
pub const ADV_DEVICE_REQUEST: u8 = 0xC4;
pub const ADV_SYSTEM_OPERATION: u8 = 0xC5;
pub const REBOOT: u8 = 0xE7;
pub const CUSTOM: u8 = 0xFF;

/// Opcodes that can reset, reboot, erase pairings or start a firmware update.
///
/// Nothing in QBuds sends these. The session layer refuses them as a last line of defence.
pub fn is_destructive(op: u8) -> bool {
    matches!(op, ADV_SYSTEM_OPERATION | REBOOT | 0xD0..=0xE6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destructive_set() {
        for op in [0xC5, 0xE7, 0xD0, 0xE6] {
            assert!(is_destructive(op), "{op:#x}");
        }
        for op in [GET_ADV_INFO, SET_ADV_INFO, GET_SYS_INFO, SET_SYS_INFO, ADV_DEVICE_REQUEST] {
            assert!(!is_destructive(op), "{op:#x}");
        }
    }
}
