//! Capability trait checking, vtable generation, effect propagation, and host capability security.

pub mod checker;
pub mod effects;
pub mod host;
pub mod model;

pub use checker::CapabilityRegistry;
pub use effects::EffectChecker;
pub use host::{CapViolation, CapabilityGrant, CapabilityGraph, DepCapSpec, HostCap, PackageCapNode};
pub use model::{CapabilityDef, CapabilityVTable, ImplBlock, MethodSlot};
