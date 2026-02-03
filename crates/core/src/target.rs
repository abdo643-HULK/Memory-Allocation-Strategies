// https://mcyoung.xyz/2025/04/14/target-triples/
// https://sourceforge.net/p/predef/wiki/OperatingSystems/
// https://github.com/bkaradzic/bx/blob/master/include/bx/platform.h

use core::{
	ops::{Bound, Range, RangeBounds},
	str::FromStr,
};

use self::android::NDK;

pub use cpu::{Arch as CpuArch, Endian as CpuEndian, Model as CpuModel};
pub use os::{Family as OsFamily, Name as OsName};

// <arch><sub>-<vendor>-<sys>-<abi>
pub const TARGET_TRIPLE: &str = env!("_TARGET");
pub const RUST_TARGET_TRIPLE: &str = env!("RUST_TARGET");

pub const TARGET_ARCH: &str = env!("CARGO_CFG_TARGET_ARCH");
pub const TARGET_VENDOR: &str = env!("CARGO_CFG_TARGET_VENDOR");
pub const TARGET_OS: &str = env!("CARGO_CFG_TARGET_OS");
pub const TARGET_OS_VERSION: &str = env!("CARGO_CFG_TARGET_OS_VERSION");
pub const TARGET_ENV: &str = env!("CARGO_CFG_TARGET_ENV");
pub const TARGET_ENV_ABI: &str = env!("CARGO_CFG_TARGET_ABI");

pub const TARGET_FAMILY: &str = env!("CARGO_CFG_TARGET_FAMILY"); //  wasm, unix, windows
pub const TARGET_POINTER_WIDTH: &str = env!("CARGO_CFG_TARGET_POINTER_WIDTH"); // 32, 64
pub const TARGET_ENDIAN: &str = env!("CARGO_CFG_TARGET_ENDIAN"); // little, big

const TARGET: Target = parse(EnvVars::compile_time());

pub const CPU: Cpu = TARGET.cpu;
pub const CPU_ARCH: CpuArch = TARGET.cpu.arch;
pub const OS: Os = TARGET.os;
pub const OS_NAME: OsName = TARGET.os.name;
pub const ENV: Option<Environment> = TARGET.env;
pub const ABI: Option<Abi> = TARGET.abi;
pub const OBJECT_FORMAT: ObjectFormat = TARGET.object_format;

pub const CARGO_ENV_VARS: &[&str] = &[
	"CARGO_CFG_TARGET_ARCH",
	"CARGO_CFG_TARGET_VENDOR",
	"CARGO_CFG_TARGET_OS",
	// "CARGO_CFG_TARGET_OS_VERSION",
	"CARGO_CFG_TARGET_ENV",
	"CARGO_CFG_TARGET_ABI",
	"CARGO_CFG_TARGET_FAMILY",
	"CARGO_CFG_TARGET_POINTER_WIDTH",
	"CARGO_CFG_TARGET_ENDIAN",
];

#[cfg(feature = "build")]
#[inline]
pub fn from_env() -> Target { parse(EnvVars::read()) }

