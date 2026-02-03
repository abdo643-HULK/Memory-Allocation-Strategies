mod alignment;

use core::{fmt::Display, num::NonZero, ptr::NonNull};

use crate::{
	cmp::usize,
	leap,
	target::{self, CPU, OS, cpu::Arch, os::Name},
};

pub use core::mem::*;

pub use self::alignment::Alignment;

// pub const page_size = switch (builtin.cpu.arch) {
// 	.wasm32, .wasm64 => 64 * 1024,
// 	.aarch64 => switch (builtin.os.tag) {
// 		.macos, .ios, .watchos, .tvos => 16 * 1024,
// 		else => 4 * 1024,
// 	},
// 	.sparc64 => 8 * 1024,
// 	else => 4 * 1024,
// };

// pub const min_page_size = switch (builtin.arch) {
// 	.mips, .mipsel, .mips64, .mips64el => switch (builtin.os) {
// 		.linux => 4 * 1024, // Linux doesn't support < 4K pages
// 		else => 1024, // NEC VR41xx processors support as low as 1K page size
// 	},
// 	.sparcv9 => 8 * 1024,
// 	.wasm32, .wasm64 => 64 * 1024,
// 	else => 4 * 1024,
// };

// pub const max_page_size = switch (builtin.arch) {
// 	.x86_64 => 1 * 1024 * 1024 * 1024, // 1G huge pages.
// 	.arm, .armeb => 16 * 1024 * 1024, // At least ARMv7 has optional support for 16M pages
// 	.aarch64, .aarch64_be => 1 * 1024 * 1024 * 1024, // ARM64 supports 4K, 16K, 64K, 2M, 32M, 512M, 1G pages
// 	.mips, .mipsel, .mips64, .mips64el => 64 * 1024, // Every MIPS III, MIPS IV, MIPS32 and MIPS64 processor supports 4K, 16K and 64K page sizes.
// 	.wasm32, .wasm64 => 64 * 1024,
// 	.powerpc64, .powerpc64le => 64 * 1024,
// 	.s390x => 2 * 1024 * 1024 * 1024, // 4K, 1M, 2G pages
// 	.sparcv9 => 16 * 1024 * 1024 * 1024, // 8K, 64K, 512K, 4M, 32M, 256M, 2G, 16G
// 	else => DEFAULT_MIN_PAGE_SIZE,
// };

// DEFAULT_PAGE_SIZE :: 64 * 1024 when ODIN_ARCH == .wasm32 || ODIN_ARCH == .wasm64p32 else 16 * 1024 when ODIN_OS == .Darwin && ODIN_ARCH == .arm64 else 4 * 1024
// const ODIN_DEFAULT_PAGE_SIZE: usize = match target::CPU.arch {
// 	Arch::wasm32 | Arch::wasm64 => KiB::new(64).as_bytes(),
// 	Arch::aarch64 => match target::OS_NAME {
// 		Name::MacOS | Name::IOS | Name::WatchOS | Name::TvOS => KiB::new(16).as_bytes(),
// 		_ => KiB::new(4).as_bytes(),
// 	},
// 	_ => KiB::new(4).as_bytes(),
// };

// pub const PAGE_SIZE: usize = match target::CPU.arch {
// 	Arch::mips | Arch::mipsel | Arch::mips64 | Arch::mips64el => match target::OS.name {
// 		Name::Linux => KiB::new(4).as_bytes(),
// 		_ => KiB::new(1).as_bytes(),
// 	},
// 	_ => KiB::new(4).as_bytes(),
// };

// pub const DEFAULT_PAGE_SIZE: usize = match target::CPU.arch {
// 	Arch::wasm32 | Arch::wasm64 => KiB::new(64).as_bytes(),
// 	Arch::aarch64 => match target::OS.name {
// 		Name::MacOS | Name::IOS | Name::WatchOS | Name::TvOS => KiB::new(16).as_bytes(),
// 		_ => KiB::new(4).as_bytes(),
// 	},
// 	_ => KiB::new(4).as_bytes(),
// };

// https://ziglang.org/documentation/master/std/#std.heap.page_size_min_default

