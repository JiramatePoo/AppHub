//! Network state from the Network List Manager: internet connectivity and metered cost. Needs a COM apartment.

use windows::Win32::Networking::NetworkListManager::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::Interface;

/// Internet state for the auto-run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Net {
    Offline,
    /// Anything but "unrestricted" cost (fixed/variable plans, over or near the data limit, roaming).
    Metered,
    Unmetered,
}

/// Cost word: low bits are the plan (unrestricted/fixed/variable), high bits are flags. Only a plain unrestricted
/// cost with no flags counts as unmetered.
pub fn is_metered(cost: u32) -> bool {
    cost != NLM_CONNECTION_COST_UNRESTRICTED.0 as u32
}

/// Current state; `Offline` when the API itself is unavailable.
pub fn state() -> Net {
    // SAFETY: COM initialised by the caller.
    unsafe {
        let Ok(nlm) = CoCreateInstance::<_, INetworkListManager>(&NetworkListManager, None, CLSCTX_ALL) else {
            return Net::Offline;
        };
        let conn = nlm.GetConnectivity().map(|c| c.0).unwrap_or(0);
        let internet = NLM_CONNECTIVITY_IPV4_INTERNET.0 | NLM_CONNECTIVITY_IPV6_INTERNET.0;
        if conn & internet == 0 {
            return Net::Offline;
        }
        let mut cost = 0u32;
        let metered = nlm
            .cast::<INetworkCostManager>()
            .and_then(|m| m.GetCost(&mut cost, std::ptr::null()))
            .map(|_| is_metered(cost))
            .unwrap_or(false);
        if metered { Net::Metered } else { Net::Unmetered }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cost_words() {
        assert!(!is_metered(1), "unrestricted");
        assert!(is_metered(2), "fixed");
        assert!(is_metered(4), "variable");
        assert!(is_metered(1 | 0x40000), "unrestricted but roaming");
    }
}
