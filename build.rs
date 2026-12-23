//! Embeds `packaging/windows/kget.ico` as the icon of `kget-gui.exe`, so
//! Explorer, the taskbar and shortcuts show it (the window icon is set at run
//! time by egui).
//!
//! Does nothing unless the target is Windows with the MSVC toolchain and the
//! `gui` feature is on: other platforms, `cargo install Kget` and the default
//! build are untouched. No build-dependency: the resource file (`.res`) is
//! written here and handed to the MSVC linker, which accepts `.res` files as
//! input (the job `rc.exe` would otherwise do).

use std::env;
use std::fs;
use std::path::PathBuf;

const ICON: &str = "packaging/windows/kget.ico";
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const LANG_EN_US: u16 = 0x0409;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={ICON}");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || env::var_os("CARGO_FEATURE_GUI").is_none() {
        return;
    }
    if target_env != "msvc" {
        println!(
            "cargo:warning=kget-gui.exe gets no embedded icon on the {target_env} toolchain (MSVC only)"
        );
        return;
    }
    let ico = fs::read(ICON).unwrap_or_else(|e| panic!("reading {ICON}: {e}"));
    let res = icon_res(&ico).unwrap_or_else(|e| panic!("{ICON}: {e}"));
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("kget-gui-icon.res");
    fs::write(&out, res).unwrap_or_else(|e| panic!("writing {}: {e}", out.display()));
    println!("cargo:rustc-link-arg-bin=kget-gui={}", out.display());
}

/// A `.res` file with one RT_ICON per image of the `.ico` (ids 1..n) and the
/// RT_GROUP_ICON 1 that lists them; Windows shows the lowest group id.
fn icon_res(ico: &[u8]) -> Result<Vec<u8>, String> {
    let u16_at = |at: usize| {
        ico.get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let u32_at = |at: usize| {
        ico.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if u16_at(0) != Some(0) || u16_at(2) != Some(1) {
        return Err("not an icon file".into());
    }
    let count = u16_at(4).ok_or("truncated")?;
    let mut res = Vec::new();
    // A .res file starts with an empty entry.
    push_entry(&mut res, 0, 0, 0, &[]);
    let mut group = Vec::new();
    group.extend_from_slice(&[0, 0, 1, 0]);
    group.extend_from_slice(&count.to_le_bytes());
    for i in 0..count {
        let entry = 6 + 16 * usize::from(i);
        let dir = ico.get(entry..entry + 12).ok_or("truncated directory")?;
        let size = u32_at(entry + 8).ok_or("truncated directory")? as usize;
        let offset = u32_at(entry + 12).ok_or("truncated directory")? as usize;
        let image = ico
            .get(offset..offset + size)
            .ok_or("image outside the file")?;
        let id = i + 1;
        push_entry(&mut res, RT_ICON, id, 0x1010, image);
        // GRPICONDIRENTRY: the ICONDIRENTRY fields, with the resource id
        // instead of the file offset.
        group.extend_from_slice(dir);
        group.extend_from_slice(&id.to_le_bytes());
    }
    push_entry(&mut res, RT_GROUP_ICON, 1, 0x1030, &group);
    Ok(res)
}

/// One RESOURCEHEADER (type and name as ordinals) plus its data, padded to 4 bytes.
fn push_entry(res: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) {
    let header_size: u32 = 32;
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&header_size.to_le_bytes());
    for ordinal in [kind, name] {
        res.extend_from_slice(&0xFFFFu16.to_le_bytes());
        res.extend_from_slice(&ordinal.to_le_bytes());
    }
    res.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    res.extend_from_slice(&flags.to_le_bytes()); // MemoryFlags
    let lang = if kind == 0 { 0 } else { LANG_EN_US };
    res.extend_from_slice(&lang.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes()); // Version
    res.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    res.extend_from_slice(data);
    res.resize(res.len().next_multiple_of(4), 0);
}