/// Known minimum page size of the target.
///
/// All pointers from `mmap` or `VirtualAlloc` are aligned to at least
/// `DEFAULT_MIN_PAGE_SIZE`, but their actual alignment may be bigger.
///
/// On many systems, the actual page size can only be determined at runtime
/// with `page_size`.
pub const DEFAULT_MIN_PAGE_SIZE: Option<NonZero<usize>> = match OS.name {
	// Linux/arch/*/Kconfig
	Name::Linux => match CPU.arch {
		Arch::arc => NonZero::new(4 << 10),
		Arch::thumb | Arch::thumbeb | Arch::arm | Arch::armeb => NonZero::new(4 << 10),
		Arch::aarch64 | Arch::aarch64_be => NonZero::new(4 << 10),
		Arch::csky => NonZero::new(4 << 10),
		Arch::hexagon => NonZero::new(4 << 10),
		Arch::loongarch32 | Arch::loongarch64 => NonZero::new(4 << 10),
		Arch::m68k => NonZero::new(4 << 10),
		Arch::mips | Arch::mipsel | Arch::mips64 | Arch::mips64el => NonZero::new(4 << 10),
		Arch::powerpc | Arch::powerpc64 | Arch::powerpc64le | Arch::powerpcle => NonZero::new(4 << 10),
		Arch::riscv32 | Arch::riscv64 => NonZero::new(4 << 10),
		Arch::s390x => NonZero::new(4 << 10),
		Arch::sparc => NonZero::new(4 << 10),
		Arch::sparc64 => NonZero::new(8 << 10),
		Arch::x86 | Arch::x86_64 => NonZero::new(4 << 10),
		Arch::xtensa => NonZero::new(4 << 10),
		_ => None,
	},
	Name::DriverKit | Name::MacOS | Name::IOS | Name::TvOS | Name::VisionOS | Name::WatchOS => match CPU.arch {
		Arch::x86_64 => NonZero::new(4 << 10),
		Arch::aarch64 => NonZero::new(16 << 10),
		_ => None,
	},
	Name::Windows => match CPU.arch {
		// -- <https://devblogs.microsoft.com/oldnewthing/20210510-00/?p=105200>
		Arch::x86 | Arch::x86_64 => NonZero::new(4 << 10),
		// SuperH => 4 << 10,
		Arch::mips | Arch::mipsel | Arch::mips64 | Arch::mips64el => NonZero::new(4 << 10),
		Arch::powerpc | Arch::powerpcle | Arch::powerpc64 | Arch::powerpc64le => NonZero::new(4 << 10),
		// DEC Alpha => 8 << 10,
		// Itanium => 8 << 10,
		Arch::thumb | Arch::thumbeb | Arch::arm | Arch::armeb | Arch::aarch64 | Arch::aarch64_be => {
			NonZero::new(4 << 10)
		},
		_ => None,
	},
	Name::WASI => NonZero::new(Bytes::KiB(64).as_bytes()),
	// https://github.com/tianocore/edk2/blob/b158dad150bf02879668f72ce306445250838201/MdePkg/Include/Uefi/UefiBaseType.h#L180-L187
	Name::UEFI => NonZero::new(4 << 10),
	Name::FreeBSD => match CPU.arch {
		Arch::x86 | Arch::x86_64 => NonZero::new(4 << 10),
		Arch::thumb | Arch::thumbeb | Arch::arm | Arch::armeb => NonZero::new(4 << 10),
		Arch::aarch64 | Arch::aarch64_be => NonZero::new(4 << 10),
		Arch::powerpc | Arch::powerpc64 | Arch::powerpc64le | Arch::powerpcle => NonZero::new(4 << 10),
		Arch::riscv32 | Arch::riscv64 => NonZero::new(4 << 10),
		_ => None,
	},
	Name::NetBSD => match CPU.arch {
		Arch::x86 | Arch::x86_64 => NonZero::new(4 << 10),
		Arch::thumb | Arch::thumbeb | Arch::arm | Arch::armeb => NonZero::new(4 << 10),
		Arch::aarch64 | Arch::aarch64_be => NonZero::new(4 << 10),
		Arch::mips | Arch::mipsel | Arch::mips64 | Arch::mips64el => NonZero::new(4 << 10),
		Arch::powerpc | Arch::powerpc64 | Arch::powerpc64le | Arch::powerpcle => NonZero::new(4 << 10),
		Arch::sparc => NonZero::new(4 << 10),
		Arch::sparc64 => NonZero::new(8 << 10),
		Arch::riscv32 | Arch::riscv64 => NonZero::new(4 << 10),
		Arch::m68k => NonZero::new(2 << 10),
		_ => None,
	},
	Name::Dragonfly => match CPU.arch {
		Arch::x86 | Arch::x86_64 => NonZero::new(4 << 10),
		_ => None,
	},
	Name::OpenBSD => match CPU.arch {
		Arch::x86 | Arch::x86_64 => NonZero::new(4 << 10),
		Arch::thumb | Arch::thumbeb | Arch::arm | Arch::armeb | Arch::aarch64 | Arch::aarch64_be => {
			NonZero::new(4 << 10)
		},
		Arch::mips64 | Arch::mips64el => NonZero::new(4 << 10),
		Arch::powerpc | Arch::powerpc64 | Arch::powerpc64le | Arch::powerpcle => NonZero::new(4 << 10),
		Arch::riscv64 => NonZero::new(4 << 10),
		Arch::sparc64 => NonZero::new(8 << 10),
		_ => None,
	},
	Name::Solaris => match CPU.arch {
		Arch::x86 | Arch::x86_64 => NonZero::new(4 << 10),
		Arch::sparc | Arch::sparc64 => NonZero::new(8 << 10),
		_ => None,
	},
	Name::Fuchsia => match CPU.arch {
		// fuchsia/kernel/arch/*/include/arch/defines.h
		Arch::x86_64 => NonZero::new(4 << 10),
		Arch::aarch64 | Arch::aarch64_be => NonZero::new(4 << 10),
		Arch::riscv64 => NonZero::new(4 << 10),
		_ => None,
	},
	// https://github.com/SerenityOS/serenity/blob/62b938b798dc009605b5df8a71145942fc53808b/Kernel/API/POSIX/sys/limits.h#L11-L13
	// Name::Serenity => NonZero::new(4 << 10),
	Name::Haiku => match CPU.arch {
		// haiku/headers/posix/arch/*/limits.h
		Arch::x86 | Arch::x86_64 => NonZero::new(4 << 10),
		Arch::thumb | Arch::thumbeb | Arch::arm | Arch::armeb => NonZero::new(4 << 10),
		Arch::aarch64 | Arch::aarch64_be => NonZero::new(4 << 10),
		Arch::mips | Arch::mipsel | Arch::mips64 | Arch::mips64el => NonZero::new(4 << 10),
		Arch::powerpc | Arch::powerpc64 | Arch::powerpc64le | Arch::powerpcle => NonZero::new(4 << 10),
		Arch::riscv64 => NonZero::new(4 << 10),
		Arch::sparc64 => NonZero::new(8 << 10),
		_ => None,
	},
	// system/lib/libc/musl/arch/emscripten/bits/limits.h
	Name::Emscripten => NonZero::new(Bytes::KiB(64).as_bytes()),
	// cell/SDK_doc/en/html/C_and_C++_standard_libraries/stdlib.html
	Name::PS3 => match CPU.arch {
		Arch::powerpc64 => NonZero::new(1 << 20), // 1 MiB
		_ => None,
	},
	// https://github.com/ps4dev/ps4sdk/blob/4df9d001b66ae4ec07d9a51b62d1e4c5e270eecc/include/machine/param.h#L95
	Name::PS4 => match CPU.arch {
		Arch::x86_64 | Arch::x86 => NonZero::new(4 << 10),
		_ => None,
	},
	// https://github.com/PS5Dev/PS5SDK/blob/a2e03a2a0231a3a3397fa6cd087a01ca6d04f273/include/machine/param.h#L95
	Name::PS5 => match CPU.arch {
		Arch::x86_64 | Arch::x86 => NonZero::new(16 << 10),
		_ => None,
	},
	Name::Freestanding | Name::Unknown => match CPU.arch {
		Arch::wasm32 | Arch::wasm64 => NonZero::new(64 << 10),
		Arch::riscv32 | Arch::riscv64 => NonZero::new(4 << 10),
		Arch::aarch64 | Arch::aarch64_be => NonZero::new(4 << 10),
		_ => None,
	},
	_ => None,
};