#[inline]
pub const fn parse(
	EnvVars {
		target_arch,
		target_vendor,
		target_os,
		target_os_version,
		target_env,
		target_abi,
		target_family,
		target_pointer_width,
		target_endian,
	}: EnvVars,
) -> Target {
	let cpu_arch = CpuArch::parse(target_arch);
	let os_name = OsName::parse(target_os);
	let env = Environment::parse(target_env);
	let abi = Abi::parse(target_abi);

	let calling_convention = CallingConvention::new(&os_name, &cpu_arch, env.as_ref(), abi.as_ref());

	Target {
		vendor: Vendor::parse(target_vendor),
		cpu: Cpu::new(
			cpu_arch,
			CpuModel::new(),
			CpuEndian::parse(target_endian),
			cpu::PointerWidth::parse(target_pointer_width),
		),
		os: Os::new(
			os_name,
			VersionRange::rust_default(os_name, cpu_arch),
			OsFamily::parse(target_family),
		),
		env: Environment::parse(target_env),
		abi: Abi::parse(target_abi),
		object_format: ObjectFormat::new(os_name, cpu_arch),
		calling_convention,
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EnvVars<'a> {
	pub target_arch: &'a str,
	pub target_vendor: &'a str,
	pub target_os: &'a str,
	pub target_os_version: &'a str,
	pub target_env: &'a str,
	pub target_abi: &'a str,
	pub target_family: &'a str,        //  wasm, unix, windows
	pub target_pointer_width: &'a str, // 32, 64
	pub target_endian: &'a str,        // little, big
}

impl EnvVars<'static> {
	pub const fn compile_time() -> Self {
		EnvVars {
			target_arch: TARGET_ARCH,
			target_vendor: TARGET_VENDOR,
			target_os: TARGET_OS,
			target_os_version: TARGET_OS_VERSION,
			target_env: TARGET_ENV,
			target_abi: TARGET_ENV_ABI,
			target_family: TARGET_FAMILY,
			target_pointer_width: TARGET_POINTER_WIDTH,
			target_endian: TARGET_ENDIAN,
		}
	}

	#[cfg(feature = "build")]
	pub fn read() -> Self {
		use std::env;

		#[derive(Debug, Clone)]
		struct OwnedEnvs {
			target_arch: String,
			target_vendor: String,
			target_os: String,
			target_os_version: String,
			target_env: String,
			target_env_abi: String,
			target_family: String,
			target_pointer_width: String,
			target_endian: String,
		}

		static ONCE: std::sync::OnceLock<OwnedEnvs> = std::sync::OnceLock::new();
		let envs = ONCE.get_or_init(|| {
			let target_arch = env::var("CARGO_CFG_TARGET_ARCH").expect("CARGO_CFG_TARGET_ARCH is not set");
			let target_vendor = env::var("CARGO_CFG_TARGET_VENDOR").expect("CARGO_CFG_TARGET_VENDOR is not set");
			let target_os = env::var("CARGO_CFG_TARGET_OS").expect("CARGO_CFG_TARGET_OS is not set");
			let target_os_version = env::var("CARGO_CFG_TARGET_OS_VERSION").unwrap_or_default(); // not all targets have a version
			let target_env = env::var("CARGO_CFG_TARGET_ENV").expect("CARGO_CFG_TARGET_ENV is not set");
			let target_abi = env::var("CARGO_CFG_TARGET_ABI").unwrap_or_default(); // not all targets have an abi
			let target_family = env::var("CARGO_CFG_TARGET_FAMILY").expect("CARGO_CFG_TARGET_FAMILY is not set");
			let target_pointer_width =
				env::var("CARGO_CFG_TARGET_POINTER_WIDTH").expect("CARGO_CFG_TARGET_POINTER_WIDTH is not set");
			let target_endian = env::var("CARGO_CFG_TARGET_ENDIAN").expect("CARGO_CFG_TARGET_ENDIAN is not set");

			OwnedEnvs {
				target_arch,
				target_vendor,
				target_os,
				target_os_version,
				target_env,
				target_env_abi: target_abi,
				target_family,
				target_pointer_width,
				target_endian,
			}
		});

		EnvVars {
			target_arch: &envs.target_arch,
			target_vendor: &envs.target_vendor,
			target_os: &envs.target_os,
			target_os_version: &envs.target_os_version,
			target_env: &envs.target_env,
			target_abi: &envs.target_env_abi,
			target_family: &envs.target_family,
			target_pointer_width: &envs.target_pointer_width,
			target_endian: &envs.target_endian,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Target {
	pub vendor: Option<Vendor>,
	pub cpu: Cpu,
	pub os: Os,
	pub env: Option<Environment>,
	pub object_format: ObjectFormat,
	pub abi: Option<Abi>,
	pub calling_convention: CallingConvention,
}

// https://doc.rust-lang.org/reference/items/external-blocks.html
// https://learn.microsoft.com/en-us/windows/win32/api/oaidl/ne-oaidl-callconv
// https://ziglang.org/documentation/master/std/#std.builtin.CallingConvention
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CallingConvention {
	Rust,
	C,
	System,
	// System specific
	Cdecl,
	Stdcall,
	Win64,
	SysV64,
	Aapcs,
	Fastcall,
	Thiscall,
	EfiApi,
}

impl CallingConvention {
	#[inline]
	pub const fn new(os: &os::Name, arch: &cpu::Arch, env: Option<&Environment>, abi: Option<&Abi>) -> Self {
		use cpu::Arch;
		use os::Name;

		Self::System
	}

	pub const fn parse(cc: &str) -> Result<Self, Unknown> {
		Ok(match cc.as_bytes() {
			b"Rust" | b"rust" => Self::Rust,
			b"C" | b"c" => Self::C,
			b"System" | b"system" => Self::System,
			b"cdecl" => Self::Cdecl,
			b"stdcall" => Self::Stdcall,
			b"Win64" | b"win64" => Self::Win64,
			b"sysv64" => Self::SysV64,
			b"aapcs" => Self::Aapcs,
			b"fastcall" => Self::Fastcall,
			b"thiscall" => Self::Thiscall,
			b"efiapi" => Self::EfiApi,
			_ => return Err(Unknown),
		})
	}
}

impl TryFrom<&str> for CallingConvention {
	type Error = Unknown;

	#[inline]
	fn try_from(value: &str) -> Result<Self, Self::Error> { Self::parse(value) }
}

impl FromStr for CallingConvention {
	type Err = Unknown;

	fn from_str(s: &str) -> Result<Self, Self::Err> { Self::parse(s) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Unknown;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Vendor {
	Unknown,
	Apple,
	Amd,
	Arm,
	Pc,
	Nvidia,
	Nintendo,
	Sony, // Sony Interactive Entertainment (SIE), Sony Computer Entertainment Inc. (SCEI)
	WindRiverSystems,
	RiscZero,
	Espressif,
	Uwp,
	// Xbox or Microsoft
	// Rust: `sun`, `unikraft`, `fortanix`, `ibm`, `kmc`, `win7`
}

#[cfg(target_vendor = "xbox")]
fn target_vendor() {}

impl Vendor {
	#[inline]
	pub const fn parse(vendor: &str) -> Option<Self> {
		Some(match vendor.as_bytes() {
			b"unknown" => Self::Unknown,
			b"apple" => Self::Apple,
			b"amd" => Self::Amd,
			b"arm" => Self::Arm,
			b"pc" => Self::Pc,
			b"nintendo" => Self::Nintendo,
			b"nvidia" => Self::Nvidia,
			b"sony" | b"scei" | b"sie" => Self::Sony,
			b"wrs" => Self::WindRiverSystems,
			b"risc0" => Self::RiscZero,
			b"esp" | b"espressif" => Self::Espressif,
			b"uwp" => Self::Uwp,
			_ => return None,
		})
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Processor {
	Gpu,
	Cpu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cpu {
	pub arch: cpu::Arch,
	pub model: cpu::Model,
	// pub features: cpu::Features,
	pub endianess: cpu::Endian,
	pub pointer_width: u8,
}

impl Cpu {
	#[inline]
	pub const fn new(
		arch: cpu::Arch,
		model: cpu::Model,
		endian: cpu::Endian,
		pointer_width: cpu::PointerWidth,
	) -> Self {
		Self {
			arch,
			model,
			endianess: endian,
			pointer_width: pointer_width.0,
		}
	}

	#[inline]
	pub const fn endianess(endian_str: &str) -> cpu::Endian {
		match endian_str.as_bytes() {
			b"little" => cpu::Endian::Little,
			b"big" => cpu::Endian::Big,
			_ => panic!("Unknown target endian"), // core::hint::unreachable_unchecked();
		}
	}

	#[inline]
	pub const fn is_little_endian(&self) -> bool { matches!(self.endianess, cpu::Endian::Little) }

	#[inline]
	pub const fn is_big_endian(&self) -> bool { matches!(self.endianess, cpu::Endian::Big) }

	/// Returns true if `feature` is enabled.
	pub const fn has(&self, family: cpu::Family /* feature: cpu::Feature */) -> bool {
		match self.arch.family() as isize == family as isize {
			true => panic!("TODO: Check feature"), // self.features.isEnabled(@intFromEnum(feature)),
			false => false,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Environment {
	Android,
	Gnu,
	Musl,
	UClibc,
	Newlib,
	Msvc,
	OpenHarmony, // OHOS
	Psx,         // Sony PlayStation
	             // nto70 | nto71 // QNX Neutrino 7.0 and 7.1
}

#[cfg(target_env = "none")]
fn target_env() {}

// NOTE: libc implementations: glibc (standard on unix (except darwin)), musl, uClibc, newlib
// see: https://en.wikipedia.org/wiki/C_standard_library#Implementations
impl Environment {
	#[inline]
	const fn parse(env: &str) -> Option<Self> {
		Some(match env.as_bytes() {
			b"android" | b"androideabi" => Self::Android,
			b"gnu" | b"gnueabi" | b"gnuabi64" | b"gnueabihf" | b"gnullvm" | b"gnux32" | b"gnuspe" => Self::Gnu,
			b"musl" | b"musleabi" | b"musleabihf" | b"muslabi64" => Self::Musl, // minimum supported version is 1.2.3
			b"uclibc" | b"uclibceabi" | b"uclibceabihf" => Self::UClibc,
			b"newlib" | b"newlibeabi" | b"newlibeabihf" => Self::Newlib,
			b"msvc" => Self::Msvc,
			b"ohos" => Self::OpenHarmony,
			_ => return None,
		})
	}

	#[inline]
	pub const fn is_android(&self) -> bool { matches!(self, Self::Android) }

	#[inline]
	pub const fn is_gnu(&self) -> bool { matches!(self, Self::Gnu) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Abi {
	Abi64,
	Abiv2,
	Abiv2hf,
	Eabi,
	Eabihf,
	Elf,
	MacCatalyst,
	Simulator,
	Llvm,
	Ilp32,
	Spe,
	Uwp,
	X32,
}

#[cfg(target_abi = "none")]
fn target_abi() {}

impl Abi {
	#[inline]
	pub const fn parse(env: &str) -> Option<Self> {
		Some(match env.as_bytes() {
			b"abi64" => Self::Abi64,
			b"abiv2" => Self::Abiv2,
			b"abiv2hf" => Self::Abiv2hf,
			b"eabi" => Self::Eabi,
			b"eabihf" => Self::Eabihf,
			b"elf" => Self::Elf,
			b"macabi" => Self::MacCatalyst,
			b"sim" | b"simulator" => Self::Simulator,
			b"llvm" => Self::Llvm,
			b"ilp32" => Self::Ilp32,
			b"spe" => Self::Spe,
			b"uwp" => Self::Uwp,
			b"x32" => Self::X32,
			_ => return None,
		})
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Os {
	pub name: OsName,
	pub version: VersionRange,
	pub family: OsFamily,
}

impl Os {
	#[inline]
	pub const fn new(name: OsName, version: VersionRange, family: OsFamily) -> Self { Self { name, version, family } }

	/// On Darwin, we always link libSystem which contains libc.
	/// Similarly on FreeBSD and NetBSD we always link system libc
	/// since this is the stable syscall interface.
	#[inline]
	pub const fn requires_libc(&self) -> bool {
		matches!(
			self.name,
			os::Name::FreeBSD
				| os::Name::NetBSD
				| os::Name::OpenBSD
				| os::Name::Dragonfly
				| os::Name::MacOS
				| os::Name::IOS
				| os::Name::TvOS
				| os::Name::WatchOS
				| os::Name::Haiku
				| os::Name::Solaris
		)
	}
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectFormat {
	Coff,
	XCoff,
	#[default]
	Elf,
	Macho,
	Wasm,
	SpirV,
	Nvptx,
}

impl ObjectFormat {
	#[inline]
	const fn new(os: os::Name, arch: cpu::Arch) -> Self {
		match os {
			OsName::AIX => Self::XCoff,
			OsName::Windows | OsName::UEFI => Self::Coff,
			OsName::MacOS | OsName::IOS | OsName::TvOS | OsName::WatchOS | OsName::VisionOS | OsName::DriverKit => {
				Self::Macho
			},
			OsName::WASI | OsName::Emscripten => Self::Wasm,
			_ => match arch {
				CpuArch::wasm32 | CpuArch::wasm64 => Self::Wasm,
				CpuArch::spirv32 | CpuArch::spirv64 => Self::SpirV,
				CpuArch::nvptx | CpuArch::nvptx64 => Self::Nvptx,
				_ => Self::Elf,
			},
		}
	}

	#[inline]
	pub const fn file_extension(&self) -> &'static str {
		match self {
			Self::Coff => "obj",
			Self::Elf | Self::Macho | Self::Wasm | Self::XCoff => "o",
			Self::SpirV => "spv",
			Self::Nvptx => "ptx",
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VersionRange {
	None,
	Semver(SemVerRange),
	Linux(linux::VersionRange),
	Windows(windows::VersionRange),
	Android(android::VersionRange),
}

impl VersionRange {
	#[inline]
	pub const fn rust_default(tag: os::Name, arch: cpu::Arch) -> Self {
		use cpu::Arch;
		use os::Name;

		let default_linux = linux::VersionRange {
			range: SemVerRange {
				min: SemVer {
					major: 3,
					minor: 2,
					patch: 0,
				},
				max: SemVer {
					major: 5,
					minor: 10,
					patch: 81,
				},
			},
			glibc: SemVer {
				major: 2,
				minor: 17,
				patch: 0,
			},
		};
		match tag {
			Name::IOS => Self::Semver(SemVerRange {
				min: SemVer {
					major: 10,
					minor: 0,
					patch: 0,
				},
				max: SemVer {
					major: 17,
					minor: 0,
					patch: 0,
				},
			}),
			Name::TvOS => Self::Semver(SemVerRange {
				min: SemVer {
					major: 10,
					minor: 0,
					patch: 0,
				},
				max: SemVer {
					major: 17,
					minor: 0,
					patch: 0,
				},
			}),
			Name::WatchOS => Self::Semver(SemVerRange {
				min: SemVer {
					major: 5,
					minor: 0,
					patch: 0,
				},
				max: SemVer {
					major: 9,
					minor: 6,
					patch: 1,
				},
			}),
			Name::MacOS => match arch {
				Arch::aarch64 => Self::Semver(SemVerRange {
					min: SemVer {
						major: 11,
						minor: 0,
						patch: 0,
					},
					max: SemVer {
						major: 13,
						minor: 3,
						patch: 0,
					},
				}),
				Arch::x86_64 => Self::Semver(SemVerRange {
					min: SemVer {
						major: 10,
						minor: 12,
						patch: 0,
					},
					max: SemVer {
						major: 13,
						minor: 3,
						patch: 0,
					},
				}),
				_ => unreachable!(),
			},
			Name::Windows => Self::Windows(windows::VersionRange {
				min: windows::Version::Win7,
				max: windows::Version::LATEST,
			}),
			Name::Linux => Self::Linux({
				let default = default_linux;
				linux::VersionRange {
					range: SemVerRange {
						min: match arch {
							Arch::aarch64 => SemVer::new(4, 1, 0),
							Arch::mips | Arch::mips64 => SemVer::new(4, 4, 0),
							Arch::powerpc64le => SemVer::new(3, 10, 0),
							Arch::riscv64 => SemVer::new(4, 20, 0),
							_ => default.range.min,
						},
						..default.range
					},
					glibc: match arch {
						Arch::aarch64 => SemVer::new(4, 1, 0),
						Arch::mips | Arch::mips64 => SemVer::new(2, 23, 0),
						Arch::riscv64 => SemVer::new(2, 29, 0),
						_ => default.glibc,
					},
				}
			}),
			Name::FreeBSD => Self::Semver(SemVerRange {
				min: SemVer {
					major: 11,
					minor: 4,
					patch: 0,
				},
				max: SemVer {
					major: 13,
					minor: 1,
					patch: 0,
				},
			}),
			Name::Android => Self::Android({
				let default = default_linux;
				android::VersionRange {
					kernel: linux::VersionRange {
						range: SemVerRange {
							min: SemVer::new(4, 1, 0),
							..default.range
						},
						glibc: match arch {
							Arch::aarch64 => SemVer::new(4, 1, 0),
							_ => default.glibc,
						},
					},
					range: SemVerRange {
						min: SemVer::new(4, 1, 0),
						max: SemVer::new(31, 0, 0),
					},
					api_level: NDK::R21.min_api_level(),
				}
			}),
			_ => Self::None,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SemVerRange {
	pub min: SemVer,
	pub max: SemVer,
}

impl SemVerRange {
	#[inline]
	pub const fn new(min: SemVer, max: SemVer) -> Self { Self { min, max } }

	#[inline]
	pub const fn from_range(range: Range<SemVer>) -> Self {
		Self {
			min: range.start,
			max: range.end,
		}
	}

	#[inline]
	pub fn is_at_least(&self, ver: SemVer) -> Option<bool> {
		if !self.min.lt(&ver) {
			return Some(true);
		}

		if self.max.lt(&ver) {
			return Some(false);
		}

		None
	}
}

impl RangeBounds<SemVer> for SemVerRange {
	fn start_bound(&self) -> Bound<&SemVer> { Bound::Included(&self.min) }

	fn end_bound(&self) -> Bound<&SemVer> { Bound::Excluded(&self.max) }
}

impl From<Range<SemVer>> for SemVerRange {
	fn from(range: Range<SemVer>) -> Self { Self::from_range(range) }
}

impl From<SemVerRange> for Range<SemVer> {
	fn from(range: SemVerRange) -> Self {
		Self {
			start: range.min,
			end: range.max,
		}
	}
}

// type SemanticVersionRange = Range<SemanticVersion>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SemVer {
	pub major: usize,
	pub minor: usize,
	pub patch: usize,
}

impl SemVer {
	pub const LATEST_MACOS: Self = Self::new(13, 3, 0);
	pub const LATEST_IOS: Self = Self::new(17, 0, 0);
	pub const LATEST_TVOS: Self = Self::new(17, 0, 0);
	pub const LATEST_WATCHOS: Self = Self::new(9, 6, 1);
	pub const LATEST_LINUX: Self = Self::new(6, 5, 2);
}

impl SemVer {
	pub const fn new(major: usize, minor: usize, patch: usize) -> Self { Self { major, minor, patch } }
}

impl FromStr for SemVer {
	type Err = core::num::IntErrorKind;

	fn from_str(s: &str) -> Result<Self, Self::Err> {
		let mut parts = s.split('.');

		let major = parts
			.next()
			.ok_or(core::num::IntErrorKind::Empty)?
			.parse::<usize>()
			.map_err(|err| err.kind().clone())?;

		let minor = match parts.next() {
			Some(minor) => minor.parse::<usize>().map_err(|err| err.kind().clone())?,
			None => 0,
		};

		let patch = match parts.next() {
			Some(minor) => minor.parse::<usize>().map_err(|err| err.kind().clone())?,
			None => 0,
		};

		Ok(Self { major, minor, patch })
	}
}

pub mod cpu {
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub enum Endian {
		Little,
		Big,
	}

	impl Endian {
		#[inline]
		pub const fn parse(endian_str: &str) -> Self {
			match endian_str.as_bytes() {
				b"little" => Self::Little,
				b"big" => Self::Big,
				_ => panic!("Unknown target endian"), // core::hint::unreachable_unchecked();
			}
		}
	}

	#[allow(non_camel_case_types)]
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub enum Arch {
		arm,
		armeb,
		aarch64,
		aarch64_be,
		aarch64_32, // rust: arm64_32
		arc,
		avr,
		bpfel,
		bpfeb,
		csky,
		dxil,
		hexagon,
		loongarch32,
		loongarch64,
		m68k,
		mips,
		mipsel,
		mips64,
		mips64el,
		msp430,
		powerpc,
		powerpcle,
		powerpc64,
		powerpc64le,
		r600,
		amdgcn,
		riscv32,
		riscv64,
		sparc,
		sparc64,
		sparcel,
		s390x,
		tce,
		tcele,
		thumb,
		thumbeb,
		x86,
		x86_64,
		xcore,
		xtensa,
		nvptx,
		nvptx64,
		le32,
		le64,
		amdil,
		amdil64,
		hsail,
		hsail64,
		spir,
		spir64,
		spirv32,
		spirv64,
		kalimba,
		shave,
		lanai,
		wasm32,
		wasm64,
		renderscript32,
		renderscript64,
		ve,
		spu_2,
	}

	impl Arch {
		#[inline]
		pub const fn family(&self) -> Family {
			use Arch::*;

			match *self {
				amdgcn => Family::Amdgcn,
				arc => Family::Arc,
				arm | armeb | thumb | thumbeb => Family::Arm,
				aarch64 | aarch64_be => Family::Aarch64,
				avr => Family::Avr,
				bpfel | bpfeb => Family::Bpf,
				csky => Family::Csky,
				hexagon => Family::Hexagon,
				kalimba => Family::Kalimba,
				lanai => Family::Lanai,
				loongarch32 | loongarch64 => Family::LoongArch,
				m68k => Family::M68k,
				mips | mipsel | mips64 | mips64el => Family::Mips,
				msp430 => Family::Msp430,
				nvptx | nvptx64 => Family::Nvptx,
				powerpc | powerpcle | powerpc64 | powerpc64le => Family::PowerPC,
				riscv32 | riscv64 => Family::RiscV,
				s390x => Family::S390x,
				sparc | sparc64 => Family::Sparc,
				spirv32 | spirv64 => Family::SpirV,
				ve => Family::Ve,
				wasm32 | wasm64 => Family::Wasm,
				x86 | x86_64 => Family::X86,
				xcore => Family::XCore,
				xtensa => Family::Xtensa,
				aarch64_32 | dxil | r600 | sparcel | tce | tcele | le32 | le64 | amdil | amdil64 | hsail | hsail64
				| spir | spir64 | shave | renderscript32 | renderscript64 | spu_2 => panic!("TODO: Family not implemented"),
			}
		}

		#[inline]
		pub const fn parse(arch_str: &str) -> Self {
			match arch_str.as_bytes() {
				b"arm" => Self::arm,
				b"armeb" => Self::armeb,
				b"aarch64" => Self::aarch64,
				b"aarch64_be" => Self::aarch64_be,
				b"aarch64_32" => Self::aarch64_32,
				b"arc" => Self::arc,
				b"avr" => Self::avr,
				b"bpfel" => Self::bpfel,
				b"bpfeb" => Self::bpfeb,
				b"csky" => Self::csky,
				b"dxil" => Self::dxil,
				b"hexagon" => Self::hexagon,
				b"loongarch32" => Self::loongarch32,
				b"loongarch64" => Self::loongarch64,
				b"m68k" => Self::m68k,
				b"mips" => Self::mips,
				b"mipsel" => Self::mipsel,
				b"mips64" => Self::mips64,
				b"mips64el" => Self::mips64el,
				b"msp430" => Self::msp430,
				b"powerpc" => Self::powerpc,
				b"powerpcle" => Self::powerpcle,
				b"powerpc64" => Self::powerpc64,
				b"powerpc64le" => Self::powerpc64le,
				b"r600" => Self::r600,
				b"amdgcn" => Self::amdgcn,
				b"riscv32" => Self::riscv32,
				b"riscv64" => Self::riscv64,
				b"sparc" => Self::sparc,
				b"sparc64" => Self::sparc64,
				b"sparcel" => Self::sparcel,
				b"s390x" => Self::s390x,
				b"tce" => Self::tce,
				b"tcele" => Self::tcele,
				b"thumb" => Self::thumb,
				b"thumbeb" => Self::thumbeb,
				b"x86" => Self::x86,
				b"x86_64" => Self::x86_64,
				b"xcore" => Self::xcore,
				b"xtensa" => Self::xtensa,
				b"nvptx" => Self::nvptx,
				b"nvptx64" => Self::nvptx64,
				b"le32" => Self::le32,
				b"le64" => Self::le64,
				b"amdil" => Self::amdil,
				b"amdil64" => Self::amdil64,
				b"hsail" => Self::hsail,
				b"hsail64" => Self::hsail64,
				b"spir" => Self::spir,
				b"spir64" => Self::spir64,
				b"spirv32" => Self::spirv32,
				b"spirv64" => Self::spirv64,
				b"kalimba" => Self::kalimba,
				b"shave" => Self::shave,
				b"lanai" => Self::lanai,
				b"wasm32" => Self::wasm32,
				b"wasm64" => Self::wasm64,
				b"renderscript32" => Self::renderscript32,
				b"renderscript64" => Self::renderscript64,
				b"ve" => Self::ve,
				b"spu_2" => Self::spu_2,
				_ => panic!("Unsupported target arch"),
			}
		}
	}

	impl Arch {
		#[inline]
		pub const fn is_x86(&self) -> bool { matches!(self, Self::x86 | Self::x86_64) }

		#[inline]
		pub const fn is_arm(&self) -> bool { matches!(self, Self::arm | Self::armeb) }

		#[inline]
		pub const fn is_aarch64(&self) -> bool { matches!(self, Self::aarch64 | Self::aarch64_be | Self::aarch64_32) }

		#[inline]
		pub const fn is_thumb(&self) -> bool { matches!(self, Self::thumb | Self::thumbeb) }

		#[inline]
		pub const fn is_wasm(&self) -> bool { matches!(self, Self::wasm32 | Self::wasm64) }

		#[inline]
		pub const fn is_riscv(&self) -> bool { matches!(self, Self::riscv32 | Self::riscv64) }

		#[inline]
		pub const fn is_mips(&self) -> bool {
			matches!(self, Self::mips | Self::mipsel | Self::mips64 | Self::mips64el)
		}

		#[inline]
		pub const fn is_powerpc(&self) -> bool {
			matches!(
				self,
				Self::powerpc | Self::powerpcle | Self::powerpc64 | Self::powerpc64le
			)
		}

		#[inline]
		pub const fn is_powerpc64(&self) -> bool { matches!(self, Self::powerpc64 | Self::powerpc64le) }

		#[inline]
		pub const fn is_nvptx(&self) -> bool { matches!(self, Self::nvptx | Self::nvptx64) }

		pub const fn generic_name(&self) -> &'static str {
			use Arch::*;
			match self {
				arm | armeb | thumb | thumbeb => "arm",
				aarch64 | aarch64_be | aarch64_32 => "aarch64",
				bpfeb | bpfel => "bpf",
				loongarch32 | loongarch64 => "loongarch",
				mips | mipsel | mips64 | mips64el => "mips",
				powerpc | powerpcle | powerpc64 | powerpc64le => "powerpc",
				riscv32 | riscv64 => "riscv",
				sparc | sparc64 | sparcel => "sparc",
				tce | tcele => "tce",
				x86 | x86_64 => "x86",
				amdil | amdil64 => "amdil",
				hsail | hsail64 => "hsail",
				nvptx | nvptx64 => "nvptx",
				spirv32 | spirv64 => "spirv",
				wasm32 | wasm64 => "wasm",
				renderscript32 | renderscript64 => "renderscript",
				_ => "unknown",
			}
		}
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub enum Family {
		Amdgcn,
		Arc,
		Arm,
		Aarch64,
		Avr,
		Bpf,
		Csky,
		Hexagon,
		Kalimba,
		Lanai,
		LoongArch,
		M68k,
		Mips,
		Msp430,
		Nvptx,
		Or1k,
		PowerPC,
		Propeller,
		RiscV,
		S390x,
		Sparc,
		SpirV,
		Ve,
		Wasm,
		X86,
		XCore,
		Xtensa,
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct Model;

	impl Model {
		#[inline]
		pub const fn new() -> Self { Self {} }
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct PointerWidth(pub u8);

	impl PointerWidth {
		#[inline]
		pub const fn new(width: u8) -> Self {
			match width {
				16 => Self(16),
				32 => Self(32),
				64 => Self(64),
				128 => Self(128),
				_ => panic!("Unsupported pointer width"),
			}
		}

		#[inline]
		pub const fn parse(width: &str) -> Self {
			match width.as_bytes() {
				b"16" => Self(16),
				b"32" => Self(32),
				b"64" => Self(64),
				b"128" => Self(128),
				_ => panic!("Unsupported pointer width"),
			}
		}
	}
}

pub mod os {
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub enum Name {
		Freestanding, // Bare-metal (in Rust, this is the same as None)
		Android,
		Fuchsia,
		Linux,
		Windows,
		// region: Apple platforms
		MacOS,
		IOS,
		TvOS,
		WatchOS,
		VisionOS,
		DriverKit,
		// endregion: Apple platforms

		// region: BSD platforms
		FreeBSD,
		NetBSD,
		OpenBSD,
		Dragonfly,
		// endregion: BSD platforms
		Solaris,
		Haiku,
		AIX,
		Hermit, // HermitCore Unikernel/Multikernel
		UEFI,
		Redox,
		// region: Web targets
		WASI,
		Emscripten,
		// endregion: Web targets
		// region: Nintendo platforms
		Horizon, // Nintendo Switch, 3DS
		// Switch,
		// DS3, // Nintendo 3DS
		// endregion: Nintendo platforms
		// region: Sony platforms
		PSP,
		PSX,  // PS1
		Vita, // https://vitasdk.org/
		// endregion: Sony platforms
		// region: GPU
		CUDA, // NVIDIA CUDA
		// endregion

		// The following aren't directly supported by rustc, but by llvm:
		//
		KFreeBSD,
		ZOS,
		RTEMS,
		ELFIAMCU,
		Hurd,

		// region: Sony platforms
		PS3, // LLVM: Lv2
		PS4,
		PS5,
		// endregion: Sony platforms

		// region: GPU
		NVCL,   // NVIDIA OpenCL
		AMDPAL, // AMD PAL Runtime
		AMDHSA, // AMD HSA Runtime
		Mesa3D,
		ShaderModel, // DirectX ShaderModel
		OpenCL,
		// endregion

		// Zig targets
		// ananas,
		// plan9,
		// glsl450,
		// vulkan,
		// minix,
		// contiki,
		Unknown,
		// Nto
	}

	#[cfg(target_os = "")]
	fn target_os() {}

	impl Name {
		#[allow(non_upper_case_globals)]
		pub const Darwin: Self = Self::MacOS;

		#[inline]
		pub const fn parse(name_str: &str) -> Self {
			match name_str.as_bytes() {
				b"none" => Self::Freestanding,
				// Apple platforms
				b"ios" => Self::IOS,
				b"tvos" => Self::TvOS,
				b"watchos" => Self::WatchOS,
				b"darwin" | b"macos" => Self::MacOS,
				b"visionos" => Self::VisionOS,
				b"driverkit" => Self::DriverKit,
				// Google platforms
				b"android" | b"androideabi" => Self::Android,
				// b"androideabi" => Self::AndroidEABI,
				b"fuchsia" => Self::Fuchsia,
				// BSD platforms
				b"freebsd" => Self::FreeBSD,
				b"netbsd" => Self::NetBSD,
				b"openbsd" => Self::OpenBSD,
				b"dragonfly" => Self::Dragonfly,
				// Other platforms
				b"linux" => Self::Linux,
				b"windows" => Self::Windows,
				b"solaris" => Self::Solaris,
				b"haiku" => Self::Haiku,
				b"aix" => Self::AIX,
				b"hermit" => Self::Hermit,
				b"uefi" => Self::UEFI,
				b"redox" => Self::Redox,
				b"wasi" => Self::WASI,
				b"emscripten" => Self::Emscripten,
				b"cuda" => Self::CUDA,
				b"horizon" => Self::Horizon,
				_ => Self::Unknown,
			}
		}

		#[inline]
		pub const fn is_windows(&self) -> bool { matches!(self, Self::Windows) }

		#[inline]
		pub const fn is_unix(&self) -> bool { self.is_bsd() || self.is_linux() || self.is_darwin() }

		#[inline]
		pub const fn is_macos(&self) -> bool { matches!(self, Self::MacOS) }

		#[inline]
		pub const fn is_linux(&self) -> bool { matches!(self, Self::Linux | Self::Android) }

		#[inline]
		pub const fn is_darwin(&self) -> bool {
			matches!(
				self,
				Self::MacOS | Self::IOS | Self::TvOS | Self::WatchOS | Self::VisionOS | Self::DriverKit
			)
		}

		#[inline]
		pub const fn is_bsd(&self) -> bool {
			matches!(self, Self::FreeBSD | Self::NetBSD | Self::OpenBSD | Self::Dragonfly)
		}
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub enum Family {
		Unix,
		Windows,
		Wasm,
	}

	impl Family {
		#[inline]
		pub const fn parse(target_family_str: &str) -> Self {
			match target_family_str.as_bytes() {
				b"unix" => Self::Unix,
				b"windows" => Self::Windows,
				b"wasm" => Self::Wasm,
				_ => panic!("Unknown target family"),
			}
		}
	}
}

pub mod windows {
	use core::{
		fmt::Display,
		ops::{Bound, Range, RangeBounds},
	};

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct VersionRange {
		pub min: Version,
		pub max: Version,
	}

	impl VersionRange {
		#[inline]
		pub const fn includes_version(&self, version: Version) -> bool {
			// (self.min..self.max).contains(&version); // needs const impl of RangeBounds
			(version as u32) >= (self.min as u32) && (version as u32) <= (self.max as u32)
		}

		/// Checks if system is guaranteed to be at least `version` or older than `version`.
		/// Returns `null` if a runtime check is required.
		#[inline]
		pub const fn is_at_least(&self, version: Version) -> Option<bool> {
			if (self.min as u32) >= (version as u32) {
				return Some(true);
			};

			if (self.max as u32) < (version as u32) {
				return Some(false);
			};

			None
		}
	}

	impl RangeBounds<Version> for VersionRange {
		fn start_bound(&self) -> Bound<&Version> { Bound::Included(&self.min) }

		fn end_bound(&self) -> Bound<&Version> { Bound::Excluded(&self.max) }
	}

	impl From<Range<Version>> for VersionRange {
		fn from(range: Range<Version>) -> Self {
			Self {
				min: range.start,
				max: range.end,
			}
		}
	}

	impl From<VersionRange> for Range<Version> {
		fn from(range: VersionRange) -> Self {
			Self {
				start: range.min,
				end: range.max,
			}
		}
	}

	/// see:
	/// - https://learn.microsoft.com/en-us/cpp/porting/modifying-winver-and-win32-winnt?view=msvc-170
	/// - https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/ns-wdm-_osversioninfoexw
	#[repr(u32)]
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub enum Version {
		Nt4 = 0x04000000,
		Win2k = 0x05000000,
		Xp = 0x05010000,
		Ws2003 = 0x05020000,
		Vista = 0x06000000,
		Win7 = 0x06010000,
		Win8 = 0x06020000,
		Win8_1 = 0x06030000,
		Win10 = 0x0A000000, //aka win10_th1
		Win10Th2 = 0x0A000001,
		Win10Rs1 = 0x0A000002,
		Win10Rs2 = 0x0A000003,
		Win10Rs3 = 0x0A000004,
		Win10Rs4 = 0x0A000005,
		Win10Rs5 = 0x0A000006,
		Win10_19H1 = 0x0A000007,
		Win10Vb = 0x0A000008, //aka win10_19h2
		Win10Mn = 0x0A000009, //aka win10_20h1
		Win10Fe = 0x0A00000A, //aka win10_20h2
		Win10_21H1 = 0x0A00000B,
		Win10_21H2 = 0x0A00000C,
		Win10_22H2 = 0x0A00000D,
		Win11_21H2 = 0x0A00000E,
		Win11_22H2 = 0x0A00000F,
		Win11_23H2 = 0x0A000010,
	}

	impl Version {
		pub const OSVERSION_MASK: u32 = 0xFFFF0000;
		pub const SPVERSION_MASK: u32 = 0x0000FF00;
		pub const SUBVERSION_MASK: u32 = 0x000000FF;

		pub const LATEST: Version = Version::Win11_22H2;

		pub const LATEST_WIN10_BUILD: u32 = Self::KNOWN_WIN10_BUILD_NUMBERS[Self::KNOWN_WIN10_BUILD_NUMBERS.len() - 1];

		pub const LATEST_WIN11_BUILD: u32 = Self::KNOWN_WIN11_BUILD_NUMBERS[Self::KNOWN_WIN11_BUILD_NUMBERS.len() - 1];

		/// Compared against build numbers reported by the runtime to distinguish win10 versions,
		/// where 0x0A000000 + index corresponds to the WindowsVersion u32 value.
		pub const KNOWN_WIN10_BUILD_NUMBERS: &'static [u32] = &[
			10240, //win10 aka win10_th1
			10586, //win10_th2
			14393, //win10_rs1
			15063, //win10_rs2
			16299, //win10_rs3
			17134, //win10_rs4
			17763, //win10_rs5
			18362, //win10_19h1
			18363, //win10_vb aka win10_19h2
			19041, //win10_mn aka win10_20h1
			19042, //win10_fe aka win10_20h2
			19043, //win10_21h1
			19044, //win10_21h2
			19045, //win10_22h2
		];

		pub const KNOWN_WIN11_BUILD_NUMBERS: &'static [u32] = &[
			22000, //win11_21h2
			22621, //win11_22h2
			22631, //win11_23h2
		];
	}

	impl Version {
		#[inline]
		pub const fn is_win8(&self) -> bool {
			(*self as u32) >= (Self::Win8 as u32) && (*self as u32) <= (Self::Win8_1 as u32)
		}

		#[inline]
		pub const fn is_win10(&self) -> bool {
			(*self as u32) >= (Self::Win10 as u32) && (*self as u32) <= (Self::Win10_22H2 as u32)
		}

		#[inline]
		pub const fn is_win11(&self) -> bool {
			(*self as u32) >= (Self::Win11_21H2 as u32) && (*self as u32) <= (Self::Win11_23H2 as u32)
		}
	}

	impl From<u32> for Version {
		fn from(value: u32) -> Self { unsafe { core::mem::transmute(value) } }
	}

	impl From<Version> for u32 {
		fn from(version: Version) -> Self { version as u32 }
	}

	impl Display for Version {
		fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
			match self {
				Self::Nt4 => write!(f, "Windows NT 4.0 (4.0)"),
				Self::Win2k => write!(f, "Windows 2000 (5.0)"),
				Self::Xp => write!(f, "Windows XP (5.1)"),
				Self::Ws2003 => write!(f, "Windows Server 2003 (5.2)"),
				Self::Vista => write!(f, "Windows Vista (6.0)"),
				Self::Win7 => write!(f, "Windows 7 (6.1)"),
				Self::Win8 => write!(f, "Windows 8 (6.2)"),
				Self::Win8_1 => write!(f, "Windows 8.1 (6.3)"),
				Self::Win10 => write!(f, "Windows 10 (10.0.10240)"),
				Self::Win10Th2 => write!(f, "Windows 10 TH2 (10.0.10586)"),
				Self::Win10Rs1 => write!(f, "Windows 10 RS1 (10.0.14393)"),
				Self::Win10Rs2 => write!(f, "Windows 10 RS2 (10.0.15063)"),
				Self::Win10Rs3 => write!(f, "Windows 10 RS3 (10.0.16299)"),
				Self::Win10Rs4 => write!(f, "Windows 10 RS4 (10.0.17134)"),
				Self::Win10Rs5 => write!(f, "Windows 10 RS5 (10.0.17763)"),
				Self::Win10_19H1 => write!(f, "Windows 10 19H1 (10.0.18362)"),
				Self::Win10Vb => write!(f, "Windows 10 VB (10.0.18363)"),
				Self::Win10Mn => write!(f, "Windows 10 MN (10.0.19041)"),
				Self::Win10Fe => write!(f, "Windows 10 FE (10.0.19042)"),
				Self::Win10_21H1 => write!(f, "Windows 10 21H1 (10.0.19043)"),
				Self::Win10_21H2 => write!(f, "Windows 10 21H2 (10.0.19044)"),
				Self::Win10_22H2 => write!(f, "Windows 10 22H2 (10.0.19045)"),
				Self::Win11_21H2 => write!(f, "Windows 11 21H2 (10.0.22000)"),
				Self::Win11_22H2 => write!(f, "Windows 11 22H2 (10.0.22621)"),
				Self::Win11_23H2 => write!(f, "Windows 11 23H2 (10.0.22631)"),
			}
		}
	}
}

pub mod linux {
	use core::ops::RangeBounds;

	use super::{SemVer, SemVerRange};

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct VersionRange {
		pub range: SemVerRange,
		pub glibc: SemVer,
	}

	impl VersionRange {
		#[inline]
		pub const fn new(range: SemVerRange, glibc: SemVer) -> Self { Self { range, glibc } }

		#[inline]
		pub fn includes_version(&self, ver: SemVer) -> bool { self.range.contains(&ver) }

		/// Checks if system is guaranteed to be at least `version` or older than `version`.
		/// Returns `null` if a runtime check is required.
		#[inline]
		pub fn is_at_least(&self, ver: SemVer) -> Option<bool> { self.range.is_at_least(ver) }
	}
}

pub mod android {
	use core::{
		fmt::{self, Display},
		ops::RangeBounds,
		str::FromStr,
	};

	use super::{SemVer, SemVerRange, linux};

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct VersionRange {
		pub kernel: linux::VersionRange,
		pub range: SemVerRange,
		pub api_level: ApiLevel,
	}

	impl VersionRange {
		/// Checks if system is guaranteed to be at least `version` or older than `version`.
		/// Returns `null` if a runtime check is required.
		#[inline]
		pub fn is_at_least(&self, ver: SemVer) -> Option<bool> { self.range.is_at_least(ver) }

		/// Checks if system is guaranteed to be at least `version` or older than `version`.
		/// Returns `null` if a runtime check is required.
		#[inline]
		pub fn is_at_least_kernel(&self, ver: SemVer) -> Option<bool> { self.kernel.is_at_least(ver) }

		#[inline]
		pub const fn is_at_least_api_level(&self, api_level: ApiLevel) -> bool { self.api_level.0 >= api_level.0 }

		#[inline]
		pub fn includes_version(&self, ver: SemVer) -> bool { self.range.contains(&ver) }

		#[inline]
		pub fn includes_kernel_version(&self, ver: SemVer) -> bool { self.kernel.includes_version(ver) }
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
	pub enum CodeName {
		JellyBean,
		KitKat,
		Lollipop,
		Marshmallow,
		Nougat,
		Oreo,
		Pie,
		QuinceTart,
		RedVelvetCake,
		Snowcone,
		Tiramisu,
		UpsideDownCake,
		VanillaIceCream,
	}

	impl CodeName {
		pub const fn as_str(&self) -> &'static str {
			match self {
				CodeName::JellyBean => "Jelly Bean",
				CodeName::KitKat => "KitKat",
				CodeName::Lollipop => "Lollipop",
				CodeName::Marshmallow => "Marshmallow",
				CodeName::Nougat => "Nougat",
				CodeName::Oreo => "Oreo",
				CodeName::Pie => "Pie",
				CodeName::QuinceTart => "Quince Tart",
				CodeName::RedVelvetCake => "Red Velvet Cake",
				CodeName::Snowcone => "Snowcone",
				CodeName::Tiramisu => "Tiramisu",
				CodeName::UpsideDownCake => "Upside Down Cake",
				CodeName::VanillaIceCream => "Vanilla Ice Cream",
			}
		}
	}

	impl Display for CodeName {
		fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { write!(f, "{}", self.as_str()) }
	}

	#[repr(transparent)]
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	#[cfg_attr(feature = "serde", derive(serde::Serialize))]
	#[cfg_attr(feature = "serde", serde(transparent))]
	/// see: https://apilevels.com/
	pub struct ApiLevel(u32);

	pub type SDK = ApiLevel;

	impl ApiLevel {
		pub const FUTURE: ApiLevel = ApiLevel(10000);
		pub const LATEST: ApiLevel = Self::VANILLA_ICE_CREAM;

		pub const JELLY_BEAN: ApiLevel = ApiLevel(16);
		pub const JELLY_BEAN_MR1: ApiLevel = ApiLevel(17);
		pub const JELLY_BEAN_MR2: ApiLevel = ApiLevel(18);

		pub const KITKAT: ApiLevel = ApiLevel(19);
		pub const KITKAT_WATCH: ApiLevel = ApiLevel(20);

		pub const LOLLIPOP: ApiLevel = ApiLevel(21);
		pub const LOLLIPOP_MR1: ApiLevel = ApiLevel(22);

		pub const MARSHMALLOW: ApiLevel = ApiLevel(23);
		/// Same as `MARSHMALLOW`
		pub const M: ApiLevel = Self::MARSHMALLOW;

		pub const NOUGAT: ApiLevel = ApiLevel(24);
		/// Same as `NOUGAT`
		pub const N: ApiLevel = Self::NOUGAT;
		pub const NOUGAT_MR1: ApiLevel = ApiLevel(25);
		/// Same as `NOUGAT_MR1`
		pub const N_MR1: ApiLevel = Self::NOUGAT_MR1;

		pub const OREO: ApiLevel = ApiLevel(26);
		/// Same as `OREO`
		pub const O: ApiLevel = Self::OREO;
		pub const OREO_MR1: ApiLevel = ApiLevel(27);
		/// Same as `OREO_MR1`
		pub const O_MR1: ApiLevel = Self::OREO_MR1;

		pub const PIE: ApiLevel = ApiLevel(28);
		/// Same as `PIE`
		pub const P: ApiLevel = Self::PIE;

		pub const QUINCE_TART: ApiLevel = ApiLevel(29);
		/// Same as `QUINCE_TART`
		pub const Q: ApiLevel = Self::QUINCE_TART;

		pub const RED_VELVET_CAKE: ApiLevel = ApiLevel(30);
		/// Same as `RED_VELVET_CAKE`
		pub const R: ApiLevel = Self::RED_VELVET_CAKE;

		pub const SNOWCONE: ApiLevel = ApiLevel(31);
		/// Same as `SNOWCONE`
		pub const S: ApiLevel = Self::SNOWCONE;
		pub const SNOWCONE_V2: ApiLevel = ApiLevel(32);
		pub const S_V2: ApiLevel = Self::SNOWCONE_V2;

		pub const TIRAMISU: ApiLevel = ApiLevel(33);
		/// Same as `TIRAMISU`
		pub const T: ApiLevel = Self::TIRAMISU;

		pub const UPSIDE_DOWN_CAKE: ApiLevel = ApiLevel(34);
		/// Same as `UPSIDE_DOWN_CAKE`
		pub const U: ApiLevel = Self::UPSIDE_DOWN_CAKE;

		pub const VANILLA_ICE_CREAM: ApiLevel = ApiLevel(35);
		/// Same as `VANILLA_ICE_CREAM`
		pub const V: ApiLevel = Self::VANILLA_ICE_CREAM;
	}

	impl ApiLevel {
		pub const fn value(&self) -> u32 { self.0 }

		pub const fn code_name(&self) -> CodeName {
			match *self {
				Self::JELLY_BEAN | Self::JELLY_BEAN_MR2 => CodeName::JellyBean,
				Self::KITKAT | Self::KITKAT_WATCH => CodeName::KitKat,
				Self::LOLLIPOP | Self::LOLLIPOP_MR1 => CodeName::Lollipop,
				Self::MARSHMALLOW => CodeName::Marshmallow,
				Self::NOUGAT | Self::NOUGAT_MR1 => CodeName::Nougat,
				Self::OREO | Self::OREO_MR1 => CodeName::Oreo,
				Self::PIE => CodeName::Pie,
				Self::QUINCE_TART => CodeName::QuinceTart,
				Self::RED_VELVET_CAKE => CodeName::RedVelvetCake,
				Self::SNOWCONE | Self::SNOWCONE_V2 => CodeName::Snowcone,
				Self::TIRAMISU => CodeName::Tiramisu,
				Self::UPSIDE_DOWN_CAKE => CodeName::UpsideDownCake,
				Self::VANILLA_ICE_CREAM => CodeName::VanillaIceCream,
				_ => unreachable!(),
			}
		}
	}

	impl From<ApiLevel> for u32 {
		fn from(api_level: ApiLevel) -> Self { api_level.0 }
	}

	impl From<u32> for ApiLevel {
		fn from(api_level: u32) -> Self { ApiLevel(api_level) }
	}

	#[cfg(feature = "serde")]
	mod serde_impl {
		use core::fmt;

		use super::*;

		use serde::{Deserialize, Deserializer};

		impl<'de> Deserialize<'de> for ApiLevel {
			fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
			where
				D: Deserializer<'de>,
			{
				struct ApiLevelVisitor;

				impl<'de> serde::de::Visitor<'de> for ApiLevelVisitor {
					type Value = ApiLevel;

					#[inline]
					fn expecting(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
						fmt.write_str("integer or string")
					}

					#[inline]
					fn visit_u32<E>(self, lvl: u32) -> Result<Self::Value, E>
					where
						E: serde::de::Error,
					{
						Ok(ApiLevel(lvl))
					}

					#[inline]
					fn visit_u64<E>(self, lvl: u64) -> Result<Self::Value, E>
					where
						E: serde::de::Error,
					{
						u32::try_from(lvl).map(ApiLevel).map_err(E::custom)
					}

					#[inline]
					fn visit_str<E>(self, lvl: &str) -> Result<Self::Value, E>
					where
						E: serde::de::Error,
					{
						lvl.parse().map(ApiLevel).map_err(E::custom)
					}
				}

				deserializer.deserialize_any(ApiLevelVisitor)
			}
		}
	}

	#[repr(transparent)]
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
	#[cfg_attr(feature = "serde", serde(transparent))]
	pub struct NDK(u32);

	impl NDK {
		pub const R21: NDK = NDK(21);
		pub const R22: NDK = NDK(22);
		pub const R23: NDK = NDK(23);
		pub const R24: NDK = NDK(24);
		pub const R25: NDK = NDK(25);
		pub const R26: NDK = NDK(26);
		pub const R27: NDK = NDK(27);

		pub const LATEST: NDK = NDK::R27;
	}

	impl NDK {
		#[inline]
		pub const fn latest_lts() -> NDK {
			match Self::LATEST.version() % 2 == 0 {
				true => Self::LATEST,
				false => Self(Self::LATEST.version() - 1),
			}
		}

		#[inline]
		pub const fn version(&self) -> u32 { self.0 }

		#[inline]
		pub const fn is_lts(&self) -> bool { !matches!(self.version() % 2, 0) }

		#[doc(alias = "min_sdk_version")]
		#[inline]
		pub const fn min_api_level(&self) -> ApiLevel {
			const R24: u32 = NDK::R24.version();
			const R26: u32 = NDK::R26.version();

			match self.version() {
				..R24 => ApiLevel::JELLY_BEAN,
				R24..R26 => ApiLevel::KITKAT,
				R26.. => ApiLevel::LOLLIPOP,
			}
		}
	}

	impl FromStr for NDK {
		type Err = core::num::ParseIntError;

		fn from_str(s: &str) -> Result<Self, Self::Err> { s.parse().map(NDK) }
	}
}

pub mod ios {}

pub mod r#const {}

#[cfg(feature = "build")]
pub mod cargo_build {
	use super::*;

	use std::env;

	/// * `min_windows_build_version`: the [minimum build version](https://gaijin.at/en/infos/windows-version-numbers) of Windows.
	/// * `min_libc_version`: the version of libc in use.
	/// * `min_kernel_version`: the version of the kernel in use.
	/// * `min_macos_version`: The minium version of macOS in use.
	/// * `min_ios_version`: The minium version of ios in use.
	/// * `min_watchos_version`: The minium version of watchOS in use.
	/// * `min_tvos_version`: The minium version of tvOS in use.
	/// * `min_api_version`: The minium version of android api level in use. rust supports android api level 14 and above. NDK (r21 LTS and 22) only supports android api level 16 and above. NDK (r24) only supports android api level 19 and above.

	#[cfg(not(windows))]
	use unsupported as imp;
	#[cfg(windows)]
	use windows as imp;

	pub fn setup() {
		let os_version = imp::get_version().unwrap_or_default();

		let target = format!(
			"{arch}{vendor}{os}{os_version}{env}",
			arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap(),
			vendor = env::var("CARGO_CFG_TARGET_VENDOR")
				.map(|vendor| format!("-{}", vendor))
				.unwrap_or_default(),
			os = env::var("CARGO_CFG_TARGET_OS").map(|os| format!("-{}", os)).unwrap_or_default(),
			env = env::var("CARGO_CFG_TARGET_ENV")
				.map(|env| format!("-{}", env))
				.unwrap_or_default(),
		);

		unsafe { env::set_var("_TARGET", &target) };
		println!("cargo:rustc-env=_TARGET={target}");
		println!("cargo:rustc-env=RUSTC_TARGET={}", env::var("TARGET").unwrap());

		for builtin_cfg in [
			"CARGO_CFG_UNIX",
			"CARGO_CFG_WINDOWS",
			"CARGO_CFG_TARGET_FAMILY",
			"CARGO_CFG_TARGET_OS",
			"CARGO_CFG_TARGET_ARCH",
			"CARGO_CFG_TARGET_VENDOR",
			"CARGO_CFG_TARGET_ENV",
			"CARGO_CFG_TARGET_POINTER_WIDTH",
			"CARGO_CFG_TARGET_ENDIAN",
			"CARGO_CFG_TARGET_FEATURE",
		] {
			match env::var(builtin_cfg) {
				Ok(cfg) => println!("cargo:rustc-env={builtin_cfg}={cfg}"),
				Err(_) => eprintln!("cargo:warning={builtin_cfg} is not set"),
			}
		}

		println!("cargo:rustc-env=CARGO_CFG_TARGET_OS_VERSION={os_version}");

		// https://source.android.com/docs/setup/build/rust/building-rust-modules/android-rust-modules
		// android_dylib
		// __ANDROID_VNDK__: android_vndk
		// __ANDROID_API__  (legacy) doesn't have rust equivalent. Maybe create android_api cfg?
		// __ANDROID_MIN_SDK_VERSION__ doesn't have rust equivalent. Maybe create android_min_sdk_version cfg?
		for (key, value) in [("target_os_version", os_version.as_str())] {
			println!(r#"cargo:rustc-cfg={key}="{value}""#);
		}
	}

	#[cfg(windows)]
	mod windows {
		#![allow(non_snake_case)]
		#![allow(non_camel_case_types)]
		#![allow(clippy::upper_case_acronyms)]

		type WCHAR = u16;
		type DWORD = core::ffi::c_long;
		type NTSTATUS = DWORD;

		#[repr(C)]
		#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct OSVERSIONINFOW {
			pub dwOSVersionInfoSize: DWORD,
			pub dwMajorVersion: DWORD,
			pub dwMinorVersion: DWORD,
			pub dwBuildNumber: DWORD,
			pub dwPlatformId: DWORD,
			pub szCSDVersion: [WCHAR; 128],
		}

		impl Default for OSVERSIONINFOW {
			fn default() -> Self {
				Self {
					dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as DWORD,
					dwMajorVersion: 0,
					dwMinorVersion: 0,
					dwBuildNumber: 0,
					dwPlatformId: 0,
					szCSDVersion: [0; 128],
				}
			}
		}

		pub type RTL_OSVERSIONINFOW = OSVERSIONINFOW;

		pub const STATUS_SUCCESS: NTSTATUS = 0;

		#[link(name = "ntdll")]
		unsafe extern "system" {
			pub unsafe fn RtlGetVersion(lpVersionInformation: *mut RTL_OSVERSIONINFOW) -> NTSTATUS;
		}

		pub fn get_version() -> Result<String, std::io::Error> {
			let mut version = OSVERSIONINFOW::default();
			match unsafe { RtlGetVersion(&mut version) } {
				STATUS_SUCCESS => Ok(format!(
					"{major}.{minor}.{build}",
					major = version.dwMajorVersion,
					minor = version.dwMinorVersion,
					build = version.dwBuildNumber
				)),
				err => Err(std::io::Error::from_raw_os_error(err)),
			}
		}
	}

	#[cfg(not(windows))]
	mod unsupported {
		pub fn get_version() -> Result<String, std::io::Error> {
			Err(std::io::Error::new(
				std::io::ErrorKind::Unsupported,
				"Unsupported platform",
			))
			// Ok("0.0.0".to_string())
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[test]
	fn test() {
		let min = str::parse::<SemVer>("1.2.3").unwrap();
		let max = str::parse("2.3.4").unwrap();
		let versions = min..max;

		let ver = VersionRange::Semver(versions.clone().into());

		assert!(versions.contains(&str::parse("1.3.3").unwrap()));
	}
}
