use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serialport::{DataBits, FlowControl, Parity, SerialPort, StopBits};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Serial port configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialConfig {
    pub port_name: String,
    pub baud_rate: u32,
    pub data_bits: DataBitsConfig,
    pub parity: ParityConfig,
    pub stop_bits: StopBitsConfig,
    pub flow_control: FlowControlConfig,
}

impl Default for SerialConfig {
    fn default() -> Self {
        Self {
            port_name: String::new(),
            baud_rate: 9600,
            data_bits: DataBitsConfig::Eight,
            parity: ParityConfig::None,
            stop_bits: StopBitsConfig::One,
            flow_control: FlowControlConfig::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DataBitsConfig {
    Five,
    Six,
    Seven,
    #[default]
    Eight,
}

impl From<DataBitsConfig> for DataBits {
    fn from(c: DataBitsConfig) -> Self {
        match c {
            DataBitsConfig::Five => DataBits::Five,
            DataBitsConfig::Six => DataBits::Six,
            DataBitsConfig::Seven => DataBits::Seven,
            DataBitsConfig::Eight => DataBits::Eight,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ParityConfig {
    #[default]
    None,
    Odd,
    Even,
}

impl From<ParityConfig> for Parity {
    fn from(c: ParityConfig) -> Self {
        match c {
            ParityConfig::None => Parity::None,
            ParityConfig::Odd => Parity::Odd,
            ParityConfig::Even => Parity::Even,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StopBitsConfig {
    #[default]
    One,
    Two,
}

impl From<StopBitsConfig> for StopBits {
    fn from(c: StopBitsConfig) -> Self {
        match c {
            StopBitsConfig::One => StopBits::One,
            StopBitsConfig::Two => StopBits::Two,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FlowControlConfig {
    #[default]
    None,
    Hardware,
    Software,
}

impl From<FlowControlConfig> for FlowControl {
    fn from(c: FlowControlConfig) -> Self {
        match c {
            FlowControlConfig::None => FlowControl::None,
            FlowControlConfig::Hardware => FlowControl::Hardware,
            FlowControlConfig::Software => FlowControl::Software,
        }
    }
}

/// Information about an available serial port.
#[derive(Debug, Clone)]
pub struct PortInfo {
    pub name: String,
    pub port_type: String,
}

/// List available serial ports.
pub fn list_ports() -> Result<Vec<PortInfo>> {
    let ports = serialport::available_ports().context("Failed to list serial ports")?;
    Ok(ports
        .into_iter()
        .map(|p| PortInfo {
            name: p.port_name,
            port_type: format!("{:?}", p.port_type),
        })
        .collect())
}

/// An open serial port session.
pub struct SerialSession {
    port: Arc<Mutex<Box<dyn SerialPort>>>,
    config: SerialConfig,
    reader_thread: Option<std::thread::JoinHandle<()>>,
    running: Arc<Mutex<bool>>,
}

impl SerialSession {
    /// Open a serial port with the given configuration.
    pub fn open(config: SerialConfig) -> Result<Self> {
        let port = serialport::new(&config.port_name, config.baud_rate)
            .data_bits(config.data_bits.into())
            .parity(config.parity.into())
            .stop_bits(config.stop_bits.into())
            .flow_control(config.flow_control.into())
            .timeout(Duration::from_millis(50))
            .open()
            .with_context(|| format!("Failed to open serial port {}", config.port_name))?;

        Ok(Self {
            port: Arc::new(Mutex::new(port)),
            config,
            reader_thread: None,
            running: Arc::new(Mutex::new(false)),
        })
    }

    /// Write bytes to the serial port.
    pub fn write(&self, data: &[u8]) -> Result<()> {
        let mut port = self
            .port
            .lock()
            .map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        port.write_all(data)
            .context("Failed to write to serial port")?;
        port.flush().context("Failed to flush serial port")?;
        Ok(())
    }

    /// Read available bytes from the serial port (blocking, with timeout).
    pub fn read(&self, buffer: &mut [u8]) -> Result<usize> {
        let mut port = self
            .port
            .lock()
            .map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        port.read(buffer).context("Failed to read from serial port")
    }

    /// Start a background reader thread that feeds data to the callback.
    pub fn start_reader<F>(&mut self, mut callback: F) -> Result<()>
    where
        F: FnMut(Vec<u8>) + Send + 'static,
    {
        let port = self.port.clone();
        let running = self.running.clone();
        *running.lock().unwrap() = true;

        let handle = std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                if !*running.lock().unwrap() {
                    break;
                }
                let result = {
                    let mut port = port.lock().unwrap();
                    port.read(&mut buf)
                };
                match result {
                    Ok(0) => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Ok(n) => {
                        callback(buf[..n].to_vec());
                    }
                    Err(e) => {
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut
                        {
                            std::thread::sleep(Duration::from_millis(10));
                        } else {
                            break;
                        }
                    }
                }
            }
        });

        self.reader_thread = Some(handle);
        Ok(())
    }

    /// Stop the background reader thread.
    pub fn stop_reader(&mut self) {
        *self.running.lock().unwrap() = false;
        if let Some(handle) = self.reader_thread.take() {
            let _ = handle.join();
        }
    }

    pub fn config(&self) -> &SerialConfig {
        &self.config
    }
}

impl Drop for SerialSession {
    fn drop(&mut self) {
        self.stop_reader();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_serial_config_default() {
        let config = SerialConfig::default();
        assert_eq!(config.baud_rate, 9600);
        assert_eq!(config.data_bits, DataBitsConfig::Eight);
        assert_eq!(config.parity, ParityConfig::None);
        assert_eq!(config.stop_bits, StopBitsConfig::One);
        assert_eq!(config.flow_control, FlowControlConfig::None);
    }

    #[test]
    fn test_serial_config_serde() {
        let config = SerialConfig {
            port_name: "/dev/tty.usbserial-1234".to_string(),
            baud_rate: 115200,
            data_bits: DataBitsConfig::Eight,
            parity: ParityConfig::None,
            stop_bits: StopBitsConfig::One,
            flow_control: FlowControlConfig::None,
        };
        let json = serde_json::to_string(&config).unwrap();
        let deserialized: SerialConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.port_name, "/dev/tty.usbserial-1234");
        assert_eq!(deserialized.baud_rate, 115200);
    }

    #[test]
    fn test_data_bits_conversion() {
        assert_eq!(DataBits::from(DataBitsConfig::Five), DataBits::Five);
        assert_eq!(DataBits::from(DataBitsConfig::Eight), DataBits::Eight);
    }

    #[test]
    fn test_parity_conversion() {
        assert_eq!(Parity::from(ParityConfig::None), Parity::None);
        assert_eq!(Parity::from(ParityConfig::Odd), Parity::Odd);
        assert_eq!(Parity::from(ParityConfig::Even), Parity::Even);
    }

    #[test]
    fn test_stop_bits_conversion() {
        assert_eq!(StopBits::from(StopBitsConfig::One), StopBits::One);
        assert_eq!(StopBits::from(StopBitsConfig::Two), StopBits::Two);
    }

    #[test]
    fn test_flow_control_conversion() {
        assert_eq!(
            FlowControl::from(FlowControlConfig::None),
            FlowControl::None
        );
        assert_eq!(
            FlowControl::from(FlowControlConfig::Hardware),
            FlowControl::Hardware
        );
    }

    #[test]
    fn test_list_ports() {
        // Should not panic even if no ports are available.
        let _ports = list_ports();
    }
}
