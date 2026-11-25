use thiserror::Error;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum Error {
    #[error("transport error: {0}")]
    Transport(String),
    #[error("connection closed")]
    Disconnected,
    #[error("no reply to opcode {opcode:#04x}")]
    Timeout { opcode: u8 },
    #[error("device rejected opcode {opcode:#04x} with status {status}")]
    Status { opcode: u8, status: u8 },
    #[error("device did not apply the change")]
    NotApplied,
    #[error("the earbuds switched back: {0}")]
    Reverted(&'static str),
    #[error("unexpected reply: {0}")]
    Protocol(String),
    #[error("{0} is not supported by this model")]
    Unsupported(&'static str),
    #[error("refusing to send destructive opcode {0:#04x}")]
    Refused(u8),
    #[error("invalid value: {0}")]
    InvalidValue(String),
}
