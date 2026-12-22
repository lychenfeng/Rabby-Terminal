use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// Telnet connection configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelnetConfig {
    pub host: String,
    pub port: u16,
}

impl Default for TelnetConfig {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 23,
        }
    }
}

/// Telnet protocol commands (RFC 854).
pub mod command {
    pub const IAC: u8 = 255;
    pub const SE: u8 = 240;
    pub const NOP: u8 = 241;
    pub const DATA: u8 = 244;
    // Option negotiation
    pub const WILL: u8 = 251;
    pub const WONT: u8 = 252;
    pub const DO: u8 = 253;
    pub const DONT: u8 = 254;
    // Options
    pub const OPTION_BINARY: u8 = 0;
    pub const OPTION_ECHO: u8 = 1;
    pub const OPTION_NAWS: u8 = 31;
    pub const OPTION_TTYPE: u8 = 24;
    pub const OPTION_TSPEED: u8 = 32;
    pub const OPTION_LINEMODE: u8 = 34;
    pub const OPTION_XDISPLOC: u8 = 35;
    pub const OPTION_NEW_ENVIRON: u8 = 39;
}

/// IAC (Interpret As Command) sequences to send in response to negotiation.
pub struct TelnetResponder;

impl TelnetResponder {
    /// Respond to a DO option with WONT (we don't support it).
    pub fn wont(option: u8) -> Vec<u8> {
        vec![command::IAC, command::WONT, option]
    }

    /// Respond to a WILL option with DONT (we don't want it).
    pub fn dont(option: u8) -> Vec<u8> {
        vec![command::IAC, command::DONT, option]
    }

    /// Respond to a DO ECHO with WONT (let the server echo).
    pub fn reject_echo() -> Vec<u8> {
        Self::wont(command::OPTION_ECHO)
    }

    /// Accept binary mode.
    pub fn accept_binary() -> Vec<u8> {
        vec![command::IAC, command::WILL, command::OPTION_BINARY]
    }
}

/// Parse incoming bytes, separating telnet commands from data.
/// Returns (data_bytes, commands_to_respond).
pub fn parse_telnet_stream(input: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut data = Vec::new();
    let mut responses = Vec::new();
    let mut i = 0;

    while i < input.len() {
        if input[i] == command::IAC {
            if i + 1 >= input.len() {
                break;
            }
            match input[i + 1] {
                command::WILL | command::WONT | command::DO | command::DONT => {
                    if i + 2 < input.len() {
                        let option = input[i + 2];
                        let response = match input[i + 1] {
                            command::DO => TelnetResponder::wont(option),
                            command::WILL => TelnetResponder::dont(option),
                            _ => Vec::new(),
                        };
                        if !response.is_empty() {
                            responses.push(response);
                        }
                        i += 3;
                    } else {
                        i += 2;
                    }
                }
                command::IAC => {
                    // Escaped IAC (0xFF 0xFF = literal 0xFF)
                    data.push(command::IAC);
                    i += 2;
                }
                command::SE => {
                    // Subnegotiation end - skip
                    i += 2;
                }
                _ => {
                    // Other commands - skip for now
                    i += 2;
                }
            }
        } else {
            data.push(input[i]);
            i += 1;
        }
    }

    (data, responses)
}

/// An active telnet session (TCP connection with IAC handling).
pub struct TelnetSession {
    stream: Arc<Mutex<Option<std::net::TcpStream>>>,
    config: TelnetConfig,
    reader_thread: Option<std::thread::JoinHandle<()>>,
    running: Arc<Mutex<bool>>,
}

impl TelnetSession {
    /// Connect to a telnet server.
    pub fn connect(config: TelnetConfig) -> Result<Self> {
        let addr = format!("{}:{}", config.host, config.port);
        let stream = std::net::TcpStream::connect(&addr)
            .with_context(|| format!("Failed to connect to telnet server {}", addr))?;
        stream
            .set_read_timeout(Some(std::time::Duration::from_millis(100)))
            .ok();

        Ok(Self {
            stream: Arc::new(Mutex::new(Some(stream))),
            config,
            reader_thread: None,
            running: Arc::new(Mutex::new(false)),
        })
    }

    /// Send data to the telnet server.
    pub fn write(&self, data: &[u8]) -> Result<()> {
        let mut stream = self
            .stream
            .lock()
            .map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        if let Some(ref mut s) = *stream {
            use std::io::Write;
            s.write_all(data)
                .context("Failed to write to telnet server")?;
            s.flush().ok();
            Ok(())
        } else {
            anyhow::bail!("Telnet session not connected")
        }
    }