pub const MIN_PAGE_SIZE: Option<usize> = match DEFAULT_MIN_PAGE_SIZE {
	Some(size) => Some(size.get()),
	None => None,
};

// https://ziglang.org/documentation/master/std/#std.heap.page_size_max_default

/// Known maximum page size of the target.
///
/// Targeting a system with a larger page size may require overriding
/// `std.options.page_size_max`, as well as providing a corresponding linker
/// option.
///
/// The actual page size can only be determined at runtime with `page_size`.
pub const DEFAULT_MAX_PAGE_SIZE: Option<NonZero<usize>> = match OS.name {
	// Linux/arch/*/Kconfig
	Name::Linux => match CPU.arch {
		Arch::arc => NonZero::new(16 << 10),
		Arch::thumb | Arch::thumbeb | Arch::arm | Arch::armeb => DEFAULT_MIN_PAGE_SIZE,
		Arch::aarch64 | Arch::aarch64_be => NonZero::new(64 << 10),
		Arch::csky => DEFAULT_MIN_PAGE_SIZE,
		Arch::hexagon => NonZero::new(256 << 10),
		Arch::loongarch32 | Arch::loongarch64 => NonZero::new(64 << 10),
		Arch::m68k => NonZero::new(8 << 10),
		Arch::mips | Arch::mipsel | Arch::mips64 | Arch::mips64el => NonZero::new(64 << 10),
		Arch::powerpc | Arch::powerpc64 | Arch::powerpc64le | Arch::powerpcle => NonZero::new(256 << 10),
		Arch::riscv32 | Arch::riscv64 => DEFAULT_MIN_PAGE_SIZE,
		Arch::s390x => DEFAULT_MIN_PAGE_SIZE,
		Arch::sparc => DEFAULT_MIN_PAGE_SIZE,
		Arch::sparc64 => DEFAULT_MIN_PAGE_SIZE,
		Arch::x86 | Arch::x86_64 => DEFAULT_MIN_PAGE_SIZE,
		Arch::xtensa => DEFAULT_MIN_PAGE_SIZE,
		_ => None,
	},
	Name::DriverKit | Name::MacOS | Name::IOS | Name::TvOS | Name::VisionOS | Name::WatchOS => DEFAULT_MIN_PAGE_SIZE,
	Name::Windows => DEFAULT_MIN_PAGE_SIZE,
	Name::WASI => DEFAULT_MIN_PAGE_SIZE,
	// https://github.com/tianocore/edk2/blob/b158dad150bf02879668f72ce306445250838201/MdePkg/Include/Uefi/UefiBaseType.h#L180-L187
	Name::UEFI => DEFAULT_MIN_PAGE_SIZE,
	Name::FreeBSD => DEFAULT_MIN_PAGE_SIZE,
	Name::NetBSD => match CPU.arch {
		Arch::x86 | Arch::x86_64 => DEFAULT_MIN_PAGE_SIZE,
		Arch::thumb | Arch::thumbeb | Arch::arm | Arch::armeb => DEFAULT_MIN_PAGE_SIZE,
		Arch::aarch64 | Arch::aarch64_be => NonZero::new(64 << 10),
		Arch::mips | Arch::mipsel | Arch::mips64 | Arch::mips64el => NonZero::new(16 << 10),
		Arch::powerpc | Arch::powerpc64 | Arch::powerpc64le | Arch::powerpcle => NonZero::new(16 << 10),
		Arch::sparc => NonZero::new(8 << 10),
		Arch::sparc64 => DEFAULT_MIN_PAGE_SIZE,
		Arch::riscv32 | Arch::riscv64 => DEFAULT_MIN_PAGE_SIZE,
		Arch::m68k => NonZero::new(8 << 10),
		_ => None,
	},
	Name::Dragonfly => DEFAULT_MIN_PAGE_SIZE,
	Name::OpenBSD => DEFAULT_MIN_PAGE_SIZE,
	Name::Solaris => DEFAULT_MIN_PAGE_SIZE,
	Name::Fuchsia => DEFAULT_MIN_PAGE_SIZE,
	// https://github.com/SerenityOS/serenity/blob/62b938b798dc009605b5df8a71145942fc53808b/Kernel/API/POSIX/sys/limits.h#L11-L13
	// Name::Serenity => NonZero::new(4 << 10),
	Name::Haiku => DEFAULT_MIN_PAGE_SIZE,
	// system/lib/libc/musl/arch/emscripten/bits/limits.h
	Name::Emscripten => DEFAULT_MIN_PAGE_SIZE,
	// cell/SDK_doc/en/html/C_and_C++_standard_libraries/stdlib.html
	Name::PS3 => DEFAULT_MIN_PAGE_SIZE,
	// https://github.com/ps4dev/ps4sdk/blob/4df9d001b66ae4ec07d9a51b62d1e4c5e270eecc/include/machine/param.h#L95
	Name::PS4 => DEFAULT_MIN_PAGE_SIZE,
	// https://github.com/PS5Dev/PS5SDK/blob/a2e03a2a0231a3a3397fa6cd087a01ca6d04f273/include/machine/param.h#L95
	Name::PS5 => DEFAULT_MIN_PAGE_SIZE,
	Name::Freestanding => match CPU.arch {
		Arch::wasm32 | Arch::wasm64 => NonZero::new(64 << 10),
		_ => None,
	},
	_ => None,
};

