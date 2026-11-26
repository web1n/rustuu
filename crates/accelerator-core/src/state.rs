use rustuu_common::AccelerationPhase;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcceleratorSnapshot {
    pub connected: bool,
    pub bound: Option<bool>,
    pub connected_nodes: usize,
    pub phase: AccelerationPhase,
    pub game: Option<String>,
    pub zone: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum TunLifecycle {
    #[default]
    Idle = 0,
    Active = 1,
    CleanupPending = 2,
    Failed = 3,
}

impl TunLifecycle {
    pub(crate) const fn as_u8(self) -> u8 {
        self as u8
    }

    pub(crate) const fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Active,
            2 => Self::CleanupPending,
            3 => Self::Failed,
            0 => Self::Idle,
            _ => Self::CleanupPending,
        }
    }
}
