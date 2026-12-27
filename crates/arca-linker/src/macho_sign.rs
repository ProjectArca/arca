//! Pure-Rust Apple Silicon Mach-O 64-bit Ad-Hoc Code Signer (`LC_CODE_SIGNATURE`).
//!
//! Eliminates any runtime dependency on Apple's `codesign` or Xcode Command Line Tools
//! when linking or copying ARM64/x86_64 macOS executables.

use crate::sha256::sha256;
use std::fs;
use std::path::Path;

const MH_MAGIC_64: u32 = 0xfeedfacf;
const LC_SEGMENT_64: u32 = 0x19;
const LC_CODE_SIGNATURE: u32 = 0x1d;

const CSMAGIC_EMBEDDED_SIGNATURE: u32 = 0xfade0cc0;
const CSMAGIC_CODEDIRECTORY: u32 = 0xfade0c02;
const CS_SUPPORTSEXECSEG: u32 = 0x20400;
const CS_ADHOC: u32 = 0x0000_0002;
const CS_LINKER_SIGNED: u32 = 0x0002_0000;
const CS_HASHTYPE_SHA256: u8 = 2;
const CS_EXECSEG_MAIN_BINARY: u64 = 0x1;
const PAGE_SIZE: usize = 4096;
const PAGE_SHIFT: u8 = 12;

fn read_u32_le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
fn read_u64_le(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off], b[off + 1], b[off + 2], b[off + 3], b[off + 4], b[off + 5], b[off + 6], b[off + 7],
    ])
}
fn write_u32_le(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}
fn write_u64_le(b: &mut [u8], off: usize, v: u64) {
    b[off..off + 8].copy_from_slice(&v.to_le_bytes());
}

fn align16(v: usize) -> usize {
    (v + 15) & !15
}
fn align_page(v: u64) -> u64 {
    let p = 16384u64; // Apple Silicon 16KB VM page alignment
    (v + p - 1) & !(p - 1)
}

/// Ad-hoc sign a Mach-O 64-bit binary in place (zero external `codesign` required).
pub fn sign_macho_adhoc(path: &Path) -> Result<(), String> {
    let mut data = fs::read(path).map_err(|e| format!("macho-sign: read '{}': {}", path.display(), e))?;
    sign_macho_adhoc_bytes(&mut data, path.file_name().and_then(|s| s.to_str()).unwrap_or("arca_app"))?;
    fs::write(path, &data).map_err(|e| format!("macho-sign: write '{}': {}", path.display(), e))
}