pub const MAX_PAGE_SIZE: Option<usize> = match DEFAULT_MAX_PAGE_SIZE {
	Some(size) => Some(size.get()),
	None => None,
};

// on arm with 4 page sizes
pub const ARM_PAGE_SIZES: &[usize] = &[
	KiB::new(4).as_bytes(),
	KiB::new(16).as_bytes(),
	KiB::new(64).as_bytes(),
	MiB::new(2).as_bytes(),
	MiB::new(32).as_bytes(),
	MiB::new(512).as_bytes(),
	GiB::new(1).as_bytes(),
]; // 4KiB, 16 KiB, 64 KiB, 2 MiB, 32 MiB, 512 MiB, 1 GiB

pub const DEFAULT_PAGE_SIZES: &[usize] = &[
	KiB::new(4).as_bytes(),
	KiB::new(8).as_bytes(),
	KiB::new(16).as_bytes(),
	KiB::new(64).as_bytes(),
	MiB::new(1).as_bytes(),
	MiB::new(2).as_bytes(),
	MiB::new(4).as_bytes(),
	MiB::new(16).as_bytes(),
	MiB::new(32).as_bytes(),
	MiB::new(512).as_bytes(),
	GiB::new(1).as_bytes(),
];

pub const PAGE_SIZES: &[usize] = match target::CPU.arch {
	Arch::arm | Arch::armeb | Arch::aarch64 | Arch::aarch64_be | Arch::aarch64_32 => ARM_PAGE_SIZES,
	_ => DEFAULT_PAGE_SIZES,
};

