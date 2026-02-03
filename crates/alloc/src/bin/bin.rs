// #![no_main]
#![allow(unused)]

use std::{ffi::CStr, fs::File, slice, time::Instant};

#[cfg(windows)]
fn stdout() -> File {
	use std::os::windows::{io::FromRawHandle, raw::HANDLE};

	pub const STD_OUTPUT_HANDLE: u32 = 4294967285;

	#[link(name = "kernel32")]
	unsafe extern "system" {
		pub safe fn GetStdHandle(nstdhandle: u32) -> HANDLE;
	}

	unsafe { File::from_raw_handle(GetStdHandle(STD_OUTPUT_HANDLE)) }
}

// #[no_mangle]
// pub fn main(argc: i32, argv: *const *const u8) -> u32 {
// 	let mut stdout = stdout();

// 	let args = unsafe { slice::from_raw_parts(argv, argc as usize) };
// 	for &arg in args {
// 		println!("{:?}", unsafe { CStr::from_ptr(arg.cast()) });
// 	}

// 	panic!("Hello, world!");
// 	// stdout.write_all(b"Hello, world!\n").unwrap();

// 	0
// }

fn main() {
	// std::hint::black_box({
	// 	let t = Instant::now();
	// 	// let v = vec![0u8; 1 << 34];
	// 	let v = vec![WrappedByte(0); 1 << 34];
	// 	println!("{:?}", t.elapsed());
	// });

	panic!("Hello, world!");
}

#[derive(Clone, Copy, PartialOrd, Ord, PartialEq, Eq, Debug)]
pub struct WrappedByte(u8);

#[cfg(feature = "false")]
mod os_entry {
	#[cfg(any(
		target_os = "linux",
		target_os = "android",
		target_os = "freebsd",
		target_os = "dragonfly",
		target_os = "netbsd",
		target_os = "openbsd",
		target_os = "solaris",
		target_os = "illumos",
		target_os = "emscripten",
		target_os = "haiku",
		target_os = "l4re",
		target_os = "fuchsia",
		target_os = "redox",
		target_os = "vxworks",
		target_os = "horizon",
		target_os = "aix",
		target_os = "nto",
		target_os = "hurd",
	))]
	#[no_mangle]
	pub extern "C" fn main(argc: isize, argv: *const *const u8) -> isize {}

	mod jni {
		#![allow(non_camel_case_types)]

		use saga_core::ffi::{c_int, c_void};

		type JavaVM = c_void;
		type JNIEnv = c_void;

		#[no_mangle]
		pub extern "system" fn JNI_OnLoad(vm: *mut JavaVM, _: *mut c_void) -> c_int {
			// let env = vm.get_env().expect("Cannot get reference to the JNIEnv");

			// catch_unwind(|| {
			// 	init_cache(&env);
			// 	JNI_VERSION_1_8
			// })
			// .unwrap_or(INVALID_JNI_VERSION)

			0
		}
	}

	mod android {
		use saga_core::ffi::c_void;

		type AndroidApp = c_void;

		#[no_mangle]
		pub extern "C" fn android_main(app: *mut AndroidApp) {
			// FIXME(mukilan): this android_main is only present to stop
			// the java side 'System.loadLibrary('simpleservo') call from
			// failing due to undefined reference to android_main introduced
			// by winit's android-activity crate. There is no way to disable
			// this currently.
		}
	}

	mod windows {
		#![allow(non_camel_case_types)]

		use saga_core::{
			ffi::c_int,
			fs::File,
			os::windows::{io::FromRawHandle as _, raw::HANDLE},
		};
		use std::io::Write as _;

		type c_wchar = u16;

		mod console {
			use super::*;
			use saga_core::ffi::c_char;

			#[no_mangle]
			pub extern "system-unwind" fn main(_argc: i32, _argv: *const *const c_char) -> i32 { 0 }

			#[no_mangle]
			pub extern "system-unwind" fn wmain(_argc: i32, _argv: *const *const c_wchar) -> i32 { 0 }
		}

		mod windows {
			#![allow(non_snake_case)]
			use super::*;

			type HINSTANCE = *mut u8;
			type PWSTR = *mut u16;
			type PSTR = *mut u8;

			#[no_mangle]
			pub extern "system-unwind" fn WinMain(
				hInstance: HINSTANCE,
				_: HINSTANCE,
				pCmdLine: PSTR,
				nCmdShow: c_int,
			) -> c_int {
				0
			}

			#[no_mangle]
			pub extern "system-unwind" fn wWinMain(
				hInstance: HINSTANCE,
				_: HINSTANCE,
				pCmdLine: PWSTR,
				nCmdShow: c_int,
			) -> c_int {
				0
			}
		}

		fn stdout() -> File {
			pub const STD_OUTPUT_HANDLE: u32 = 4294967285;

			#[link(name = "kernel32")]
			extern "system" {
				pub fn GetStdHandle(nstdhandle: u32) -> HANDLE;
			}

			unsafe { File::from_raw_handle(GetStdHandle(STD_OUTPUT_HANDLE)) }
		}
	}
}
