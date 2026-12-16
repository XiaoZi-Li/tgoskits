#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PortState {
    #[default]
    Uninit,
    Reseted,
    Probed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortAction {
    None,
    Disconnect,
    Enumerate,
}

impl PortState {
    /// A latched change can span both edges of a quick replug. Publish the
    /// removal before resetting a replacement, even when CCS is already set.
    pub fn observe(&mut self, connected: bool, changed: bool) -> PortAction {
        if *self == Self::Probed && (!connected || changed) {
            *self = Self::Uninit;
            return PortAction::Disconnect;
        }
        if *self == Self::Uninit && connected {
            return PortAction::Enumerate;
        }
        PortAction::None
    }

    /// Only Core knows when the new topology entry was actually installed.
    pub fn addressed(&mut self) {
        *self = Self::Probed;
    }
}

#[cfg(test)]
mod tests {
    use super::{PortAction::*, PortState};

    #[test]
    fn replace_coalesced_device_before_addressing_again() {
        let mut port = PortState::default();
        assert_eq!(port.observe(true, true), Enumerate);
        port.addressed();
        assert_eq!(port.observe(true, false), None);
        assert_eq!(port.observe(true, true), Disconnect);
        assert_eq!(port.observe(true, false), Enumerate);
        port.addressed();
        assert_eq!(port.observe(false, true), Disconnect);
        assert_eq!(port.observe(false, false), None);
    }

    #[test]
    fn failed_address_is_retried_without_another_change() {
        let mut port = PortState::default();
        assert_eq!(port.observe(true, true), Enumerate);
        // No commit: address assignment failed after C_CONNECTION was cleared.
        assert_eq!(port.observe(true, false), Enumerate);
        port.addressed();
        assert_eq!(port.observe(true, false), None);
    }
}
