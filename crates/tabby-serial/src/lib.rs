pub mod session;

pub use session::{
    SerialSession, SerialConfig, DataBitsConfig, ParityConfig, StopBitsConfig, FlowControlConfig,
    PortInfo, list_ports,
};