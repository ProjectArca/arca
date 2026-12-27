//! `arca-linker`: Self-contained hybrid linker, pure-Rust static `.a` archiver,
//! and pure-Rust Apple Silicon Mach-O Ad-Hoc Code Signer.

pub mod ar;
pub mod linker;
pub mod macho_sign;
pub mod sha256;

pub use ar::write_static_archive;
pub use linker::{find_linker, link_native, LinkOptions, ResolvedLinker};
pub use macho_sign::{sign_macho_adhoc, sign_macho_adhoc_bytes};
