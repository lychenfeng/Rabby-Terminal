/// Zmodem protocol detection and basic capture (FR-SSH12, T-D03).
///
/// This is a P2 best-effort implementation: it detects Zmodem (rz/sz)
/// transfer initiation in the output stream and notifies the user. Full
/// Zmodem file transfer (rz/sz) is a future enhancement.

/// Zmodem start strings detected in the output stream.
const ZMODEM_SEND_INIT: &[u8] = b"**B00";
const ZMODEM_RZ_INIT: &[u8] = b"rz\r";
const ZMODEM_SZ_INIT: &[u8] = b"sz\r";
const ZMODEM_CRCCONST: &[u8] = b"**";

/// The result of scanning a byte stream for Zmodem activity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZmodemEvent {
    /// A Zmodem send (sz) was detected — the remote is sending a file.
    SendDetected,
    /// A Zmodem receive (rz) was detected — the remote wants to receive a file.
    ReceiveDetected,
    /// A Zmodem stream header (CRCCONST) was detected.
    StreamHeader,
}

/// Scan a chunk of output for Zmodem protocol signatures.
///
/// Returns detected events. This is a heuristic scan, not a full protocol
/// implementation — it looks for the canonical Zmodem start strings.
pub fn scan_for_zmodem(data: &[u8]) -> Vec<ZmodemEvent> {
    let mut events = Vec::new();

    // Look for Zmodem stream headers (** followed by more data).
    if let Some(pos) = find_subsequence(data, ZMODEM_CRCCONST) {
        // Make sure it's not just a literal "**" in normal text by checking
        // that it's followed by typical Zmodem header bytes.
        if pos + 2 < data.len() {
            let next = data[pos + 2];
            // Zmodem headers typically start with 'B' (batch), 'Y' (blob),
            // or other control characters.
            if next == b'B' || next == b'Y' || next == b'Z' || next == b'-' {
                events.push(ZmodemEvent::StreamHeader);
            }
        }
    }

    // Look for rz/sz initiation.
    if contains_subsequence(data, ZMODEM_RZ_INIT) {
        events.push(ZmodemEvent::ReceiveDetected);
    }
    if contains_subsequence(data, ZMODEM_SZ_INIT) {
        events.push(ZmodemEvent::SendDetected);
    }

    events
}

/// Check if a byte sequence contains another byte sequence.
fn contains_subsequence(haystack: &[u8], needle: &[u8]) -> bool {
    find_subsequence(haystack, needle).is_some()
}

/// Find the first occurrence of `needle` in `haystack`.
fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (0..=(haystack.len() - needle.len())).find(|&i| &haystack[i..i + needle.len()] == needle)
}

/// A Zmodem transfer monitor that can be fed terminal output.
pub struct ZmodemMonitor {
    detected: Vec<ZmodemEvent>,
}

impl ZmodemMonitor {
    pub fn new() -> Self {
        Self {
            detected: Vec::new(),
        }
    }

    /// Feed terminal output bytes; returns any newly detected Zmodem events.
    pub fn feed(&mut self, data: &[u8]) -> Vec<ZmodemEvent> {
        let events = scan_for_zmodem(data);
        self.detected.extend(events.clone());
        events
    }

    /// All events detected so far.
    pub fn events(&self) -> &[ZmodemEvent] {
        &self.detected
    }

    /// Whether any Zmodem activity has been detected.
    pub fn has_activity(&self) -> bool {
        !self.detected.is_empty()
    }

    /// Clear detected events.
    pub fn clear(&mut self) {
        self.detected.clear();
    }
}

impl Default for ZmodemMonitor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scan_no_zmodem() {
        let events = scan_for_zmodem(b"hello world\nls -la\n");
        assert!(events.is_empty());
    }

    #[test]
    fn test_scan_sz_detection() {
        let events = scan_for_zmodem(b"Sending file: sz\r");
        assert!(events.contains(&ZmodemEvent::SendDetected));
    }

    #[test]
    fn test_scan_rz_detection() {
        let events = scan_for_zmodem(b"rz\r");
        assert!(events.contains(&ZmodemEvent::ReceiveDetected));
    }

    #[test]
    fn test_scan_stream_header() {
        // Zmodem header: ** followed by 'B' (batch send).
        let events = scan_for_zmodem(b"\x00**B0123456789abcdef");
        assert!(events.contains(&ZmodemEvent::StreamHeader));
    }

    #[test]
    fn test_scan_double_star_not_header() {
        // A literal "**" in normal text should not trigger.
        let events = scan_for_zmodem(b"echo ** bold **\n");
        assert!(events.is_empty());
    }

    #[test]
    fn test_monitor_feed() {
        let mut monitor = ZmodemMonitor::new();
        assert!(!monitor.has_activity());

        let events = monitor.feed(b"sz\r");
        assert!(!events.is_empty());
        assert!(monitor.has_activity());
        assert_eq!(monitor.events().len(), events.len());
    }

    #[test]
    fn test_monitor_clear() {
        let mut monitor = ZmodemMonitor::new();
        monitor.feed(b"sz\r");
        assert!(monitor.has_activity());
        monitor.clear();
        assert!(!monitor.has_activity());
    }

    #[test]
    fn test_find_subsequence() {
        assert_eq!(find_subsequence(b"hello world", b"world"), Some(6));
        assert_eq!(find_subsequence(b"hello", b"xyz"), None);
        assert_eq!(find_subsequence(b"", b"a"), None);
        assert_eq!(find_subsequence(b"abc", b""), None);
    }
}