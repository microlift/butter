//! Which processors a Mach-O file runs on, read from its header with
//! Rosemary's `machish`.

use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;

use machish::fat;
use machish::spec::constants::{CPU_TYPE_ARM64, CPU_TYPE_X86, CPU_TYPE_X86_64};

/// Where a thin Mach-O header keeps its `cputype`.
const CPUTYPE_OFFSET: usize = 4;

/// A processor a Mach-O file has code for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Arch {
    X86_64,
    Arm64,
    I386,
}

impl Arch {
    fn from_cputype(cputype: i32) -> Option<Arch> {
        match cputype {
            CPU_TYPE_X86_64 => Some(Arch::X86_64),
            CPU_TYPE_ARM64 => Some(Arch::Arm64),
            CPU_TYPE_X86 => Some(Arch::I386),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Arch::X86_64 => "Intel",
            Arch::Arm64 => "ARM64",
            Arch::I386 => "Intel 32-bit",
        }
    }

    /// The processor this computer has, as a Mach-O file names it.
    pub fn host() -> Option<Arch> {
        match std::env::consts::ARCH {
            "x86_64" => Some(Arch::X86_64),
            "aarch64" => Some(Arch::Arm64),
            _ => None,
        }
    }
}

/// The architectures, such as "Intel, ARM64" for a universal binary.
pub fn describe(archs: &[Arch]) -> String {
    archs
        .iter()
        .map(|a| a.label())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The processors `bytes`, a whole Mach-O file, has code for, in [`Arch`]
/// order. Empty if it is not a Mach-O file.
pub fn architectures_of(bytes: &[u8]) -> Vec<Arch> {
    let cputypes: Vec<i32> = match fat::slices(bytes) {
        Ok(slices) => slices.iter().map(|s| s.cputype).collect(),
        // machish only loads 64-bit images, but an old game may be 32-bit.
        Err(machish::Error::BadMagic(magic)) if fat::is_rejected_macho_magic(magic) => bytes
            .get(CPUTYPE_OFFSET..CPUTYPE_OFFSET + 4)
            .map(|b| i32::from_le_bytes(b.try_into().expect("four bytes")))
            .into_iter()
            .collect(),
        Err(_) => Vec::new(),
    };
    let mut archs: Vec<Arch> = cputypes
        .into_iter()
        .filter_map(Arch::from_cputype)
        .collect();
    archs.sort();
    archs.dedup();
    archs
}

/// The processors the Mach-O file at `path` has code for; empty if it is
/// not one or cannot be read.
pub fn architectures(path: &Path) -> Vec<Arch> {
    match Mapped::open(path) {
        Some(map) => architectures_of(map.bytes()),
        None => Vec::new(),
    }
}

/// Whether `path` starts like a Mach-O or universal file.
pub fn is_macho(path: &Path) -> bool {
    use std::io::Read;
    let mut magic = [0u8; 4];
    let read = File::open(path).and_then(|mut f| f.read_exact(&mut magic));
    read.is_ok() && (fat::kind(&magic).is_ok() || is_32_bit(&magic))
}

fn is_32_bit(magic: &[u8; 4]) -> bool {
    fat::is_rejected_macho_magic(u32::from_le_bytes(*magic))
}

/// A file mapped read-only. machish checks every slice against the length
/// of what it is given, so it needs the whole file; mapping it reads only
/// the pages the header is on.
struct Mapped {
    ptr: *mut libc::c_void,
    len: usize,
}

impl Mapped {
    fn open(path: &Path) -> Option<Mapped> {
        let file = File::open(path).ok()?;
        let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
        if len == 0 {
            return None;
        }
        // SAFETY: a fresh private, read-only mapping of an open file.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        (ptr != libc::MAP_FAILED).then_some(Mapped { ptr, len })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the mapping is `len` readable bytes and lives as long as self.
        unsafe { std::slice::from_raw_parts(self.ptr.cast(), self.len) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: unmapping exactly what `open` mapped.
        unsafe { libc::munmap(self.ptr, self.len) };
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const MH_MAGIC_64: u32 = 0xfeed_facf;
    const MH_MAGIC: u32 = 0xfeed_face;
    const FAT_MAGIC: u32 = 0xcafe_babe;
    const HEADER_SIZE: usize = 32;

    /// A thin Mach-O header for `cputype`, padded to a header's size.
    pub fn thin(magic: u32, cputype: i32) -> Vec<u8> {
        let mut bytes = magic.to_le_bytes().to_vec();
        bytes.extend_from_slice(&cputype.to_le_bytes());
        bytes.resize(HEADER_SIZE, 0);
        bytes
    }

    /// A universal file holding a thin image for each of `cputypes`.
    pub fn universal(cputypes: &[i32]) -> Vec<u8> {
        const SLICE_ALIGN: usize = 0x1000;
        let mut bytes = FAT_MAGIC.to_be_bytes().to_vec();
        bytes.extend_from_slice(&(cputypes.len() as u32).to_be_bytes());
        for (i, cputype) in cputypes.iter().enumerate() {
            let offset = SLICE_ALIGN * (i + 1);
            for field in [*cputype as u32, 0, offset as u32, HEADER_SIZE as u32, 12] {
                bytes.extend_from_slice(&field.to_be_bytes());
            }
        }
        for (i, cputype) in cputypes.iter().enumerate() {
            bytes.resize(SLICE_ALIGN * (i + 1), 0);
            bytes.extend(thin(MH_MAGIC_64, *cputype));
        }
        bytes
    }

    #[test]
    fn reads_a_universal_binary() {
        let bytes = universal(&[CPU_TYPE_ARM64, CPU_TYPE_X86_64]);
        let archs = architectures_of(&bytes);
        assert_eq!(archs, [Arch::X86_64, Arch::Arm64]);
        assert_eq!(describe(&archs), "Intel, ARM64");
    }

    #[test]
    fn reads_a_thin_binary() {
        let bytes = thin(MH_MAGIC_64, CPU_TYPE_ARM64);
        assert_eq!(describe(&architectures_of(&bytes)), "ARM64");
    }

    #[test]
    fn reads_an_old_32_bit_binary() {
        let bytes = thin(MH_MAGIC, CPU_TYPE_X86);
        assert_eq!(architectures_of(&bytes), [Arch::I386]);
    }

    #[test]
    fn ignores_files_that_are_not_mach_o() {
        assert!(architectures_of(b"#!/bin/sh\necho hi\n").is_empty());
        assert!(architectures_of(b"").is_empty());
    }

    #[test]
    fn maps_files_from_disk() {
        let dir = std::env::temp_dir().join(format!("butter-macho-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("game");
        std::fs::write(&path, universal(&[CPU_TYPE_X86_64, CPU_TYPE_ARM64])).unwrap();
        assert!(is_macho(&path));
        assert_eq!(architectures(&path), [Arch::X86_64, Arch::Arm64]);
        std::fs::write(&path, "#!/bin/sh\n").unwrap();
        assert!(!is_macho(&path));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
