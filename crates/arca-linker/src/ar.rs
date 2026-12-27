//! Pure-Rust Static Archive (`.a`) Builder (`!<arch>\n` + symbol index).
//!
//! Writes GNU-style `/` (ELF/COFF) or BSD-style `__.SYMDEF SORTED` (Mach-O) static archives
//! without requiring external `/usr/bin/ar` or `ranlib`.

use object::{Object, ObjectSymbol};
use std::fs;
use std::path::Path;

fn write_ar_header(out: &mut Vec<u8>, name: &str, size: usize) {
    let mut hdr = [b' '; 60];
    let nb = name.as_bytes();
    let nlen = nb.len().min(16);
    hdr[..nlen].copy_from_slice(&nb[..nlen]);
    // mtime=0, uid=0, gid=0, mode=100644
    hdr[16..17].copy_from_slice(b"0");
    hdr[28..29].copy_from_slice(b"0");
    hdr[34..35].copy_from_slice(b"0");
    hdr[40..46].copy_from_slice(b"100644");
    let sz_s = size.to_string();
    let sb = sz_s.as_bytes();
    hdr[48..48 + sb.len().min(10)].copy_from_slice(&sb[..sb.len().min(10)]);
    hdr[58] = b'`';
    hdr[59] = b'\n';
    out.extend_from_slice(&hdr);
}

fn extract_defined_symbols(obj_bytes: &[u8]) -> Vec<String> {
    let Ok(parsed) = object::File::parse(obj_bytes) else {
        return Vec::new();
    };
    let mut syms = Vec::new();
    for sym in parsed.symbols() {
        if sym.is_definition() && sym.is_global() {
            if let Ok(name) = sym.name() {
                if !name.is_empty() {
                    syms.push(name.to_string());
                }
            }
        }
    }
    syms
}

/// Build a static archive `.a` from `obj_paths` (pure Rust, zero external `ar`/`ranlib`).
pub fn write_static_archive(out_path: &Path, obj_paths: &[&Path], bsd_format: bool) -> Result<(), String> {
    let mut members: Vec<(String, Vec<u8>, Vec<String>)> = Vec::with_capacity(obj_paths.len());
    for p in obj_paths {
        let bytes = fs::read(p).map_err(|e| format!("ar: failed to read '{}': {}", p.display(), e))?;
        let fname = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("member.o")
            .to_string();
        let syms = extract_defined_symbols(&bytes);
        members.push((fname, bytes, syms));
    }

    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("ar: mkdir failed: {}", e))?;
    }

    let archive = if bsd_format {
        encode_bsd_archive(&members)
    } else {
        encode_gnu_archive(&members)
    };
    fs::write(out_path, &archive).map_err(|e| format!("ar: failed to write '{}': {}", out_path.display(), e))
}

