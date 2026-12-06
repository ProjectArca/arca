//! Arca Intermediate Representation (AIR) library.

pub mod builder;
pub mod nodes;
pub mod opt;
pub mod verifier;

pub use builder::AirBuilder;
pub use builder::annotation_to_type;
pub use nodes::*;
pub use opt::AirOptimizer;
pub use verifier::AirVerifier;
