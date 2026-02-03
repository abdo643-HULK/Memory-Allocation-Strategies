#![allow(clippy::single_element_loop)]

// https://lib.rs/crates/target-lexicon

/// * `min_windows_build_version`: the [minimum build version](https://gaijin.at/en/infos/windows-version-numbers) of Windows.
/// * `min_libc_version`: the version of libc in use.
/// * `min_kernel_version`: the version of the kernel in use.
/// * `min_macos_version`: The minium version of macOS in use.
/// * `min_ios_version`: The minium version of ios in use.
/// * `min_watchos_version`: The minium version of watchOS in use.
/// * `min_tvos_version`: The minium version of tvOS in use.
/// * `min_api_version`: The minium version of android api level in use. rust supports android api level 14 and above. NDK (r21 LTS and 22) only supports android api level 16 and above. NDK (r24) only supports android api level 19 and above.
use std::{env, fmt::Write};

use cfg_aliases::cfg_aliases;

#[cfg(not(windows))]
use unsupported as imp;
#[cfg(windows)]
use windows as imp;

const BUILTIN_CFGS: [&str; 11] = [
	"CARGO_CFG_UNIX",
	"CARGO_CFG_WINDOWS",
	"CARGO_CFG_TARGET_FAMILY",
	"CARGO_CFG_TARGET_OS",
	"CARGO_CFG_TARGET_ARCH",
	"CARGO_CFG_TARGET_VENDOR",
	"CARGO_CFG_TARGET_ENV",
	"CARGO_CFG_TARGET_ABI",
	"CARGO_CFG_TARGET_POINTER_WIDTH",
	"CARGO_CFG_TARGET_ENDIAN",
	"CARGO_CFG_TARGET_FEATURE",
];

fn main() {
	cfg_aliases! {
		// Platforms
		platform_linux: { target_os = "linux" },
		platform_android: { target_os = "android" },
		platform_web: { target_arch = "wasm32" },

		platform_ios: { target_os = "ios" },
		platform_macos: { target_os = "macos" },
		platform_watchos: { target_os = "watchos" },
		platform_tvos: { target_os = "tvos" },
		platform_visionos: { target_os = "visionos" },
		platform_apple: { any(
			target_os = "macos",
			target_os = "ios",
			target_os = "watchos",
			target_os = "tvos",
			target_os = "visionos"
		) },

		// platform_ps4: { target_os = "orbis" },
		// platform_ps5: { target_os = "prospero" },
		// platform_playstation: { any(target_os = "orbis", target_os = "prospero") },

		// platform_nintendo: { any(target_os = "switch", target_os = "nx") },
		// platform_switch: { target_os = "horizon" },

		platform_unix: { any(platform_linux, platform_android, platform_apple) },

		// platform_xbox: { target_os = "xbox" },
		platform_windows: { any(target_os = "windows") },
	}

	println!("cargo:rerun-if-changed=build.rs");
	println!("cargo:rerun-if-env-changed=TARGET");
	for builtin_cfg in BUILTIN_CFGS {
		println!("cargo:rerun-if-env-changed={builtin_cfg}");
	}

	let os_version = imp::get_version().unwrap_or_default();

	std::fs::write(
		"vars.txt",
		env::vars().fold(String::new(), |mut output, (key, val)| {
			let _ = write!(output, "{key}: {val}");
			output
		}) + "\n\n\n"
			+ env::var("CARGO_CFG_TARGET_ENV")
				.map(|env| match env.is_empty() {
					true => "Empty CARGO_CFG_TARGET_ENV".to_string(),
					false => format!("-{env}"),
				})
				.unwrap_or("No CARGO_CFG_TARGET_ENV".to_string())
				.as_str(),
	)
	.unwrap();

	let rust_target = env::var("TARGET").unwrap();
	let target = format!(
		"{arch}{vendor}{os}{os_version}{env}",
		arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap(),
		vendor = env::var("CARGO_CFG_TARGET_VENDOR")
			.map(|vendor| format!("-{vendor}"))
			.unwrap_or_default(),
		os = env::var("CARGO_CFG_TARGET_OS").map(|os| format!("-{os}")).unwrap_or_default(),
		os_version = os_version,
		env = env::var("CARGO_CFG_TARGET_ENV")
			.map(|env| match env.trim().is_empty() {
				true => String::new(),
				false => format!("-{env}"),
			})
			.unwrap_or_default(),
	);

	println!("cargo:rustc-env=_TARGET={target}");
	println!("cargo:rustc-env=RUST_TARGET={rust_target}");

	for builtin_cfg in BUILTIN_CFGS {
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

	pub const STATUS_SUCCESS: NTSTATUS = 0;

	type WCHAR = u16;
	type DWORD = u32;
	type NTSTATUS = i32;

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

	pub type RTL_OSVERSIONINFOW = OSVERSIONINFOW;

	impl Default for OSVERSIONINFOW {
		#[inline]
		fn default() -> Self {
			Self {
				dwOSVersionInfoSize: std::mem::size_of::<Self>() as DWORD,
				dwMajorVersion: 0,
				dwMinorVersion: 0,
				dwBuildNumber: 0,
				dwPlatformId: 0,
				szCSDVersion: [0; 128],
			}
		}
	}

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
				// pack = info.wServicePackMajor as u32,
				build = version.dwBuildNumber
			)),
			err => Err(std::io::Error::from_raw_os_error(err)),
		}
	}
}

#[cfg(not(windows))]
mod unsupported {
	pub fn get_version() -> Result<String, std::io::Error> { Ok(String::new()) }
}
