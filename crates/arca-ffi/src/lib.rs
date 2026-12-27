//! Zero-cost C ABI Native Interoperability library for Arca.

pub mod abi;
pub mod c_import;
pub mod cgo;
pub mod resolver;

pub use abi::{CallingConvention, CPrimitive, CStructField, CStructLayout};
pub use c_import::{import_c_header_file, parse_c_header_prototypes};
pub use cgo::{extract_cgo_unit, CgoDirective, CgoFunction, CgoParam, CgoUnit};
pub use resolver::{ExternFn, FfiResolver};