pub const PLATFORM_ALIGNMENT: Alignment = unsafe {
	Alignment::new_unchecked(usize::max(
		align_of::<f64>(),
		// TODO: should be equivalent of long double if available
		align_of::<usize>(),
	))
};

pub type CacheLineSize = u16;

/// The estimated size of the CPU's cache line when atomically updating memory.
/// Add this much padding or align to this boundary to avoid atomically-updated
/// memory from forcing cache invalidations on near, but non-atomic, memory.
///
/// https://en.wikipedia.org/wiki/False_sharing
/// https://github.com/golang/go/search?q=CacheLinePadSize
pub const CACHE_LINE: CacheLineSize = cache_line_size(crate::target::CPU);

pub const fn cache_line_size(cpu: crate::target::Cpu) -> CacheLineSize {
	use crate::target::CpuArch::*;

	match cpu.arch {
		// x86_64: Starting from Intel's Sandy Bridge, the spatial prefetcher pulls in pairs of 64-byte cache lines at a time.
		// - https://www.intel.com/content/dam/www/public/us/en/documents/manuals/64-ia-32-architectures-optimization-manual.pdf
		// - https://github.com/facebook/folly/blob/1b5288e6eea6df074758f877c849b6e73bbb9fbb/folly/lang/Align.h#L107
		//
		// aarch64: Some big.LITTLE ARM archs have "big" cores with 128-byte cache lines:
		// - https://www.mono-project.com/news/2016/09/12/arm64-icache/
		// - https://cpufun.substack.com/p/more-m1-fun-hardware-information
		//
		// - https://github.com/torvalds/linux/blob/3a7e02c040b130b5545e4b115aada7bacd80a2b6/arch/arc/Kconfig#L212
		// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_ppc64x.go#L9
		x86_64 | aarch64 | aarch64_be | arc | powerpc64 | powerpc64le => 128,

		// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_arm.go#L7
		// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_mips.go#L7
		// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_mipsle.go#L7
		// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_mips64x.go#L9
		// - https://github.com/torvalds/linux/blob/3a7e02c040b130b5545e4b115aada7bacd80a2b6/arch/sparc/include/asm/cache.h#L14
		arm | armeb | thumb | thumbeb | mips | mipsel | mips64 | mips64el | sparc | sparc64 => 32,

		// https://github.com/llvm/llvm-project/blob/e379094328e49731a606304f7e3559d4f1fa96f9/clang/lib/Basic/Targets/Hexagon.h#L145-L151
		hexagon => match cpu.has(crate::target::cpu::Family::Hexagon) {
			true => 64,
			false => 32,
		},

		// - https://github.com/torvalds/linux/blob/3a7e02c040b130b5545e4b115aada7bacd80a2b6/arch/m68k/include/asm/cache.h#L10
		m68k => 16,

		// - https://www.ti.com/lit/pdf/slaa498
		msp430 => 8,

		// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_s390x.go#L7
		// - https://sxauroratsubasa.sakura.ne.jp/documents/guide/pdfs/Aurora_ISA_guide.pdf
		s390x | ve => 256,

		// Other x86 and WASM platforms have 64-byte cache lines.
		// The rest of the architectures are assumed to be similar.
		// - https://github.com/golang/go/blob/dda2991c2ea0c5914714469c4defc2562a907230/src/internal/cpu/cpu_x86.go#L9
		// - https://github.com/golang/go/blob/0a9321ad7f8c91e1b0c7184731257df923977eb9/src/internal/cpu/cpu_loong64.go#L11
		// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_wasm.go#L7
		// - https://github.com/golang/go/blob/19e923182e590ae6568c2c714f20f32512aeb3e3/src/internal/cpu/cpu_riscv64.go#L7
		// - https://github.com/torvalds/linux/blob/3a7e02c040b130b5545e4b115aada7bacd80a2b6/arch/xtensa/variants/csp/include/variant/core.h#L209
		// - https://github.com/torvalds/linux/blob/3a7e02c040b130b5545e4b115aada7bacd80a2b6/arch/csky/Kconfig#L183
		// - https://www.xmos.com/download/The-XMOS-XS3-Architecture.pdf
		_ => 64,
	}
}