    /// Start a background reader thread.
    pub fn start_reader<F>(&mut self, mut callback: F) -> Result<()>
    where
        F: FnMut(Vec<u8>) + Send + 'static,
    {
        let stream = self.stream.clone();
        let running = self.running.clone();
        *running.lock().unwrap() = true;

        let handle = std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                if !*running.lock().unwrap() {
                    break;
                }
                let result = {
                    let mut stream = stream.lock().unwrap();
                    match stream.as_mut() {
                        Some(s) => {
                            use std::io::Read;
                            s.read(&mut buf)
                        }
                        None => Err(std::io::Error::new(
                            std::io::ErrorKind::NotConnected,
                            "disconnected",
                        )),
                    }
                };
                match result {
                    Ok(0) => break,
                    Ok(n) => {
                        let (data, responses) = parse_telnet_stream(&buf[..n]);
                        // Send responses back.
                        if !responses.is_empty() {
                            let mut stream = stream.lock().unwrap();
                            if let Some(ref mut s) = *stream {
                                use std::io::Write;
                                for response in responses {
                                    let _ = s.write_all(&response);
                                }
                                let _ = s.flush();
                            }
                        }
                        if !data.is_empty() {
                            callback(data);
                        }
                    }
                    Err(e) => {
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut
                        {
                            continue;
                        }
                        break;
                    }
                }
            }
        });

        self.reader_thread = Some(handle);
        Ok(())
    }

    /// Stop the reader thread.
    pub fn stop_reader(&mut self) {
        *self.running.lock().unwrap() = false;
        if let Some(handle) = self.reader_thread.take() {
            let _ = handle.join();
        }
    }

    pub fn config(&self) -> &TelnetConfig {
        &self.config
    }
}

impl Drop for TelnetSession {
    fn drop(&mut self) {
        self.stop_reader();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_telnet_config_default() {
        let config = TelnetConfig::default();
        assert_eq!(config.host, "localhost");
        assert_eq!(config.port, 23);
    }

    #[test]
    fn test_parse_plain_data() {
        let (data, responses) = parse_telnet_stream(b"hello");
        assert_eq!(data, b"hello");
        assert!(responses.is_empty());
    }

    #[test]
    fn test_parse_escaped_iac() {
        // 0xFF 0xFF should become a single 0xFF in data.
        let (data, responses) = parse_telnet_stream(&[0xFF, 0xFF]);
        assert_eq!(data, vec![0xFF]);
        assert!(responses.is_empty());
    }

    #[test]
    fn test_parse_do_option() {
        // IAC DO ECHO -> should respond with WONT ECHO
        let input = [command::IAC, command::DO, command::OPTION_ECHO];
        let (data, responses) = parse_telnet_stream(&input);
        assert!(data.is_empty());
        assert_eq!(responses.len(), 1);
        assert_eq!(
            responses[0],
            vec![command::IAC, command::WONT, command::OPTION_ECHO]
        );
    }

    #[test]
    fn test_parse_will_option() {
        // IAC WILL BINARY -> should respond with DONT BINARY
        let input = [command::IAC, command::WILL, command::OPTION_BINARY];
        let (data, responses) = parse_telnet_stream(&input);
        assert!(data.is_empty());
        assert_eq!(responses.len(), 1);
        assert_eq!(
            responses[0],
            vec![command::IAC, command::DONT, command::OPTION_BINARY]
        );
    }

    #[test]
    fn test_parse_mixed_data_and_commands() {
        let input = [
            b'h',
            b'i',
            command::IAC,
            command::DO,
            command::OPTION_ECHO,
            b'!',
        ];
        let (data, responses) = parse_telnet_stream(&input);
        assert_eq!(data, b"hi!");
        assert_eq!(responses.len(), 1);
    }

    #[test]
    fn test_telnet_config_serde() {
        let config = TelnetConfig {
            host: "example.com".to_string(),
            port: 2323,
        };
        let json = serde_json::to_string(&config).unwrap();
        let deserialized: TelnetConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.host, "example.com");
        assert_eq!(deserialized.port, 2323);
    }

    #[test]
    fn test_responder_helpers() {
        assert_eq!(
            TelnetResponder::wont(command::OPTION_ECHO),
            vec![command::IAC, command::WONT, command::OPTION_ECHO]
        );
        assert_eq!(
            TelnetResponder::dont(command::OPTION_BINARY),
            vec![command::IAC, command::DONT, command::OPTION_BINARY]
        );
    }
}