pub fn sign_macho_adhoc_bytes(data: &mut Vec<u8>, ident: &str) -> Result<(), String> {
    if data.len() < 32 || read_u32_le(data, 0) != MH_MAGIC_64 {
        return Err("macho-sign: not a 64-bit little-endian Mach-O binary".into());
    }

    let ncmds = read_u32_le(data, 16) as usize;
    let sizeofcmds = read_u32_le(data, 20) as usize;
    let header_end = 32 + sizeofcmds;
    if header_end > data.len() {
        return Err("macho-sign: truncated Mach-O load commands".into());
    }

    let mut linkedit_lc_off: Option<usize> = None;
    let mut codesig_lc_off: Option<usize> = None;
    let mut text_fileoff: u64 = 0;
    let mut text_filesize: u64 = 0;
    let mut min_sect_off: usize = data.len();

    let mut cursor = 32usize;
    for _ in 0..ncmds {
        if cursor + 8 > header_end {
            break;
        }
        let cmd = read_u32_le(data, cursor);
        let cmdsize = read_u32_le(data, cursor + 4) as usize;
        if cmd == LC_SEGMENT_64 && cmdsize >= 72 {
            let segname = &data[cursor + 8..cursor + 24];
            let seg_str = segname.split(|&c| c == 0).next().unwrap_or(&[]);
            if seg_str == b"__TEXT" {
                text_fileoff = read_u64_le(data, cursor + 40);
                text_filesize = read_u64_le(data, cursor + 48);
                let nsects = read_u32_le(data, cursor + 64) as usize;
                for si in 0..nsects {
                    let s_off = cursor + 72 + si * 80;
                    if s_off + 80 <= cursor + cmdsize {
                        let sect_fileoff = read_u32_le(data, s_off + 48) as usize;
                        if sect_fileoff > 0 && sect_fileoff < min_sect_off {
                            min_sect_off = sect_fileoff;
                        }
                    }
                }
            } else if seg_str == b"__LINKEDIT" {
                linkedit_lc_off = Some(cursor);
            }
        } else if cmd == LC_CODE_SIGNATURE && cmdsize >= 16 {
            codesig_lc_off = Some(cursor);
        }
        if cmdsize == 0 {
            break;
        }
        cursor += cmdsize;
    }

    let linkedit_off = linkedit_lc_off.ok_or("macho-sign: missing __LINKEDIT segment")?;

    // Determine code_limit (strip any prior signature at end of file)
    let code_limit = if let Some(cs_off) = codesig_lc_off {
        let old_dataoff = read_u32_le(data, cs_off + 8) as usize;
        if old_dataoff > 0 && old_dataoff <= data.len() {
            data.truncate(old_dataoff);
            old_dataoff
        } else {
            align16(data.len())
        }
    } else {
        // Ensure space for appending a 16-byte LC_CODE_SIGNATURE load command
        if header_end + 16 > min_sect_off {
            return Err("macho-sign: no load-command padding space for LC_CODE_SIGNATURE".into());
        }
        codesig_lc_off = Some(header_end);
        write_u32_le(data, 16, (ncmds + 1) as u32);
        write_u32_le(data, 20, (sizeofcmds + 16) as u32);
        write_u32_le(data, header_end, LC_CODE_SIGNATURE);
        write_u32_le(data, header_end + 4, 16);
        align16(data.len())
    };

    data.resize(code_limit, 0);
    let cs_lc = codesig_lc_off.unwrap();

    // Compute CodeDirectory blob size so we can patch Mach-O headers BEFORE hashing page 0!
    let mut id_bytes = ident.as_bytes().to_vec();
    id_bytes.push(0);
    let n_code_slots = (code_limit + PAGE_SIZE - 1) / PAGE_SIZE;
    let cd_header_len = 88usize; // version 0x20400 CodeDirectory fixed header (includes execSeg fields)
    let ident_offset = cd_header_len;
    let hash_offset = ident_offset + id_bytes.len();
    let cd_len = hash_offset + n_code_slots * 32;
    let superblob_len = 12 + 8 + cd_len; // CS_SuperBlob(12) + 1 CS_BlobIndex(8) + CodeDirectory

    // Patch LC_CODE_SIGNATURE and __LINKEDIT BEFORE computing page hashes!
    write_u32_le(data, cs_lc + 8, code_limit as u32);
    write_u32_le(data, cs_lc + 12, superblob_len as u32);

    let le_fileoff = read_u64_le(data, linkedit_off + 40);
    let new_le_filesize = (code_limit as u64 + superblob_len as u64).saturating_sub(le_fileoff);
    let new_le_vmsize = align_page(new_le_filesize);
    write_u64_le(data, linkedit_off + 32, new_le_vmsize);
    write_u64_le(data, linkedit_off + 48, new_le_filesize);

    // Build CS_SuperBlob + CS_CodeDirectory
    let mut sig = Vec::with_capacity(superblob_len);
    // CS_SuperBlob
    sig.extend_from_slice(&CSMAGIC_EMBEDDED_SIGNATURE.to_be_bytes());
    sig.extend_from_slice(&(superblob_len as u32).to_be_bytes());
    sig.extend_from_slice(&1u32.to_be_bytes()); // count = 1
    // CS_BlobIndex (CSSLOT_CODEDIRECTORY = 0, offset = 20)
    sig.extend_from_slice(&0u32.to_be_bytes());
    sig.extend_from_slice(&20u32.to_be_bytes());

    // CS_CodeDirectory (88 bytes fixed header, big-endian)
    sig.extend_from_slice(&CSMAGIC_CODEDIRECTORY.to_be_bytes()); // 0..4 magic
    sig.extend_from_slice(&(cd_len as u32).to_be_bytes()); // 4..8 length
    sig.extend_from_slice(&CS_SUPPORTSEXECSEG.to_be_bytes()); // 8..12 version = 0x20400
    sig.extend_from_slice(&(CS_ADHOC | CS_LINKER_SIGNED).to_be_bytes()); // 12..16 flags
    sig.extend_from_slice(&(hash_offset as u32).to_be_bytes()); // 16..20 hashOffset
    sig.extend_from_slice(&(ident_offset as u32).to_be_bytes()); // 20..24 identOffset
    sig.extend_from_slice(&0u32.to_be_bytes()); // 24..28 nSpecialSlots
    sig.extend_from_slice(&(n_code_slots as u32).to_be_bytes()); // 28..32 nCodeSlots
    sig.extend_from_slice(&(code_limit as u32).to_be_bytes()); // 32..36 codeLimit
    sig.push(32); // 36 hashSize (SHA-256)
    sig.push(CS_HASHTYPE_SHA256); // 37 hashType
    sig.push(0); // 38 platform
    sig.push(PAGE_SHIFT); // 39 pageSize = log2(4096) = 12
    sig.extend_from_slice(&0u32.to_be_bytes()); // 40..44 spare2
    sig.extend_from_slice(&0u32.to_be_bytes()); // 44..48 scatterOffset
    sig.extend_from_slice(&0u32.to_be_bytes()); // 48..52 teamOffset
    sig.extend_from_slice(&0u32.to_be_bytes()); // 52..56 spare3
    sig.extend_from_slice(&0u64.to_be_bytes()); // 56..64 codeLimit64 (0 => use codeLimit)
    sig.extend_from_slice(&text_fileoff.to_be_bytes()); // 64..72 execSegBase
    sig.extend_from_slice(&text_filesize.to_be_bytes()); // 72..80 execSegLimit
    sig.extend_from_slice(&CS_EXECSEG_MAIN_BINARY.to_be_bytes()); // 80..88 execSegFlags
    sig.extend_from_slice(&id_bytes);

    // Hash every 4KB page of `[0..code_limit]`
    let mut page_off = 0usize;
    while page_off < code_limit {
        let end = (page_off + PAGE_SIZE).min(code_limit);
        let h = sha256(&data[page_off..end]);
        sig.extend_from_slice(&h);
        page_off += PAGE_SIZE;
    }

    debug_assert_eq!(sig.len(), superblob_len);
    data.extend_from_slice(&sig);
    Ok(())
}