// pub const MIN_PAGE_SIZE: usize = PAGE_SIZES[0];
// pub const MAX_PAGE_SIZE: usize = PAGE_SIZES[PAGE_SIZES.len() - 1];

#[inline]
pub const fn is_aligned_to(addr: usize, align: Alignment) -> bool {
	// debug_assert!(round_down_to(addr, align) == addr == (addr & (align - 1) == 0));
	round_down_to(addr, align) == addr
}

#[inline]
pub const fn is_valid_alignment(align: usize) -> bool { align > 0 && align.is_power_of_two() }

#[inline]
pub const fn zig_align_forward(addr: usize, align: Alignment) -> usize {
	zig_align_backward(addr + (align.as_usize() - 1), align)
}

/// Round an address down to the previous (or current) aligned address.
/// The alignment must be a power of 2 and greater than 0.
#[inline]
pub const fn zig_align_backward(addr: usize, align: Alignment) -> usize {
	// 000010000 // example alignment
	// 000001111 // subtract 1
	// 111110000 // binary not
	addr & !(align.as_usize() - 1)
}

// region: Round Up

#[inline(always)]
pub const fn round_up_to(addr: usize, align: Alignment) -> Option<usize> {
	let mask = align.as_usize() - 1;
	Some(leap!(addr.checked_add(mask)) & !mask)
}

// endregion

// region: Round Down

#[inline(always)]
pub const fn round_down_to(addr: usize, align: Alignment) -> usize { addr & !(align.as_usize() - 1) }

// region: Storage

#[allow(unused)]
pub trait Storage: Into<Bytes> {
	fn from_bytes(value: impl Into<Bytes>) -> Result<Self, Bytes>;
	fn as_bytes(&self) -> usize;
}

