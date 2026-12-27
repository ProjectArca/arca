//! Canonical cross-platform target triple specification (`--target=<triple>`).

use std::str::FromStr;
use target_lexicon::Triple;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TargetSpec {
    pub triple: String,
    pub os: TargetOs,
    pub arch: TargetCpu,
    pub abi: TargetAbi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetOs {
    Macos,
    Linux,
    Windows,
    Wasm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetCpu {
    Aarch64,
    X86_64,
    Riscv64,
    Wasm32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetAbi {
    Darwin,
    Musl,
    Gnu,
    Msvc,
    Wasi,
    None,
}

impl TargetSpec {
    pub fn host() -> Self {
        let os = if cfg!(target_os = "macos") {
            TargetOs::Macos
        } else if cfg!(target_os = "windows") {
            TargetOs::Windows
        } else {
            TargetOs::Linux
        };
        let arch = if cfg!(target_arch = "aarch64") {
            TargetCpu::Aarch64
        } else if cfg!(target_arch = "riscv64") {
            TargetCpu::Riscv64
        } else {
            TargetCpu::X86_64
        };
        let abi = match os {
            TargetOs::Macos => TargetAbi::Darwin,
            TargetOs::Windows => TargetAbi::Gnu,
            TargetOs::Linux => TargetAbi::Gnu,
            TargetOs::Wasm => TargetAbi::None,
        };
        let triple = Self::canonical_triple(os, arch, abi).to_string();
        Self { triple, os, arch, abi }
    }

    pub fn canonical_triple(os: TargetOs, arch: TargetCpu, abi: TargetAbi) -> &'static str {
        match (os, arch, abi) {
            (TargetOs::Macos, TargetCpu::Aarch64, _) => "aarch64-apple-darwin",
            (TargetOs::Macos, TargetCpu::X86_64, _) => "x86_64-apple-darwin",
            (TargetOs::Linux, TargetCpu::X86_64, TargetAbi::Musl) => "x86_64-unknown-linux-musl",
            (TargetOs::Linux, TargetCpu::X86_64, _) => "x86_64-unknown-linux-gnu",
            (TargetOs::Linux, TargetCpu::Aarch64, TargetAbi::Musl) => "aarch64-unknown-linux-musl",
            (TargetOs::Linux, TargetCpu::Aarch64, _) => "aarch64-unknown-linux-gnu",
            (TargetOs::Linux, TargetCpu::Riscv64, TargetAbi::Musl) => "riscv64gc-unknown-linux-musl",
            (TargetOs::Linux, TargetCpu::Riscv64, _) => "riscv64gc-unknown-linux-gnu",
            (TargetOs::Windows, TargetCpu::X86_64, TargetAbi::Msvc) => "x86_64-pc-windows-msvc",
            (TargetOs::Windows, TargetCpu::X86_64, _) => "x86_64-pc-windows-gnu",
            (TargetOs::Windows, TargetCpu::Aarch64, _) => "aarch64-pc-windows-msvc",
            (TargetOs::Wasm, _, TargetAbi::Wasi) => "wasm32-wasip1",
            (TargetOs::Wasm, _, _) => "wasm32-unknown-unknown",
            _ => "x86_64-unknown-linux-musl",
        }
    }

    /// Parse a full target triple or convenient shorthand (`macos-arm64`, `linux-x64`, `linux/amd64`, `windows-x64`, etc.).
    pub fn parse(raw: &str) -> Result<Self, String> {
        let norm = raw.trim().to_ascii_lowercase();
        let canonical = match norm.as_str() {
            "host" | "native" => return Ok(Self::host()),
            "aarch64-apple-darwin" | "arm64-apple-darwin" | "macos-arm64" | "darwin-arm64" | "darwin/arm64" | "macos/arm64" => {
                (TargetOs::Macos, TargetCpu::Aarch64, TargetAbi::Darwin)
            }
            "x86_64-apple-darwin" | "macos-x64" | "macos-amd64" | "darwin-amd64" | "darwin/amd64" | "macos/x86_64" => {
                (TargetOs::Macos, TargetCpu::X86_64, TargetAbi::Darwin)
            }
            "x86_64-unknown-linux-musl" | "x86_64-linux-musl" | "linux-x64" | "linux-amd64" | "linux/amd64" | "linux/x86_64" => {
                (TargetOs::Linux, TargetCpu::X86_64, TargetAbi::Musl)
            }
            "x86_64-unknown-linux-gnu" | "x86_64-linux-gnu" => {
                (TargetOs::Linux, TargetCpu::X86_64, TargetAbi::Gnu)
            }
            "aarch64-unknown-linux-musl" | "aarch64-linux-musl" | "linux-arm64" | "linux/arm64" | "linux/aarch64" => {
                (TargetOs::Linux, TargetCpu::Aarch64, TargetAbi::Musl)
            }
            "aarch64-unknown-linux-gnu" | "aarch64-linux-gnu" => {
                (TargetOs::Linux, TargetCpu::Aarch64, TargetAbi::Gnu)
            }
            "riscv64gc-unknown-linux-gnu" | "riscv64-linux-gnu" | "linux-riscv64" | "linux/riscv64" => {
                (TargetOs::Linux, TargetCpu::Riscv64, TargetAbi::Gnu)
            }
            "riscv64gc-unknown-linux-musl" | "riscv64-linux-musl" => {
                (TargetOs::Linux, TargetCpu::Riscv64, TargetAbi::Musl)
            }
            "x86_64-pc-windows-gnu" | "x86_64-windows-gnu" | "windows-x64" | "windows-amd64" | "windows/amd64" => {
                (TargetOs::Windows, TargetCpu::X86_64, TargetAbi::Gnu)
            }
            "x86_64-pc-windows-msvc" | "x86_64-windows-msvc" => {
                (TargetOs::Windows, TargetCpu::X86_64, TargetAbi::Msvc)
            }
            "aarch64-pc-windows-msvc" | "windows-arm64" | "windows/arm64" => {
                (TargetOs::Windows, TargetCpu::Aarch64, TargetAbi::Msvc)
            }
            "wasm32-unknown-unknown" | "wasm" | "wasm32" => {
                (TargetOs::Wasm, TargetCpu::Wasm32, TargetAbi::None)
            }
            "wasm32-wasi" | "wasm32-wasip1" | "wasi" => {
                (TargetOs::Wasm, TargetCpu::Wasm32, TargetAbi::Wasi)
            }
            _ => {
                return Err(format!(
                    "Unsupported target '{}'. Supported targets: aarch64-apple-darwin, x86_64-apple-darwin, x86_64-unknown-linux-musl, x86_64-unknown-linux-gnu, aarch64-unknown-linux-musl, aarch64-unknown-linux-gnu, x86_64-pc-windows-gnu, x86_64-pc-windows-msvc, wasm32-unknown-unknown",
                    raw
                ));
            }
        };
        let triple = Self::canonical_triple(canonical.0, canonical.1, canonical.2).to_string();
        Ok(Self {
            triple,
            os: canonical.0,
            arch: canonical.1,
            abi: canonical.2,
        })
    }

    pub fn from_os_arch(os_str: &str, arch_str: &str) -> Result<Self, String> {
        Self::parse(&format!("{}/{}", os_str.trim(), arch_str.trim()))
    }

    pub fn is_host(&self) -> bool {
        let h = Self::host();
        self.os == h.os && self.arch == h.arch
    }

    pub fn is_macos(&self) -> bool {
        self.os == TargetOs::Macos
    }

    pub fn is_linux(&self) -> bool {
        self.os == TargetOs::Linux
    }

    pub fn is_windows(&self) -> bool {
        self.os == TargetOs::Windows
    }

    pub fn is_musl(&self) -> bool {
        self.abi == TargetAbi::Musl
    }

    pub fn is_wasm(&self) -> bool {
        self.os == TargetOs::Wasm
    }

    pub fn os_name(&self) -> &'static str {
        match self.os {
            TargetOs::Macos => "macos",
            TargetOs::Linux => "linux",
            TargetOs::Windows => "windows",
            TargetOs::Wasm => "wasm",
        }
    }

    /// Go/CGO-style OS name used in `// #cgo darwin|linux|windows` directives.
    pub fn cgo_os_name(&self) -> &'static str {
        match self.os {
            TargetOs::Macos => "darwin",
            TargetOs::Linux => "linux",
            TargetOs::Windows => "windows",
            TargetOs::Wasm => "wasm",
        }
    }

    pub fn arch_name(&self) -> &'static str {
        match self.arch {
            TargetCpu::Aarch64 => "aarch64",
            TargetCpu::X86_64 => "x86_64",
            TargetCpu::Riscv64 => "riscv64",
            TargetCpu::Wasm32 => "wasm32",
        }
    }

    pub fn cgo_arch_name(&self) -> &'static str {
        match self.arch {
            TargetCpu::Aarch64 => "arm64",
            TargetCpu::X86_64 => "amd64",
            TargetCpu::Riscv64 => "riscv64",
            TargetCpu::Wasm32 => "wasm",
        }
    }

    pub fn exe_ext(&self) -> &'static str {
        if self.is_windows() { ".exe" } else { "" }
    }

    pub fn cranelift_triple(&self) -> Result<Triple, String> {
        Triple::from_str(&self.triple).map_err(|e| format!("Invalid target triple '{}': {}", self.triple, e))
    }

    /// Zig `-target` string used when building sysroot archives or cross-compiling CGO via `zig cc`.
    pub fn zig_target_str(&self) -> &'static str {
        match (self.os, self.arch, self.abi) {
            (TargetOs::Macos, TargetCpu::Aarch64, _) => "aarch64-macos",
            (TargetOs::Macos, TargetCpu::X86_64, _) => "x86_64-macos",
            (TargetOs::Linux, TargetCpu::X86_64, TargetAbi::Musl) => "x86_64-linux-musl",
            (TargetOs::Linux, TargetCpu::X86_64, _) => "x86_64-linux-gnu",
            (TargetOs::Linux, TargetCpu::Aarch64, TargetAbi::Musl) => "aarch64-linux-musl",
            (TargetOs::Linux, TargetCpu::Aarch64, _) => "aarch64-linux-gnu",
            (TargetOs::Linux, TargetCpu::Riscv64, TargetAbi::Musl) => "riscv64-linux-musl",
            (TargetOs::Linux, TargetCpu::Riscv64, _) => "riscv64-linux-gnu",
            (TargetOs::Windows, TargetCpu::X86_64, TargetAbi::Msvc) => "x86_64-windows-msvc",
            (TargetOs::Windows, TargetCpu::X86_64, _) => "x86_64-windows-gnu",
            (TargetOs::Windows, TargetCpu::Aarch64, _) => "aarch64-windows-msvc",
            _ => "x86_64-linux-musl",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_target_spec_parse_shorthands() {
        assert_eq!(TargetSpec::parse("macos-arm64").unwrap().triple, "aarch64-apple-darwin");
        assert_eq!(TargetSpec::parse("linux/amd64").unwrap().triple, "x86_64-unknown-linux-musl");
        assert_eq!(TargetSpec::parse("windows-x64").unwrap().triple, "x86_64-pc-windows-gnu");
        assert_eq!(TargetSpec::parse("linux-arm64").unwrap().cgo_arch_name(), "arm64");
        assert!(TargetSpec::parse("aarch64-apple-darwin").unwrap().cranelift_triple().is_ok());
        assert!(TargetSpec::parse("x86_64-unknown-linux-musl").unwrap().cranelift_triple().is_ok());
        assert!(TargetSpec::parse("x86_64-pc-windows-gnu").unwrap().cranelift_triple().is_ok());
    }
}
