//! Capability trait checking, vtable generation, and host capability supply-chain security.

pub mod checker;
pub mod host;
pub mod model;

pub use checker::CapabilityRegistry;
pub use host::{CapViolation, CapabilityGrant, CapabilityGraph, DepCapSpec, HostCap, PackageCapNode};
pub use model::{CapabilityDef, CapabilityVTable, ImplBlock, MethodSlot};