macro_rules! storage_impl {
	(
		$(#[$outer:meta])*
        $vis:vis struct $Storage:ident($field_vis:vis $T:ty) => |$input:ident| $constructor:block;
        // $($t:tt)*
	) => {
		$(#[$outer])*
		$vis struct $Storage($field_vis $T);

		impl $Storage {
			const DIVISOR: usize = Self::new(1).as_bytes();

			#[inline]
			$vis const fn new($input: $T) -> Self {
				Self($constructor)
			}

			#[inline]
			$vis const fn as_bytes(&self) -> usize {
				self.0 as usize
			}
		}

		impl $crate::mem::Storage for $Storage {
			#[inline]
			fn from_bytes(value: impl Into<Bytes>) -> Result<Self, Bytes> {
				let bytes = value.into().as_bytes();
				#[allow(clippy::modulo_one)]
				match (bytes % Self::DIVISOR) == 0 {
					true => Ok(Self(bytes)),
					false => Err(bytes.into())
				}
			}

			#[inline]
			fn as_bytes(&self) -> usize {
				self.0 as usize
			}
		}

		impl From<$T> for $Storage {
			#[inline]
			fn from(value: $T) -> Self {
				Self::new(value)
			}
		}

		// impl From<$Storage> for Bytes {
		// 	fn from(self: $Storage) -> Self {
		// 		Self(self.as_bytes())
		// 	}
		// }

		// region: Operators

		impl<T: Storage> core::ops::Add<T> for $Storage  {
			type Output = Self;

			fn add(self, rhs: T) -> Self {
				Self(self.0 + rhs.as_bytes())
			}
		}

		impl<T: Storage> core::ops::Sub<T> for $Storage  {
			type Output = Self;

			fn sub(self, rhs: T) -> Self {
				Self(self.0 - rhs.as_bytes())
			}
		}

		impl<T: Storage> core::ops::Mul<T> for $Storage  {
			type Output = Self;

			fn mul(self, rhs: T) -> Self {
				Self(self.0 * rhs.as_bytes())
			}
		}

		impl<T: Storage> core::ops::Div<T> for $Storage  {
			type Output = Self;

			fn div(self, rhs: T) -> Self {
				Self(self.0 / rhs.as_bytes())
			}
		}

		impl<T: Storage> core::ops::AddAssign<T> for $Storage  {
			fn add_assign(&mut self, rhs: T) {
				self.0 += rhs.as_bytes()
			}
		}

		impl<T: Storage> core::ops::SubAssign<T> for $Storage  {
			fn sub_assign(&mut self, rhs: T) {
				self.0 -= rhs.as_bytes()
			}
		}

		impl<T: Storage> core::ops::MulAssign<T> for $Storage  {
			fn mul_assign(&mut self, rhs: T) {
				self.0 *= rhs.as_bytes()
			}
		}

		impl<T: Storage> core::ops::DivAssign<T> for $Storage  {
			fn div_assign(&mut self, rhs: T) {
				self.0 /= rhs.as_bytes()
			}
		}

		// endregion: Operators
	};
}

storage_impl! {
	#[repr(transparent)]
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct Size(usize) => |value| {
		value
	};
}

impl Size {
	#[allow(non_snake_case)]
	pub const fn from_KiB(kib: usize) -> Self { Self(kib * KiB::DIVISOR) }
	#[allow(non_snake_case)]
	pub const fn from_MiB(mib: usize) -> Self { Self(mib * MiB::DIVISOR) }
	#[allow(non_snake_case)]
	pub const fn from_GiB(gib: usize) -> Self { Self(gib * GiB::DIVISOR) }
	#[allow(non_snake_case)]
	pub const fn from_TiB(tib: usize) -> Self { Self(tib * TiB::DIVISOR) }
}

impl From<Size> for Bytes {
	#[inline]
	fn from(size: Size) -> Self { Self(size.0) }
}

storage_impl! {
	#[repr(transparent)]
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct Bytes(usize) => |value| {
		value
	};
}

impl Bytes {
	#[allow(non_snake_case)]
	#[inline(always)]
	pub const fn KiB(kib: usize) -> Self { Self(kib * KiB::DIVISOR) }
	#[allow(non_snake_case)]
	#[inline(always)]
	pub const fn MiB(mib: usize) -> Self { Self(mib * MiB::DIVISOR) }
	#[allow(non_snake_case)]
	#[inline(always)]
	pub const fn GiB(gib: usize) -> Self { Self(gib * GiB::DIVISOR) }
	#[allow(non_snake_case)]
	#[inline(always)]
	pub const fn TiB(tib: usize) -> Self { Self(tib * TiB::DIVISOR) }
	#[allow(non_snake_case)]
	#[inline(always)]
	pub const fn PiB(pib: usize) -> Self { Self(pib * PiB::DIVISOR) }
}

impl Display for Bytes {
	#[inline]
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_fmt(format_args!("{} bytes", self.0))
	}
}

impl core::ops::Add<usize> for Bytes {
	type Output = Self;

	#[inline]
	fn add(self, rhs: usize) -> Self { Self(self.0 + rhs) }
}

impl core::ops::Sub<usize> for Bytes {
	type Output = Self;

	#[inline]
	fn sub(self, rhs: usize) -> Self { Self(self.0 - rhs) }
}

storage_impl! {
	#[repr(transparent)]
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	struct KiB(usize) => |value| {
		value * 1024
	};
}

impl Display for KiB {
	#[inline]
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let value = ((*self) / KiB::new(1)).as_bytes();
		f.write_fmt(format_args!("{} KiB", value))
	}
}