fn encode_bsd_archive(members: &[(String, Vec<u8>, Vec<String>)]) -> Vec<u8> {
    // Prepare member blobs (BSD extended name `#1/<len>` when > 16 bytes)
    let mut member_blobs: Vec<Vec<u8>> = Vec::with_capacity(members.len());
    for (name, data, _) in members {
        let mut blob = Vec::new();
        let nb = name.as_bytes();
        let pad_name = (nb.len() + 3) & !3; // 4-byte align BSD name
        let total_size = pad_name + data.len();
        write_ar_header(&mut blob, &format!("#1/{}", pad_name), total_size);
        blob.extend_from_slice(nb);
        blob.resize(blob.len() + (pad_name - nb.len()), 0);
        blob.extend_from_slice(data);
        if blob.len() % 2 == 1 {
            blob.push(b'\n');
        }
        member_blobs.push(blob);
    }

    // Collect sorted (symbol_name, member_index)
    let mut sym_entries: Vec<(&str, usize)> = Vec::new();
    for (idx, (_, _, syms)) in members.iter().enumerate() {
        for s in syms {
            sym_entries.push((s.as_str(), idx));
        }
    }
    sym_entries.sort_by(|a, b| a.0.cmp(b.0));

    // Build string table
    let mut strtab = Vec::new();
    let mut str_offsets = Vec::with_capacity(sym_entries.len());
    for (s, _) in &sym_entries {
        str_offsets.push(strtab.len() as u32);
        strtab.extend_from_slice(s.as_bytes());
        strtab.push(0);
    }
    while strtab.len() % 4 != 0 {
        strtab.push(0);
    }

    // BSD `__.SYMDEF SORTED` uses `#1/20` (16-byte name + 4-byte NUL pad)
    let symdef_name = b"__.SYMDEF SORTED\0\0\0\0"; // 20 bytes
    let ranlib_bytes = sym_entries.len() * 8;
    let symdef_payload_size = 4 + ranlib_bytes + 4 + strtab.len();
    let symdef_total_size = symdef_name.len() + symdef_payload_size;
    let symdef_padded = symdef_total_size + (symdef_total_size % 2);
    let first_member_off = 8 + 60 + symdef_padded;

    let mut member_offsets = Vec::with_capacity(member_blobs.len());
    let mut cur_off = first_member_off;
    for blob in &member_blobs {
        member_offsets.push(cur_off as u32);
        cur_off += blob.len();
    }

    let mut out = Vec::with_capacity(cur_off);
    out.extend_from_slice(b"!<arch>\n");
    write_ar_header(&mut out, "#1/20", symdef_total_size);
    out.extend_from_slice(symdef_name);
    out.extend_from_slice(&(ranlib_bytes as u32).to_le_bytes());
    for ((_, midx), soff) in sym_entries.iter().zip(str_offsets.iter()) {
        out.extend_from_slice(&soff.to_le_bytes());
        out.extend_from_slice(&member_offsets[*midx].to_le_bytes());
    }
    out.extend_from_slice(&(strtab.len() as u32).to_le_bytes());
    out.extend_from_slice(&strtab);
    if out.len() % 2 == 1 {
        out.push(b'\n');
    }

    for blob in member_blobs {
        out.extend_from_slice(&blob);
    }
    out
}

fn encode_gnu_archive(members: &[(String, Vec<u8>, Vec<String>)]) -> Vec<u8> {
    let mut long_names = Vec::new();
    let mut member_blobs: Vec<Vec<u8>> = Vec::with_capacity(members.len());
    for (name, data, _) in members {
        let mut blob = Vec::new();
        let hdr_name = if name.len() <= 15 {
            format!("{}/", name)
        } else {
            let off = long_names.len();
            long_names.extend_from_slice(name.as_bytes());
            long_names.extend_from_slice(b"/\n");
            format!("/{}", off)
        };
        write_ar_header(&mut blob, &hdr_name, data.len());
        blob.extend_from_slice(data);
        if blob.len() % 2 == 1 {
            blob.push(b'\n');
        }
        member_blobs.push(blob);
    }

    let mut sym_entries: Vec<(&str, usize)> = Vec::new();
    for (idx, (_, _, syms)) in members.iter().enumerate() {
        for s in syms {
            sym_entries.push((s.as_str(), idx));
        }
    }

    let mut sym_strtab = Vec::new();
    for (s, _) in &sym_entries {
        sym_strtab.extend_from_slice(s.as_bytes());
        sym_strtab.push(0);
    }
    let symtab_size = 4 + sym_entries.len() * 4 + sym_strtab.len();
    let symtab_padded = symtab_size + (symtab_size % 2);
    let longtab_padded = if long_names.is_empty() {
        0
    } else {
        60 + long_names.len() + (long_names.len() % 2)
    };
    let first_member_off = 8 + 60 + symtab_padded + longtab_padded;

    let mut member_offsets = Vec::with_capacity(member_blobs.len());
    let mut cur_off = first_member_off;
    for blob in &member_blobs {
        member_offsets.push(cur_off as u32);
        cur_off += blob.len();
    }

    let mut out = Vec::with_capacity(cur_off);
    out.extend_from_slice(b"!<arch>\n");
    write_ar_header(&mut out, "/", symtab_size);
    out.extend_from_slice(&(sym_entries.len() as u32).to_be_bytes());
    for (_, midx) in &sym_entries {
        out.extend_from_slice(&member_offsets[*midx].to_be_bytes());
    }
    out.extend_from_slice(&sym_strtab);
    if out.len() % 2 == 1 {
        out.push(b'\n');
    }

    if !long_names.is_empty() {
        write_ar_header(&mut out, "//", long_names.len());
        out.extend_from_slice(&long_names);
        if out.len() % 2 == 1 {
            out.push(b'\n');
        }
    }

    for blob in member_blobs {
        out.extend_from_slice(&blob);
    }
    out
}