impl From<KiB> for Bytes {
	#[inline]
	fn from(kb: KiB) -> Self { Self(kb.as_bytes()) }
}

storage_impl! {
	#[repr(transparent)]
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	struct MiB(usize) => |value| {
		KiB::new(value).as_bytes() * 1024
	};
}

impl Display for MiB {
	#[inline]
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let value = ((*self) / MiB::new(1)).as_bytes();
		f.write_fmt(format_args!("{} MiB", value))
	}
}

impl From<MiB> for Bytes {
	#[inline]
	fn from(mb: MiB) -> Self { Self(mb.as_bytes()) }
}

storage_impl! {
	#[repr(transparent)]
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	struct GiB(usize) => |value| {
		MiB::new(value).as_bytes() * 1024
	};
}

impl Display for GiB {
	#[inline]
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let value = ((*self) / GiB::new(1)).as_bytes();
		f.write_fmt(format_args!("{} GiB", value))
	}
}

impl From<GiB> for Bytes {
	#[inline]
	fn from(gb: GiB) -> Self { Self(gb.as_bytes()) }
}

storage_impl! {
	#[repr(transparent)]
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	struct TiB(usize) => |value| {
		GiB::new(value).as_bytes() * 1024
	};
}

impl Display for TiB {
	#[inline]
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let value = ((*self) / TiB::new(1)).as_bytes();
		f.write_fmt(format_args!("{} TiB", value))
	}
}

impl From<TiB> for Bytes {
	#[inline]
	fn from(tb: TiB) -> Self { Self(tb.as_bytes()) }
}

storage_impl! {
	#[repr(transparent)]
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	struct PiB(usize) => |value| {
		TiB::new(value).as_bytes() * 1024
	};
}

impl Display for PiB {
	#[inline]
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let value = ((*self) / PiB::new(1)).as_bytes();
		f.write_fmt(format_args!("{} PiB", value))
	}
}

impl From<PiB> for Bytes {
	#[inline]
	fn from(pb: PiB) -> Self { Self(pb.as_bytes()) }
}

// endregion: Storage

#[cfg(test)]
mod test {
	use super::*;
	use crate::ptr;

	#[test]
	#[cfg_attr(miri, ignore)]
	fn test_round_up() {
		let alignment = Alignment::new(4).unwrap();
		assert_eq!(
			ptr::round_up(ptr::without_provenance_mut(0x3002), alignment).map(|x| x.addr()),
			round_up_to(0x3002, alignment),
		);

		// Write 10 tests for round_up_to/round_ptr_up_to

		assert_eq!(round_up_to(0x3002, Alignment::new(4).unwrap()), Some(0x3004));
		assert_eq!(round_up_to(0x3003, Alignment::new(4).unwrap()), Some(0x3004));
		assert_eq!(round_up_to(0x3004, Alignment::new(4).unwrap()), Some(0x3004));

		assert_eq!(
			ptr::round_up(ptr::without_provenance_mut(0x3002), Alignment::new(4).unwrap()).map(|x| x.addr()),
			Some(0x3004)
		);
		assert_eq!(
			ptr::round_up(ptr::without_provenance_mut(0x3003), Alignment::new(4).unwrap()).map(|x| x.addr()),
			Some(0x3004)
		);
		assert_eq!(
			ptr::round_up(ptr::without_provenance_mut(0x3004), Alignment::new(4).unwrap()).map(|x| x.addr()),
			Some(0x3004)
		);
	}

	#[test]
	#[cfg_attr(miri, ignore)]
	fn test_round_down() {
		let alignment = Alignment::new(4).unwrap();
		assert_eq!(
			ptr::round_down(ptr::without_provenance_mut(0x3002), alignment).addr(),
			round_down_to(0x3002, alignment),
		);
	}
}
