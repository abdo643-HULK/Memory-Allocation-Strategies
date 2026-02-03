#![cfg_attr(
	not(test),
	deny(
		// clippy::all,
		// clippy::as_conversions,
		clippy::float_arithmetic,
		// clippy::arithmetic_side_effects,
		clippy::must_use_candidate,
		// clippy::missing_inline_in_public_items
	)
)]
#![forbid(unsafe_op_in_unsafe_fn)]
#![allow(
	redundant_semicolons,
	unused_macros,
	unused_macro_rules,
	clippy::doc_markdown,
	clippy::module_name_repetitions,
	clippy::must_use_candidate,
	clippy::option_if_let_else,
	clippy::redundant_else,
	clippy::manual_map,
	clippy::missing_safety_doc,
	clippy::missing_errors_doc
)]
#![cfg_attr(all(not(feature = "std"), not(test)), no_std)]

/// Always active to allow reusing the same code for platforms that don't support certain features
pub mod unsupported;

// #[cfg(target_vendor = "apple")]
pub mod apple;
// #[cfg(target_os = "linux")]
pub mod linux;
// #[cfg(unix)]
pub mod unix;
// #[cfg(windows)]
pub mod windows;

use saga_core::{
	ffi::{c_char, c_int, c_uint, c_ushort, c_void},
	fmt::Display,
	ptr::{self, NonNull},
};

#[cfg(windows)]
type ErrorCode = c_int;
#[cfg(not(windows))]
// type ErrorCode = c_uint;
type ErrorCode = c_int;

#[derive(Debug)]
pub struct Error {
	code: ErrorCode,
}

impl Error {
	pub fn last_os_error() -> Error {
		#[cfg(not(windows))]
		use unix::errno;
		#[cfg(windows)]
		use windows::errno;

		Error {
			#[allow(unused_unsafe)]
			code: unsafe { errno() },
		}
	}

	pub fn from_code(code: ErrorCode) -> Error { Error { code } }
}

pub trait WindowsErrorExt {
	fn from_win32(code: ErrorCode) -> Self;
}

impl WindowsErrorExt for Error {
	fn from_win32(code: ErrorCode) -> Self { Error { code } }
}

impl Display for Error {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { write!(f, "OS Error: {}", self.code) }
}

pub const IS_MIPS: bool = cfg!(target_arch = "mips") || cfg!(target_arch = "mips64");

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SemaphoreInitError;

// https://github.com/facebook/folly/blob/main/folly/docs/ThreadLocal.md
#[macro_export]
macro_rules! thread_local {
	// empty (base case for the recursion)
	() => {};

	(
		$(#[$attr:meta])*
		unsafe extern $abi:literal $vis:vis static $name:ident: $t:ty;
		$($rest:tt)*
	) => {
		#[saga_pal_macros::thread_local(extern $abi)]
		$(#[$attr])*
		$vis static $name: $t = unsafe { core::mem::zeroed() };
		$crate::thread_local!($($rest)*);
	};

	(
		$(#[$attr:meta])*
		safe extern $abi:literal $vis:vis static $name:ident: $t:ty;
		$($rest:tt)*
	) => {
		#[saga_pal_macros::thread_local(extern $abi)]
		$(#[$attr])*
		$vis static $name: $t = unsafe { core::mem::zeroed() };
		$crate::thread_local!($($rest)*);
	};

	// const initializer
	(
		$(#[$attr:meta])*
		$vis:vis static $name:ident: $t:ty = const $init:block;
		$($rest:tt)*
	) => (
		$crate::thread::local_impl::thread_local_inner!($(#[$attr])* $vis $name, $t, const $init);
		$crate::thread_local!($($rest)*);
	);
	(
		$(#[$attr:meta])*
		$vis:vis static $name:ident: $t:ty = const $init:block
	) => {
		$crate::thread::local_impl::thread_local_inner!($(#[$attr])* $vis $name, $t, const $init);
	};

	// initializer expression
	(
		$(#[$attr:meta])*
		$vis:vis static $name:ident: $t:ty = $init:expr;
		$($rest:tt)*
	) => (
		$crate::thread::local_impl::thread_local_inner!($(#[$attr])* $vis $name, $t, $init);
		$crate::thread_local!($($rest)*);
	);
	(
		$(#[$attr:meta])*
		$vis:vis static $name:ident: $t:ty = $init:expr
	) => {
		$crate::thread::local_impl::thread_local_inner!($(#[$attr])* $vis $name, $t, $init);
	};
}

pub mod thread {

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub enum Priority {
		Low,
		Normal,
		High,
		Realtime,
		Custom(u32),
	}
}

pub mod fs {
	pub struct File {}

	// https://github.com/dlang/phobos/blob/master/std/mmfile.d
	// https://github.com/ziglang/zig/blob/master/src/link/MappedFile.zig
	// https://github.com/v8/v8/blob/main/src/base/platform/platform-win32.cc#L1262
	pub struct MemoryMappedFile {}
}

pub struct ThreadLocal<T> {
	pub(crate) inner: NonNull<T>,
}

unsafe impl<T> Sync for ThreadLocal<T> {}
unsafe impl<T: Send> Send for ThreadLocal<T> {}

impl<T> ThreadLocal<T> {
	pub fn get(&self) -> &T {
		// SAFETY: The thread-local variable is guaranteed to be initialized
		unsafe { self.inner.as_ref() }
	}

	pub fn get_mut(&mut self) -> &mut T {
		// SAFETY: The thread-local variable is guaranteed to be initialized
		unsafe { self.inner.as_mut() }
	}
}

pub struct ExternThreadLocal<T> {
	pub(crate) inner: NonNull<T>,
}

pub mod sys {
	#![allow(non_camel_case_types)]
	#![allow(non_snake_case)]
	#![allow(clippy::upper_case_acronyms)]

	use saga_core::ffi::c_int;

	pub type intptr_t = isize;
	pub type uintptr_t = usize;
	pub type size_t = usize;

	pub type HRESULT = c_int;

	#[inline(always)]
	const fn non_platform_error(msg: &str) -> ! { panic!("{}", msg) }

	macro_rules! link_fn_impl {
		// (
		// 	$(#[$attr:meta])*
		// 	safe fn $(#[$fn_attr:meta])* $fn:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?;
		// 	$($rest:tt)*
		// ) => {
		// 	#[inline(always)]
		// 	pub extern "system" fn $fn($($arg_name: $arg),*) $(-> $ret)? {
		// 		$(#[$attr])*
		// 		unsafe extern "system" {
		// 			$(#[$fn_attr])*
		// 			safe fn $fn($($arg_name: $arg),*) $(-> $ret)?;
		// 		}

		// 		$fn($($arg_name),*)
		// 	}

		// 	$crate::sys::link_fn!($($rest)*);
		// };
		// (
		// 	$(#[$attr:meta])*
		// 	unsafe fn $(#[$fn_attr:meta])* $fn:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?;
		// 	$($rest:tt)*
		// ) => {
		// 	#[inline(always)]
		// 	pub extern "system" fn $fn($($arg_name: $arg),*) $(-> $ret)? {
		// 		$(#[$attr])*
		// 		unsafe extern "system" {
		// 			$(#[$fn_attr])*
		// 			unsafe fn $fn($($arg_name: $arg),*) $(-> $ret)?;
		// 		}

		// 		unsafe { $fn($($arg_name),*) }
		// 	}

		// 	$crate::sys::link_fn!($($rest)*);
		// }
		() => {};
		(
			$(#[$fn_attr:meta])*
			safe fn $fn:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?
		) => ($(#[$fn_attr])* pub safe fn $fn($($arg_name: $arg),*) $(-> $ret)?;);
		(
			$(#[$fn_attr:meta])*
			unsafe fn $fn:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?
		) => ($(#[$fn_attr])* pub unsafe fn $fn($($arg_name: $arg),*) $(-> $ret)?;);

		// (
		// 	$(#[$attr:meta])*
		// 	$safety:tt $fn_decl:ident $(#[$fn_attr:meta])* $($rest:tt)*
		// ) => {
		// 	$(#[$attr])*
		// 	unsafe extern "system" {
		// 		$crate::sys::link_fn_impl!($safety $($rest)*);
		// 		// $crate::sys::link_fn!($($rest)*);
		// 	}
		// };
	}

	macro_rules! fallback_fn {
		// (
		// 	// $(#[$attr:meta])*
		// 	safe fn $(#[$fn_attr:meta])* $fn:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?;
		// 	$($rest:tt)*
		// ) => {
		// 	#[inline(always)]
		// 	pub extern "system" fn $fn($(_$arg_name: $arg),*) $(-> $ret)? {
		// 		$crate::sys::non_platform_error(ERROR_MSG)
		// 	}

		// 	$crate::sys::fallback_fn!($($rest)*);
		// };
		// (
		// 	// $(#[$attr:meta])*
		// 	unsafe fn $(#[$fn_attr:meta])* $fn:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?;
		// 	$($rest:tt)*
		// ) => {
		// 	#[inline(always)]
		// 	$(#[$fn_attr])*
		// 	pub unsafe extern "system" fn $fn($(_$arg_name: $arg),*) $(-> $ret)? {
		// 		$crate::sys::non_platform_error(ERROR_MSG)
		// 	}

		// 	$crate::sys::fallback_fn!($($rest)*);
		// };
		() => {};
		(
			safe $fn:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?
		) => (pub extern "system" fn $fn($(_$arg_name: $arg),*) $(-> $ret)? {
				$crate::sys::non_platform_error(ERROR_MSG)
		});
		(
			unsafe $fn:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?
		) => (pub unsafe extern "system" fn $fn($(_$arg_name: $arg),*) $(-> $ret)? {
				$crate::sys::non_platform_error(ERROR_MSG)
		});
		(
			$(#[$attr:meta])*
			$safety:ident $fn_decl:ident $(#[$fn_attr:meta])* $fn_name:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?;
			$($rest:tt)*
		) => {
			$(#[$fn_attr])*
			#[inline(always)]
			$crate::sys::fallback_fn!($safety $fn_name($(_$arg_name: $arg),*) $(-> $ret)?);
			// $crate::sys::fallback_fn!($($rest)*);
		};
	}

	// macro_rules! link_impl {
	// 	() => {};

	// 	(@fallback $($rest:tt)*) => ($crate::sys::fallback_fn!($($rest)*););
	// 	(@implementation $($rest:tt)*) => ($crate::sys::link_fn_impl!($($rest)*););

	// 	(
	// 		$target:meta,
	// 		#[link($library:literal$(, kind = $kind:literal)?)],
	// 		$($rest:tt)*
	// 	) => {
	// 		#[cfg($target)]
	// 		#[link(name=$library$(, kind = $kind)?)]
	// 		unsafe extern "system" {}

	// 		#[cfg($target)]
	// 		$crate::sys::link_impl!(@implementation $($rest)*);

	// 		#[cfg(not($target))]
	// 		$crate::sys::link_impl!(@fallback $($rest)*);
	// 	};
	// 	(
	// 		$target:meta,
	// 		$($rest:tt)*
	// 	) => {
	// 		#[cfg($target)]
	// 		$crate::sys::link_impl!(@implementation $($rest)*);

	// 		#[cfg(not($target))]
	// 		$crate::sys::link_impl!(@fallback $($rest)*);
	// 	};
	// }

	macro_rules! link_impl {
		() => {};
		($target:meta, $abi:literal; $name:literal, kind = $kind:literal, modifiers = $modifiers:literal;
			$(
				$(#[$fn_attr:meta])*
				$($safety:item)? $fn_name:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?
			)*
		) => {
			#[cfg($target)]
			#[link(name=$name, kind = $kind, modifiers = $modifiers)]
			unsafe extern $abi {
				$(
					$(#[$fn_attr])* pub $($safety)? fn $fn_name($($arg_name: $arg),*) $(-> $ret)?;
				)*
			}
		};
		($target:meta, $abi:literal; $name:literal, kind = $kind:literal;
			$(
				$(#[$fn_attr:meta])*
				$($safety:ident)? $fn_name:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?
			)*
		) => {
			#[cfg($target)]
			#[link(name=$name, kind = $kind)]
			unsafe extern $abi  {
				$(
					$(#[$fn_attr])* pub $($safety)? fn $fn_name($($arg_name: $arg),*) $(-> $ret)?;
				)*
			}
		};
		($target:meta, $abi:literal; $name:literal;
			$(
				$(#[$fn_attr:meta])*
				$($safety:ident)? $fn_name:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?
			)*
		) => {
			#[cfg($target)]
			#[link(name=$name)]
			unsafe extern $abi {
				$(
					$(#[$fn_attr])* pub $($safety)? fn $fn_name($($arg_name: $arg),*) $(-> $ret)?;
				)*
			}
		};


		($target:meta, $abi:literal; $name:literal, kind = $kind:literal, modifiers = $modifiers:literal; $($rest:tt)*) => {
			#[cfg($target)]
			#[link(name=$name, kind = $kind, modifiers = $modifiers)]
			unsafe extern $abi {
				// $crate::sys::link_fn_impl!(@fn $($rest)*);
				$($rest)*
			}
		};
		($target:meta, $abi:literal; $name:literal, kind = $kind:literal; $($rest:tt)*) => {
			#[cfg($target)]
			#[link(name=$name, kind = $kind)]
			unsafe extern $abi {
				// $crate::sys::link_fn_impl!(@fn $($rest)*);
				$($rest)*
			}
		};
		($target:meta, $abi:literal; $name:literal; $($rest:tt)*) => {
			#[cfg($target)]
			#[link(name=$name)]
			unsafe extern $abi {
				// $crate::sys::link_fn_impl!(@fn $($rest)*);
				$($rest)*
			}
		};
	}

	macro_rules! link_fn_impl {
		() => {};
		(@fn $(
			$(#[$fn_attr:meta])*
			$($safety:ident)? $fn_name:ident($($arg_name:tt: $arg:ty),* $(,)?) $(-> $ret:ty)?
		)*) => {
			$(
				$(#[$fn_attr])* pub $safety fn $fn_name($($arg_name: $arg),*) $(-> $ret)?;
			)*
		};
		(
			$target:meta, $abi:literal;
			$(#[$fn_attr:meta])*
			safe $($rest:tt)*
		) => {
			#[cfg($target)]
			unsafe extern $abi {
				$(#[$fn_attr])*
				pub safe $($rest)*;
			}

			#[cfg(not($target))]
			pub extern $abi $($rest)* {
				$crate::sys::non_platform_error(ERROR_MSG)
			}
		};
		(
			$target:meta, $abi:literal;
			$(#[$fn_attr:meta])*
			unsafe $($rest:tt)*
		) => {
			#[cfg($target)]
			unsafe extern $abi {
				$(#[$fn_attr])*
				pub unsafe $($rest)*;
			}

			#[cfg(not($target))]
			pub unsafe extern $abi $($rest)* {
				$crate::sys::non_platform_error(ERROR_MSG)
			}
		};
		(
			$target:meta, $abi:literal;
			$(#[$fn_attr:meta])*
			$($rest:tt)*
		) => {
			#[cfg($target)]
			unsafe extern $abi {
				$(#[$fn_attr])*
				pub unsafe $($rest)*;
			}

			#[cfg(not($target))]
			pub unsafe extern $abi $($rest)* {
				$crate::sys::non_platform_error(ERROR_MSG)
			}
		};
	}

	pub(crate) use fallback_fn;
	// pub(crate) use fallback_safety_specifier;
	pub(crate) use link_fn_impl;
	pub(crate) use link_impl;

	pub mod windows {
		#![allow(non_camel_case_types, non_snake_case)]

		use super::*;

		use saga_core::ffi::{c_int, c_uint, c_void};

		pub type LPVOID = *mut c_void;
		pub type DWORD = u32;

		pub type BOOL = c_int;

		pub type ULONGLONG = u64;

		pub type VIRTUAL_ALLOCATION_TYPE = u32;
		pub type VIRTUAL_FREE_TYPE = u32;
		pub type PAGE_PROTECTION = u32;

		pub type WIN32_ERROR = u32;
		pub type PCSTR = *const u8;
		pub type LPSTR = *mut u8;
		pub type PCWSTR = *const u16;
		pub type LPWSTR = *mut u16;

		pub type HANDLE = *mut c_void;

		macro_rules! invalid_platform {
			() => {
				#[cfg(not(windows))]
				non_platform_error("Windows API called on non-windows platform")
			};
		}

		const ERROR_MSG: &str = "Windows API called on non-windows platform";

		macro_rules! link {
			() => {};
			($($rest:tt)*) => { $crate::sys::link_impl!(windows, "system"; $($rest)*); };
		}

		macro_rules! link_fn {
			() => {};
			($($rest:tt)*) =>  { $crate::sys::link_fn_impl!(windows, "system"; $($rest)*); };
		}

		pub const INVALID_HANDLE_VALUE: HANDLE = !0 as HANDLE;

		pub const STANDARD_RIGHTS_REQUIRED: c_uint = 0x000F0000;
		pub const SYNCHRONIZE: c_uint = 0x00100000;

		pub const SEMAPHORE_ALL_ACCESS: c_uint = STANDARD_RIGHTS_REQUIRED | SYNCHRONIZE | 0x3;

		pub const FALSE: BOOL = 0;
		pub const TRUE: BOOL = 1;

		pub const INFINITE: u32 = u32::MAX;
		// pub const MEM_PRESERVE_PLACEHOLDER: UNMAP_VIEW_OF_FILE_FLAGS = UNMAP_VIEW_OF_FILE_FLAGS(2u32);
		// pub const MEM_UNMAP_NONE: UNMAP_VIEW_OF_FILE_FLAGS = UNMAP_VIEW_OF_FILE_FLAGS(0u32);

		// pub const MEM_IMAGE: PAGE_TYPE = PAGE_TYPE(16777216u32);
		// pub const MEM_MAPPED: PAGE_TYPE = PAGE_TYPE(262144u32);
		// pub const MEM_PRIVATE: PAGE_TYPE = PAGE_TYPE(131072u32);

		pub const MEM_COMMIT: VIRTUAL_ALLOCATION_TYPE = 0x10_00;
		pub const MEM_RESERVE: VIRTUAL_ALLOCATION_TYPE = 0x20_00;
		pub const MEM_REPLACE_PLACEHOLDER: VIRTUAL_ALLOCATION_TYPE = 0x40_00;
		pub const MEM_FREE: VIRTUAL_ALLOCATION_TYPE = 0x1_00_00;
		pub const MEM_RESERVE_PLACEHOLDER: VIRTUAL_ALLOCATION_TYPE = 0x4_00_00;
		pub const MEM_RESET: VIRTUAL_ALLOCATION_TYPE = 0x8_00_00;

		pub const MEM_WRITE_WATCH: VIRTUAL_ALLOCATION_TYPE = 0x20_00_00;
		pub const MEM_PHYSICAL: VIRTUAL_ALLOCATION_TYPE = 0x40_00_00;
		pub const MEM_TOP_DOWN: VIRTUAL_ALLOCATION_TYPE = 0x10_00_00;

		pub const MEM_RESET_UNDO: VIRTUAL_ALLOCATION_TYPE = 0x1_00_00_00;
		pub const MEM_LARGE_PAGES: VIRTUAL_ALLOCATION_TYPE = 0x20_00_00_00;

		pub const MEM_COALESCE_PLACEHOLDERS: VIRTUAL_FREE_TYPE = 0x1;
		pub const MEM_PRESERVE_PLACEHOLDER: VIRTUAL_FREE_TYPE = 0x2;
		pub const MEM_DECOMMIT: VIRTUAL_FREE_TYPE = 0x4000;
		pub const MEM_RELEASE: VIRTUAL_FREE_TYPE = 0x8000;

		pub const PAGE_NOACCESS: PAGE_PROTECTION = 0x01;
		pub const PAGE_READONLY: PAGE_PROTECTION = 0x02;
		pub const PAGE_READWRITE: PAGE_PROTECTION = 0x04;
		pub const PAGE_WRITECOPY: PAGE_PROTECTION = 0x08;

		pub const PAGE_EXECUTE: PAGE_PROTECTION = 0x10;
		pub const PAGE_EXECUTE_READ: PAGE_PROTECTION = 0x20;
		pub const PAGE_EXECUTE_READWRITE: PAGE_PROTECTION = 0x40;
		pub const PAGE_EXECUTE_WRITECOPY: PAGE_PROTECTION = 0x80;

		pub const PAGE_GUARD: PAGE_PROTECTION = 0x100;
		pub const PAGE_NOCACHE: PAGE_PROTECTION = 0x200;
		pub const PAGE_WRITECOMBINE: PAGE_PROTECTION = 0x400;

		pub const PAGE_TARGETS_INVALID: PAGE_PROTECTION = 0x40_00_00_00;
		pub const PAGE_TARGETS_NO_UPDATE: PAGE_PROTECTION = 0x40_00_00_00;

		link!("OneCore", kind = "static";);

		link_fn!(unsafe fn GetLastError() -> WIN32_ERROR);

		pub mod sysinfo {
			use super::*;

			#[repr(C)]
			#[derive(Debug, Default, Clone, Copy)]
			pub struct MEMORYSTATUSEX {
				pub dwLength: u32,
				pub dwMemoryLoad: u32,
				pub ullTotalPhys: u64,
				pub ullAvailPhys: u64,
				pub ullTotalPageFile: u64,
				pub ullAvailPageFile: u64,
				pub ullTotalVirtual: u64,
				pub ullAvailVirtual: u64,
				pub ullAvailExtendedVirtual: u64,
			}

			#[repr(C)]
			#[derive(Clone, Copy)]
			pub struct SYSTEM_INFO {
				pub Anonymous: SYSTEM_INFO_0,
				pub dwPageSize: u32,
				pub lpMinimumApplicationAddress: *mut c_void,
				pub lpMaximumApplicationAddress: *mut c_void,
				pub dwActiveProcessorMask: usize,
				pub dwNumberOfProcessors: u32,
				pub dwProcessorType: u32,
				pub dwAllocationGranularity: u32,
				pub wProcessorLevel: u16,
				pub wProcessorRevision: u16,
			}

			impl Default for SYSTEM_INFO {
				fn default() -> Self { unsafe { core::mem::zeroed() } }
			}

			#[repr(C)]
			#[derive(Clone, Copy)]
			pub union SYSTEM_INFO_0 {
				pub dwOemId: u32,
				pub Anonymous: SYSTEM_INFO_0_0,
			}

			#[repr(C)]
			#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
			pub struct SYSTEM_INFO_0_0 {
				pub wProcessorArchitecture: PROCESSOR_ARCHITECTURE,
				pub wReserved: u16,
			}

			#[repr(transparent)]
			#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
			pub struct PROCESSOR_ARCHITECTURE(pub u16);

			link_fn!(fn GlobalMemoryStatusEx(lpBuffer: *mut MEMORYSTATUSEX) -> BOOL);
			link_fn!(fn GetPhysicallyInstalledSystemMemory(TotalMemoryInKilobytes: *mut u64) -> BOOL);
			link_fn!(fn GetSystemInfo(lpSystemInfo: *mut SYSTEM_INFO));
		}

		pub mod memory {
			// pub use ::windows::Win32::System::Memory::{VirtualAlloc, VirtualAlloc2, VirtualFree, VirtualFreeEx};
			pub use ::windows_sys::Win32::System::Memory::*;
		}

		pub mod handle {
			#![allow(non_camel_case_types, non_snake_case)]

			use super::*;

			pub type DUPLICATE_HANDLE_OPTIONS = u32;

			pub const DUPLICATE_CLOSE_SOURCE: DUPLICATE_HANDLE_OPTIONS = 0x1;
			pub const DUPLICATE_SAME_ACCESS: DUPLICATE_HANDLE_OPTIONS = 0x2;

			link_fn!(fn CloseHandle(hObject: HANDLE) -> BOOL);
			link_fn!(fn DuplicateHandle(
					hSourceProcessHandle: HANDLE,
					hSourceHandle: HANDLE,
					hTargetProcessHandle: HANDLE,
					phTargetHandle: *mut HANDLE,
					dwDesiredAccess: c_uint,
					bInheritHandle: BOOL,
					dwOptions: c_uint,
				) -> BOOL);
			link_fn!(fn GetHandleInformation(hObject: HANDLE, lpdwFlags: *mut DWORD) -> BOOL);
			link_fn!(fn SetHandleInformation(hObject: HANDLE, dwMask: DWORD, dwFlags: DWORD) -> BOOL);

			link_fn!(fn CompareObjectHandles(hFirstObjectHandle: HANDLE, hSecondObjectHandle: HANDLE) -> BOOL);
		}

		pub mod sync {
			#![allow(non_camel_case_types, non_snake_case)]

			use super::*;

			use saga_core::{ffi::c_void, ptr};

			pub const MAXIMUM_WAIT_OBJECTS: u32 = 64;

			pub const WAIT_OBJECT_0: c_uint = 0;
			pub const WAIT_TIMEOUT: u32 = 0x00000102;

			#[repr(C)]
			pub struct SECURITY_ATTRIBUTES {
				pub nLength: u32,
				pub lpSecurityDescriptor: *mut c_void,
				pub bInheritHandle: BOOL,
			}

			link_fn!(fn CreateEventA(
					lpeventattributes: *const SECURITY_ATTRIBUTES,
					bmanualreset: BOOL,
					binitialstate: BOOL,
					lpname: PCSTR,
				) -> HANDLE);
			link_fn!(fn CreateEventW(
					lpeventattributes: *const SECURITY_ATTRIBUTES,
					bmanualreset: BOOL,
					binitialstate: BOOL,
					lpname: PCWSTR,
				) -> HANDLE);
			link_fn!(fn ResetEvent(hevent: HANDLE) -> BOOL);
			link_fn!(fn SetEvent(hevent: HANDLE) -> BOOL);

			#[cfg(not(feature = "utf-16"))]
			pub use CreateEventA as CreateEvent;
			#[cfg(feature = "utf-16")]
			pub use CreateEventW as CreateEvent;

			// #[link_ordinal(237)]
			link_fn!(unsafe fn CreateSemaphoreW(
					lpSemaphoreAttributes: *mut c_void,
					lInitialCount: i32,
					lMaximumCount: i32,
					lpName: *const u16,
				) -> HANDLE);
			link_fn!(unsafe fn ReleaseSemaphore(hSemaphore: HANDLE, lReleaseCount: i32, lpPreviousCount: *mut i32) -> BOOL);
			link_fn!(unsafe fn WaitForSingleObject(hHandle: HANDLE, dwMilliseconds: c_uint) -> c_uint);
			link_fn!(unsafe fn WaitForSingleObjectEx(hHandle: HANDLE, dwMilliseconds: c_uint, bAlertable: BOOL) -> c_uint);
			link_fn!(unsafe fn WaitForMultipleObjects(nCount: DWORD, lpHandles: *const HANDLE, bWaitAll: BOOL, dwMilliseconds: DWORD) -> DWORD);
			link_fn!(unsafe fn WaitForMultipleObjectsEx(
					nCount: DWORD,
					lpHandles: *const HANDLE,
					bWaitAll: BOOL,
					dwMilliseconds: DWORD,
					bAlertable: BOOL,
				) -> DWORD);
			link_fn!(unsafe fn WaitOnAddress(
					address: *const c_void,
					compareaddress: *const c_void,
					addresssize: usize,
					dwmilliseconds: u32,
				) -> u32);
			link_fn!(unsafe fn WakeByAddressSingle(address: *const c_void));
			link_fn!(unsafe fn WakeByAddressAll(address: *const c_void));

			#[repr(C)]
			pub struct CRITICAL_SECTION {
				pub DebugInfo: *mut c_void,
				pub LockCount: i32,
				pub RecursionCount: i32,
				pub OwningThread: *mut c_void,
				pub LockSemaphore: *mut c_void,
				pub SpinCount: u32,
			}

			link_fn!(unsafe fn InitializeCriticalSection(CriticalSection: *mut CRITICAL_SECTION));
			link_fn!(unsafe fn DeleteCriticalSection(CriticalSection: *mut CRITICAL_SECTION));
			link_fn!(unsafe fn EnterCriticalSection(CriticalSection: *mut CRITICAL_SECTION));
			link_fn!(unsafe fn LeaveCriticalSection(CriticalSection: *mut CRITICAL_SECTION));

			pub const SRWLOCK_INIT: SRWLOCK = SRWLOCK { Ptr: ptr::null_mut() };

			#[repr(C)]
			#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
			pub struct SRWLOCK {
				pub Ptr: *mut c_void,
			}

			impl Default for SRWLOCK {
				fn default() -> Self { SRWLOCK_INIT }
			}

			link_fn!(unsafe fn InitializeSRWLock(SRWLock: *mut SRWLOCK));
			link_fn!(unsafe fn AcquireSRWLockExclusive(SRWLock: *mut SRWLOCK));
			link_fn!(unsafe fn TryAcquireSRWLockExclusive(SRWLock: *mut SRWLOCK) -> BOOL);
			link_fn!(unsafe fn AcquireSRWLockShared(SRWLock: *mut SRWLOCK));
			link_fn!(unsafe fn TryAcquireSRWLockShared(SRWLock: *mut SRWLOCK) -> BOOL);
			link_fn!(unsafe fn ReleaseSRWLockExclusive(SRWLock: *mut SRWLOCK));
			link_fn!(unsafe fn ReleaseSRWLockShared(SRWLock: *mut SRWLOCK));

			#[repr(C)]
			pub struct CONDITION_VARIABLE {
				pub Ptr: *mut c_void,
			}

			link_fn!(unsafe fn InitializeConditionVariable(ConditionVariable: *mut CONDITION_VARIABLE));
			link_fn!(unsafe fn SleepConditionVariableSRW(
					ConditionVariable: *mut CONDITION_VARIABLE,
					SRWLock: *mut SRWLOCK,
					Milliseconds: u32,
					Flags: u32,
				) -> BOOL);
			link_fn!(unsafe fn WakeConditionVariable(ConditionVariable: *mut CONDITION_VARIABLE));
			link_fn!(unsafe fn WakeAllConditionVariable(ConditionVariable: *mut CONDITION_VARIABLE));
		}

		pub mod process {
			use super::*;

			link!("OneCore", kind = "static";);

			link_fn!(unsafe fn GetCurrentProcess() -> HANDLE);
			link_fn!(safe fn GetCurrentProcessId() -> u32);
		}

		pub mod time {
			use super::*;

			#[repr(C)]
			#[derive(Debug, Clone, Copy, PartialEq, Eq)]
			pub struct FILETIME {
				pub dwLowDateTime: DWORD,
				pub dwHighDateTime: DWORD,
			}
		}

		pub mod io {
			use super::*;

			pub use windows_sys::Win32::System::IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0};
		}

		pub mod fs {
			use super::*;

			pub use windows_sys::Win32::{
				Foundation::{GENERIC_ALL, GENERIC_EXECUTE, GENERIC_READ, GENERIC_WRITE},
				Security::SECURITY_ATTRIBUTES,
				Storage::FileSystem::{
					ACCESS_ALL,
					FILE_ACCESS_RIGHTS,
					FILE_FLAG_OVERLAPPED,
					FILE_SHARE_READ,
					FILE_SHARE_WRITE,
					OPEN_EXISTING,
				},
			};

			link_fn!(unsafe fn CreateFileA(
					lpFileName: PCSTR,
					dwDesiredAccess: DWORD,
					dwShareMode: DWORD,
					lpSecurityAttributes: *mut SECURITY_ATTRIBUTES,
					dwCreationDisposition: DWORD,
					dwFlagsAndAttributes: DWORD,
					hTemplateFile: HANDLE,
				) -> HANDLE);

			link_fn!(unsafe fn CreateFileW(
					lpFileName: PCWSTR,
					dwDesiredAccess: DWORD,
					dwShareMode: DWORD,
					lpSecurityAttributes: *mut SECURITY_ATTRIBUTES,
					dwCreationDisposition: DWORD,
					dwFlagsAndAttributes: DWORD,
					hTemplateFile: HANDLE,
				) -> HANDLE);

			#[cfg(not(feature = "utf-16"))]
			pub use CreateFileA as CreateFile;
			#[cfg(feature = "utf-16")]
			pub use CreateFileW as CreateFile;
		}

		pub mod thread {
			use super::*;

			link_fn!(safe fn GetCurrentThread() -> HANDLE);
			link_fn!(safe fn GetCurrentThreadId() -> u32);

			link_fn!(safe fn TlsAlloc() -> DWORD);
			link_fn!(unsafe fn TlsFree(dwTlsIndex: DWORD) -> BOOL);
			link_fn!(safe fn TlsGetValue(dwTlsIndex: DWORD) -> LPVOID);
			link_fn!(safe fn TlsSetValue(dwTlsIndex: DWORD, lpTlsValue: LPVOID) -> BOOL);

			pub const TLS_OUT_OF_INDEXES: DWORD = DWORD::MAX;

			pub mod pool {
				use super::*;

				use saga_core::ptr;

				link_fn!(unsafe fn CreateThreadpool(
						// Must always be null
						reserved: *mut c_void,
					) -> *mut TP_POOL);
				link_fn!(unsafe fn CloseThreadpool(
						threadPool: *mut TP_POOL,
					) -> BOOL);

				link_fn!(unsafe fn SetThreadpoolThreadMaximum(ptpp: *mut TP_POOL, cthrdMost: DWORD));
				link_fn!(unsafe fn SetThreadpoolThreadMinimum(ptpp: *mut TP_POOL, cthrdMic: DWORD) -> BOOL);
				link_fn!(unsafe fn SetThreadpoolStackInformation(ptpp: *mut TP_POOL, pstackInfo: *const TP_POOL_STACK_INFORMATION));
				link_fn!(unsafe fn TrySubmitThreadpoolCallback(
						pfns: PTP_SIMPLE_CALLBACK,
						pv: *mut c_void, // optional
						pcbe: *const TP_CALLBACK_ENVIRON, // optional
					) -> BOOL);

				link_fn!(unsafe fn CreateThreadpoolWork(
						pfn: PTP_WORK_CALLBACK,
						pv: *mut c_void, // optional
						pcbe: *const TP_CALLBACK_ENVIRON, // optional
					) -> *mut TP_WORK);
				link_fn!(unsafe fn CloseThreadpoolWork(pwk: *mut TP_WORK));
				link_fn!(unsafe fn SubmitThreadpoolWork(pwk: *mut TP_WORK));
				link_fn!(unsafe fn WaitForThreadpoolWorkCallbacks(pw: *mut TP_WORK, fCancelPendingCallbacks: BOOL));

				link_fn!(unsafe fn CreateThreadpoolIo(
						fl: HANDLE,
						pfnio: PTP_WIN32_IO_CALLBACK,
						pv: *mut c_void, // optional
						pcbe: *const TP_CALLBACK_ENVIRON, // optional
					) -> *mut TP_IO);
				link_fn!(unsafe fn CloseThreadpoolIo(pio: *mut TP_IO));
				link_fn!(unsafe fn StartThreadpoolIo(pio: *mut TP_IO));
				link_fn!(unsafe fn CancelThreadpoolIo(pio: *mut TP_IO));
				link_fn!(unsafe fn WaitForThreadpoolIoCallbacks(pio: *mut TP_IO, fCancelPendingCallbacks: BOOL));

				link_fn!(unsafe fn CreateThreadpoolTimer(
						pfn: PTP_TIMER_CALLBACK,
						pv: *mut c_void, // optional
						pcbe: *const TP_CALLBACK_ENVIRON, // optional
					) -> *mut TP_TIMER);
				link_fn!(unsafe fn CloseThreadpoolTimer(pti: *mut TP_TIMER));
				link_fn!(unsafe fn SetThreadpoolTimer(
					pti: *mut TP_TIMER,
					// pftDueTime: *const time::FILETIME, // optional
					pftDueTime: *const c_void, // optional
					msPeriod: u32,
					msWindowLength: u32,
				));
				link_fn!(unsafe fn SetThreadpoolTimerEx(
						pti: *mut TP_TIMER,
						// pftDueTime: *const time::FILETIME, // optional
						pftDueTime: *const c_void, // optional
						msPeriod: u32,
						msWindowLength: u32, // optional
					) -> BOOL);
				link_fn!(unsafe fn IsThreadpoolTimerSet(pti: *mut TP_TIMER) -> BOOL);
				link_fn!(unsafe fn WaitForThreadpoolTimerCallbacks(pti: *mut TP_TIMER, fCancelPendingCallbacks: BOOL));

				link_fn!(unsafe fn CreateThreadpoolWait(
					pfn: PTP_WAIT_CALLBACK,
					pv: *mut c_void,                  // optional
					pcbe: *const TP_CALLBACK_ENVIRON, // optional
				) -> *mut TP_WAIT);
				link_fn!(unsafe fn CloseThreadpoolWait(pwa: *mut TP_WAIT));
				link_fn!(unsafe fn SetThreadpoolWait(pwa: *mut TP_WAIT, h: HANDLE, pftTimeout: *const time::FILETIME));
				link_fn!(unsafe fn SetThreadpoolWaitEx(
					pwa: *mut TP_WAIT,
					h: HANDLE,
					pftTimeout: *const time::FILETIME,
					Reserved: *mut c_void,
				) -> BOOL);
				link_fn!(unsafe fn WaitForThreadpoolWaitCallbacks(pwa: *mut TP_WAIT, fCancelPendingCallbacks: BOOL));

				link_fn!(unsafe fn CreateThreadpoolCleanupGroup() -> *mut TP_CLEANUP_GROUP);
				link_fn!(unsafe fn CloseThreadpoolCleanupGroup(ptpcg: *mut TP_CLEANUP_GROUP));
				link_fn!(unsafe fn CloseThreadpoolCleanupGroupMembers(
					ptpcg: *mut TP_CLEANUP_GROUP,
					fCancelPendingCallbacks: BOOL,
					pvCleanupContext: *mut c_void,
				));

				pub type TP_SIMPLE_CALLBACK =
					unsafe extern "system" fn(instance: *mut TP_CALLBACK_INSTANCE, context: *mut c_void);
				pub type PTP_SIMPLE_CALLBACK = Option<TP_SIMPLE_CALLBACK>;

				pub type TP_CLEANUP_GROUP_CANCEL_CALLBACK =
					unsafe extern "system" fn(objectcontext: *mut c_void, cleanupcontext: *mut c_void);
				pub type PTP_CLEANUP_GROUP_CANCEL_CALLBACK = Option<TP_CLEANUP_GROUP_CANCEL_CALLBACK>;

				pub type TP_WIN32_IO_CALLBACK = unsafe extern "system" fn(
					instance: *mut TP_CALLBACK_INSTANCE,
					context: *mut c_void,
					overlapped: *mut io::OVERLAPPED,
					ioresult: u32,
					numberofbytestransferred: usize,
					io: *mut TP_IO,
				);
				pub type PTP_WIN32_IO_CALLBACK = Option<TP_WIN32_IO_CALLBACK>;

				pub type TP_TIMER_CALLBACK =
					unsafe extern "system" fn(instance: PTP_CALLBACK_INSTANCE, context: *mut c_void, timer: PTP_TIMER);
				pub type PTP_TIMER_CALLBACK = Option<TP_TIMER_CALLBACK>;

				pub type TP_WAIT_CALLBACK = unsafe extern "system" fn(
					instance: PTP_CALLBACK_INSTANCE,
					context: *mut c_void,
					wait: PTP_WAIT,
					waitresult: u32,
				);
				pub type PTP_WAIT_CALLBACK = Option<TP_WAIT_CALLBACK>;

				pub type TP_WORK_CALLBACK =
					unsafe extern "system" fn(instance: PTP_CALLBACK_INSTANCE, context: *mut c_void, work: PTP_WORK);
				pub type PTP_WORK_CALLBACK = Option<TP_WORK_CALLBACK>;

				#[repr(C)]
				#[derive(Debug, Clone, Copy, PartialEq, Eq)]
				pub struct TP_POOL {
					_unused: [u8; 0],
					_marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
				}
				pub type PTP_POOL = *mut TP_POOL;

				#[repr(C)]
				#[derive(Debug, Clone, Copy, PartialEq, Eq)]
				pub struct TP_CLEANUP_GROUP {
					_unused: [u8; 0],
					_marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
				}
				pub type PTP_CLEANUP_GROUP = *mut TP_CLEANUP_GROUP;

				#[repr(C)]
				#[derive(Debug, Clone, Copy, PartialEq, Eq)]
				pub struct TP_IO {
					_unused: [u8; 0],
					_marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
				}
				pub type PTP_IO = *mut TP_IO;

				#[repr(C)]
				#[derive(Debug, Clone, Copy, PartialEq, Eq)]
				pub struct TP_TIMER {
					_unused: [u8; 0],
					_marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
				}
				pub type PTP_TIMER = *mut TP_TIMER;

				#[repr(C)]
				#[derive(Debug, Clone, Copy, PartialEq, Eq)]
				pub struct TP_WAIT {
					_unused: [u8; 0],
					_marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
				}
				pub type PTP_WAIT = *mut TP_WAIT;

				#[repr(C)]
				#[derive(Debug, Clone, Copy, PartialEq, Eq)]
				pub struct TP_WORK {
					_unused: [u8; 0],
					_marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
				}
				pub type PTP_WORK = *mut TP_WORK;

				#[repr(C)]
				#[derive(Debug, Clone, Copy, PartialEq, Eq)]
				pub struct TP_CALLBACK_INSTANCE {
					_unused: [u8; 0],
					_marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
				}
				pub type PTP_CALLBACK_INSTANCE = *mut TP_CALLBACK_INSTANCE;

				#[repr(C)]
				#[derive(Debug, Clone, Copy, PartialEq, Eq)]
				pub struct _ACTIVATION_CONTEXT {
					_unused: [u8; 0],
					_marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
				}

				#[repr(C)]
				#[derive(Debug, Clone, Copy, PartialEq, Eq)]
				pub struct TP_POOL_STACK_INFORMATION {
					pub StackReserve: usize,
					pub StackCommit: usize,
				}

				pub type TP_CALLBACK_ENVIRON = TP_CALLBACK_ENVIRON_V3;

				#[repr(C)]
				#[derive(Clone, Copy)]
				pub struct TP_CALLBACK_ENVIRON_V3 {
					pub Version: u32,
					pub Pool: *mut TP_POOL,
					pub CleanupGroup: *const TP_CLEANUP_GROUP,
					pub CleanupGroupCancelCallback: PTP_CLEANUP_GROUP_CANCEL_CALLBACK,
					pub RaceDll: *mut c_void,
					pub ActivationContext: *mut _ACTIVATION_CONTEXT,
					pub FinalizationCallback: PTP_SIMPLE_CALLBACK,
					pub u: TP_CALLBACK_ENVIRON_V3_0,
					pub CallbackPriority: TP_CALLBACK_PRIORITY,
					pub Size: u32,
				}

				impl TP_CALLBACK_ENVIRON_V3 {
					#[doc(alias = "InitializeThreadpoolEnvironment")]
					#[inline(always)]
					pub const fn const_default() -> Self {
						Self {
							Version: 3,
							Pool: ptr::null_mut(),
							CleanupGroup: ptr::null_mut(),
							CleanupGroupCancelCallback: None,
							RaceDll: ptr::null_mut(),
							ActivationContext: ptr::null_mut(),
							FinalizationCallback: None,
							u: TP_CALLBACK_ENVIRON_V3_0 { Flags: 0 },
							CallbackPriority: TP_CALLBACK_PRIORITY::TP_CALLBACK_PRIORITY_NORMAL,
							Size: core::mem::size_of::<Self>() as u32,
						}
					}
				}

				impl Default for TP_CALLBACK_ENVIRON_V3 {
					#[inline]
					fn default() -> Self { Self::const_default() }
				}

				#[inline(always)]
				pub unsafe extern "C" fn DestroyThreadpoolEnvironment(pcbe: *mut TP_CALLBACK_ENVIRON) {
					// Do nothing
					let _ = pcbe;
				}

				#[inline(always)]
				pub unsafe fn SetThreadpoolCallbackPool(pcbe: *mut TP_CALLBACK_ENVIRON, ptpp: PTP_POOL) {
					unsafe { (*pcbe).Pool = ptpp }
				}

				#[inline(always)]
				pub unsafe fn SetThreadpoolCallbackCleanupGroup(
					pcbe: *mut TP_CALLBACK_ENVIRON,
					ptpcg: *const TP_CLEANUP_GROUP,
					pfng: PTP_CLEANUP_GROUP_CANCEL_CALLBACK,
				) {
					unsafe {
						(*pcbe).CleanupGroup = ptpcg;
						(*pcbe).CleanupGroupCancelCallback = pfng;
					}
				}

				#[inline(always)]
				pub unsafe fn SetThreadpoolCallbackRunsLong(pcbe: *mut TP_CALLBACK_ENVIRON) {
					unsafe { (*pcbe).u.s.SetLongFunction() };
				}

				#[inline(always)]
				pub unsafe fn SetThreadpoolCallbackPersistent(pcbe: *mut TP_CALLBACK_ENVIRON) {
					unsafe { (*pcbe).u.s.SetPersistent() };
				}

				#[inline(always)]
				pub unsafe fn SetThreadpoolCallbackLibrary(pcbe: *mut TP_CALLBACK_ENVIRON, r#mod: *mut c_void) {
					unsafe { (*pcbe).RaceDll = r#mod }
				}

				#[inline(always)]
				pub unsafe fn SetThreadpoolCallbackPriority(
					pcbe: *mut TP_CALLBACK_ENVIRON,
					priority: TP_CALLBACK_PRIORITY,
				) {
					unsafe { (*pcbe).CallbackPriority = priority }
				}

				#[repr(C)]
				#[derive(Clone, Copy)]
				pub union TP_CALLBACK_ENVIRON_V3_0 {
					pub Flags: u32,
					pub s: TP_CALLBACK_ENVIRON_V3_0_0,
				}

				#[repr(C)]
				#[derive(Debug, Clone, Copy, PartialEq, Eq)]
				pub struct TP_CALLBACK_ENVIRON_V3_0_0 {
					// DWORD                      LongFunction :  1;
					// DWORD                      Persistent   :  1;
					// DWORD                      Private      : 30;
					pub _bitfield: u32,
				}

				impl TP_CALLBACK_ENVIRON_V3_0_0 {
					pub const LONG_FUNCTION: u32 = 0x1;
					pub const PERSISTENT: u32 = 0x2;
					pub const PRIVATE: u32 = 0xFFFFFFFC;

					#[inline(always)]
					pub fn SetLongFunction(&mut self) { self.set(Self::LONG_FUNCTION); }

					#[inline(always)]
					pub fn SetPersistent(&mut self) { self.set(Self::PERSISTENT); }

					#[inline(always)]
					pub fn SetPrivate(&mut self) { self.set(Self::PRIVATE); }

					#[inline(always)]
					pub fn RemoveLongFunction(&mut self) { self.remove(Self::LONG_FUNCTION); }

					#[inline(always)]
					pub fn RemovePersistent(&mut self) { self.remove(Self::PERSISTENT); }

					#[inline(always)]
					pub fn RemovePrivate(&mut self) { self.remove(Self::PRIVATE); }

					#[inline(always)]
					pub fn set(&mut self, flags: u32) { self._bitfield |= flags; }

					#[inline(always)]
					pub fn remove(&mut self, flags: u32) { self._bitfield &= !flags; }
				}

				#[repr(C)]
				#[derive(Debug, Clone, Copy, PartialEq, Eq)]
				#[allow(clippy::enum_variant_names)]
				pub enum TP_CALLBACK_PRIORITY {
					TP_CALLBACK_PRIORITY_HIGH,
					TP_CALLBACK_PRIORITY_NORMAL,
					TP_CALLBACK_PRIORITY_LOW,
					TP_CALLBACK_PRIORITY_INVALID,
				}
			}
		}
	}

	pub mod unix {
		use super::*;

		pub use saga_core::ffi::{c_char, c_int, c_long, c_longlong, c_uint, c_ushort, c_void};

		pub use types::*;
		pub use values::*;

		const ERROR_MSG: &str = "Unix API called on non-unix platform";

		macro_rules! link {
			($($rest:tt)*) => (super::link_impl!(unix, "C"; $($rest)*););
		}

		macro_rules! link_fn {
			($($rest:tt)*) => (super::link_fn_impl!(unix, "C"; $($rest)*););
		}

		// https://pubs.opengroup.org/onlinepubs/007904975/basedefs/sys/types.h.html
		pub(crate) mod types {
			use saga_core::{
				ffi::{c_char, c_int, c_long, c_longlong, c_uint, c_ushort, c_void},
				fmt::{self, Debug},
			};

			pub type off_t = c_longlong;

			pub type BOOL = c_int;

			#[repr(C)]
			#[derive(Debug, Clone, Copy, PartialEq, Eq)]
			pub struct utsname {
				pub sysname: *mut c_char,
				pub nodename: *mut c_char,
				pub release: *mut c_char,
				pub version: *mut c_char,
				pub machine: *mut c_char,
				pub domainname: *mut c_char,
			}

			#[repr(C)]
			#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
			pub struct sysinfo {
				/* Seconds since boot */
				pub uptime: i64,
				/* 1, 5, and 15 minute load averages */
				pub loads: [u64; 3],
				/* Total usable main memory size */
				pub totalram: u64,
				/* Available memory size */
				pub freeram: u64,
				/* Amount of shared memory */
				pub sharedram: u64,
				/* Memory used by buffers */
				pub bufferram: u64,
				/* Total swap space size */
				pub totalswap: u64,
				/* Swap space still available */
				pub freeswap: u64,
				/* Number of current processes */
				pub procs: u16,
				pub _pad: u16,
				/* Total high memory size */
				pub totalhigh: u64,
				/* Available high memory size */
				pub freehigh: u64,
				/* Memory unit size in bytes */
				pub mem_unit: c_uint,
				pub _f: [c_char; 0],
			}
		}

		pub(crate) mod values {
			use crate::IS_MIPS;

			use saga_core::ffi::{c_char, c_int, c_long, c_longlong, c_uint, c_void};

			use saga_core::target::cpu::Arch;

			const TARGET: saga_core::target::Target =
				saga_core::target::parse(saga_core::target::EnvVars::compile_time());

			pub const CLOCK_REALTIME: c_int = 0;
			pub const CLOCK_MONOTONIC: c_int = 1;
			pub const CLOCK_PROCESS_CPUTIME_ID: c_int = 2;
			pub const CLOCK_THREAD_CPUTIME_ID: c_int = 3;
			pub const CLOCK_MONOTONIC_RAW: c_int = 4;
			pub const CLOCK_REALTIME_COARSE: c_int = 5;
			pub const CLOCK_MONOTONIC_COARSE: c_int = 6;
			pub const CLOCK_BOOTTIME: c_int = 7;
			pub const CLOCK_REALTIME_ALARM: c_int = 8;
			pub const CLOCK_BOOTTIME_ALARM: c_int = 9;

			pub const _SC_PAGESIZE: c_int = 30;
			pub const _SC_PAGE_SIZE: c_int = _SC_PAGESIZE;
			pub const _SC_NPROCESSORS_CONF: c_int = 83;
			pub const _SC_NPROCESSORS_ONLN: c_int = 84;
			pub const _SC_PHYS_PAGES: c_int = 85;
			pub const _SC_AVPHYS_PAGES: c_int = 86;

			pub const PROT_NONE: c_int = 0x0;
			/// page can be read
			pub const PROT_READ: c_int = 0x1;
			/// page can be written
			pub const PROT_WRITE: c_int = 0x2;
			/// page can be executed
			pub const PROT_EXEC: c_int = 0x4;
			/// page may be used for atomic ops
			pub const SEM: i32 = match TARGET.cpu.arch {
				// TODO: also xtensa
				Arch::mips | Arch::mipsel | Arch::mips64 | Arch::mips64el => 0x10,
				_ => 0x8,
			};

			/// mprotect flag: extend change to start of growsdown vma
			pub const PROT_GROWSDOWN: i32 = 0x01_00_00_00;
			/// mprotect flag: extend change to end of growsup vma
			pub const PROT_GROWSUP: i32 = 0x02_00_00_00;

			pub const UNMAP_FAILED: c_int = -1;
			pub const MAP_FAILED: *mut c_void = !0 as *mut c_void;
			/// Share changes
			pub const MAP_SHARED: c_int = 0x01;
			/// Changes are private
			pub const MAP_PRIVATE: c_int = 0x02;
			/// share + validate extension flags
			pub const MAP_SHARED_VALIDATE: c_int = 0x03;
			/// Mask for type of mapping
			pub const MAP_TYPE: c_int = 0x0f;
			/// Interpret addr exactly
			pub const MAP_FIXED: c_int = 0x10;
			pub const MAP_32BIT: c_int = 0x40;
			/// don't use a file
			pub const MAP_ANONYMOUS: c_int = match IS_MIPS {
				true => 0x800,
				false => 0x20,
			};
			pub const MAP_ANON: c_int = MAP_ANONYMOUS;
			// MAP_ 0x0100 - 0x4000 flags are per architecture
			/// populate (prefault) pagetables
			pub const MAP_POPULATE: c_int = match IS_MIPS {
				true => 0x1_00_00,
				false => 0x80_00,
			};
			/// do not block on IO
			pub const MAP_NONBLOCK: c_int = match IS_MIPS {
				true => 0x2_00_00,
				false => 0x1_00_00,
			};
			/// give out an address that is best suited for process/thread stacks
			pub const MAP_STACK: c_int = match IS_MIPS {
				true => 0x4_00_00,
				false => 0x2_00_00,
			};
			/// create a huge page mapping
			pub const MAP_HUGETLB: c_int = match IS_MIPS {
				true => 0x8_00_00,
				false => 0x4_00_00,
			};
			/// perform synchronous page faults for the mapping
			pub const MAP_SYNC: c_int = 0x8_00_00;
			/// MAP_FIXED which doesn't unmap underlying mapping
			pub const MAP_FIXED_NOREPLACE: c_int = 0x10_00_00;
			/// For anonymous mmap, memory could be uninitialized
			pub const MAP_UNINITIALIZED: c_int = 0x4_00_00_00;

			pub const MAP_DENYWRITE: c_int = 0x0800;
			pub const MAP_EXECUTABLE: c_int = 0x10_00;
			pub const MAP_FILE: c_int = 0x12_00;
			pub const MAP_NORESERVE: c_int = 0x40;
			pub const MAP_GROWSDOWN: c_int = 0x0100;
			pub const MAP_LOCKED: c_int = 0x20_00;

			pub const EBADF: c_int = 9;
			pub const EAGAIN: c_int = 11;
			pub const EACCES: c_int = 13;
			pub const EFAULT: c_int = 14;
			pub const EINVAL: c_int = 22;
			pub const ENOMEM: c_int = 12;
			pub const ENOSYS: c_int = 38;
			pub const EPERM: c_int = 1;
			pub const EEXIST: c_int = 17;
			pub const EINTR: c_int = 4;
			pub const EBUSY: c_int = 16;
			pub const EPROCMAX: c_int = 26;
			pub const ENFILE: c_int = 23;
		}

		unsafe extern "system" {
			// https://pubs.opengroup.org/onlinepubs/000095399/functions/sysconf.html
			pub safe fn sysconf(name: c_int) -> c_long;
		}

		// region: errno

		// #[cfg(not(any(target_os = "dragonfly", target_os = "vxworks")))]
		#[cfg(any(
			target_os = "netbsd",
			target_os = "openbsd",
			target_os = "android",
			target_os = "redox",
			target_os = "linux",
			target_os = "emscripten",
			target_os = "fuchsia",
			target_os = "l4re",
			target_os = "hurd",
			target_os = "dragonfly",
			target_os = "solaris",
			target_os = "illumos",
			target_os = "nto",
			target_os = "haiku",
			target_os = "aix",
			// apple platforms
			target_os = "macos",
			target_os = "ios",
			target_os = "tvos",
			target_os = "freebsd",
			target_os = "watchos",
			// non-os targets
			target_env = "newlib",
		))]
		pub fn errno() -> i32 {
			unsafe extern "C" {
				#[cfg_attr(
					any(
						target_os = "linux",
						target_os = "emscripten",
						target_os = "fuchsia",
						target_os = "l4re",
						target_os = "hurd",
						target_os = "dragonfly",
					),
					link_name = "__errno_location"
				)]
				#[cfg_attr(
					any(
						target_os = "netbsd",
						target_os = "openbsd",
						target_os = "android",
						target_os = "redox",
						target_env = "newlib"
					),
					link_name = "__errno"
				)]
				#[cfg_attr(any(target_os = "solaris", target_os = "illumos"), link_name = "___errno")]
				#[cfg_attr(target_os = "nto", link_name = "__get_errno_ptr")]
				#[cfg_attr(
					any(
						target_os = "macos",
						target_os = "ios",
						target_os = "tvos",
						target_os = "freebsd",
						target_os = "watchos"
					),
					link_name = "__error"
				)]
				#[cfg_attr(target_os = "haiku", link_name = "_errnop")]
				#[cfg_attr(target_os = "aix", link_name = "_Errno")]
				// SAFETY: the function returns a pointer to the thread-local errno variable.
				// #[unsafe(ffi_const)]
				safe fn errno_location() -> *mut c_int;
			}

			unsafe { (*errno_location()) as i32 }
		}

		// https://github.com/mneumann/errno-dragonfly-rs
		// https://github.com/DragonFlyBSD/DragonFlyBSD/blob/master/lib/libc/gen/__errno_location.c
		// https://github.com/DragonFlyBSD/DragonFlyBSD/blob/master/sys/sys/errno.h
		// #[cfg(target_os = "dragonfly")]
		// pub fn errno() -> i32 {
		// 	unsafe extern "C" {
		// 		#[thread_local]
		// 		static errno: c_int;
		// 	}
		// 	unsafe { errno as i32 }
		// }

		#[cfg(not(any(
			target_os = "netbsd",
			target_os = "openbsd",
			target_os = "android",
			target_os = "redox",
			target_os = "linux",
			target_os = "emscripten",
			target_os = "fuchsia",
			target_os = "l4re",
			target_os = "hurd",
			target_os = "dragonfly",
			target_os = "solaris",
			target_os = "illumos",
			target_os = "nto",
			target_os = "haiku",
			target_os = "aix",
			// apple platforms
			target_os = "macos",
			target_os = "ios",
			target_os = "tvos",
			target_os = "freebsd",
			target_os = "watchos",
			// non-os targets
			target_env = "newlib",
		)))]
		pub fn errno() -> i32 { unimplemented!("errno on non-unix platform") }

		// endregion: errno

		pub mod utsname {
			use super::*;

			#[repr(C)]
			#[derive(Debug, Clone, Copy, PartialEq, Eq)]
			pub struct utsname {
				pub sysname: *const c_char,
				pub nodename: *const c_char,
				pub release: *const c_char,
				pub version: *const c_char,
				pub machine: *const c_char,
			}

			link_fn!(unsafe fn uname(name: *mut utsname) -> c_int);
		}

		pub mod mman {
			use super::*;

			link_fn!(
				unsafe fn mmap(
					addr: *const c_void,
					len: size_t,
					prot: c_int,
					flags: c_int,
					fd: c_int,
					offset: off_t
				) -> *mut c_void
			);
			link_fn!(unsafe fn munmap(addr: *const c_void, length: size_t) -> c_int);
		}

		pub mod time {
			use super::*;

			pub type time_t = isize;

			#[repr(C)]
			#[derive(Debug, Clone, Copy, PartialEq, Eq)]
			pub struct timespec {
				pub tv_sec: time_t,
				pub tv_nsec: c_long,
			}

			link_fn!(safe fn clock_getres(clock_id: c_int, res: *mut timespec) -> c_int);
			link_fn!(unsafe fn clock_gettime(clock_id: c_int, tp: *mut timespec) -> c_int);
			link_fn!(unsafe fn clock_settime(clock_id: c_int, tp: *const timespec) -> c_int);
		}

		pub mod semaphore {
			use saga_core::fmt::{self, Debug};

			use super::*;

			#[cfg(target_pointer_width = "32")]
			const SEM_SIZE: usize = 16;
			#[cfg(target_pointer_width = "64")]
			const SEM_SIZE: usize = 32;

			#[cfg_attr(target_pointer_width = "32", repr(align(4)))]
			#[cfg_attr(target_pointer_width = "64", repr(align(8)))]
			#[repr(C)]
			#[derive(Clone, Copy)]
			pub union sem_t {
				__size: [c_char; SEM_SIZE],
				__align: c_long,
			}

			impl Debug for sem_t {
				fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.debug_struct("sem_t").finish() }
			}

			impl Default for sem_t {
				fn default() -> Self { unsafe { core::mem::zeroed() } }
			}

			// Named semaphores (shared between processes)
			link_fn!(unsafe fn sem_open(name: *const c_char, oflag: c_int) -> *mut sem_t);
			link_fn!(unsafe fn sem_unlink(name: *const c_char) -> c_int);

			link_fn!(unsafe fn sem_init(sem: *mut sem_t, pshared: c_int, value: c_uint) -> c_int);
			link_fn!(unsafe fn sem_destroy(sem: *mut sem_t) -> c_int);
			link_fn!(unsafe fn sem_close(sem: *mut sem_t) -> c_int);

			link_fn!(unsafe fn sem_getvalue(sem: *mut sem_t, sval: *mut c_int) -> c_int);
			link_fn!(unsafe fn sem_post(sem: *mut sem_t) -> c_int);

			link_fn!(unsafe fn sem_wait(sem: *mut sem_t) -> c_int);
			link_fn!(unsafe fn sem_trywait(sem: *mut sem_t) -> c_int);
			link_fn!(unsafe fn sem_timedwait(sem: *mut sem_t, abstime: *const time::timespec) -> c_int);
		}

		pub mod pthread {
			use super::*;

			#[repr(C)]
			#[derive(Debug, Clone, Copy, PartialEq, Eq)]
			pub struct pthread_t {
				inner: *mut c_void,
			}

			#[repr(C)]
			#[derive(Debug, Clone, Copy, PartialEq, Eq)]
			pub struct pthread_attr_t {
				inner: *mut c_void,
			}

			#[repr(C)]
			#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
			pub struct pthread_priority_t {
				inner: c_int,
			}

			link_fn!(
				unsafe fn pthread_key_create(
					key: *mut pthread_t,
					destructor: Option<unsafe extern "C" fn(*mut c_void)>,
				) -> c_int
			);
			link_fn!(unsafe fn pthread_key_delete(key: pthread_t) -> c_int);
			link_fn!(unsafe fn pthread_setspecific(key: pthread_t, value: *const c_void) -> c_int);
			link_fn!(unsafe fn pthread_getspecific(key: pthread_t) -> *mut c_void);
		}
	}

	pub mod linux {
		#![cfg_attr(not(target_os = "linux"), allow(unused_variables))]

		use super::*;

		use saga_core::ffi::{c_int, c_void};

		macro_rules! invalid_platform {
			() => {
				#[cfg(not(target_os = "linux"))]
				non_platform_error("Linux API called on non-linux platform")
			};
		}

		// unsafe extern "C" {
		// 	pub fn mremap(
		// 		old_address: *mut c_void,
		// 		old_size: size_t,
		// 		new_size: size_t,
		// 		flags: c_int,
		// 	) -> *mut c_void;
		// }

		pub const MREMAP_MAYMOVE: c_int = 1;
		pub const MREMAP_FIXED: c_int = 2;
		pub const MREMAP_DONTUNMAP: c_int = 4;

		unsafe extern "C" {
			fn sysinfo(info: *mut unix::sysinfo) -> c_int;
		}

		#[inline]
		pub unsafe fn mremap(
			old_address: *mut c_void,
			old_size: size_t,
			new_size: size_t,
			flags: c_int,
		) -> *mut c_void {
			#[cfg(target_os = "linux")]
			unsafe extern "C" {
				fn mremap(old_address: *mut c_void, old_size: size_t, new_size: size_t, flags: c_int) -> *mut c_void;
			}

			invalid_platform!()
		}

		pub mod auxv {
			use super::*;

			use saga_core::ffi::c_ulong;

			pub const AT_IGNORE: c_ulong = 1; /* entry should be ignored */
			pub const AT_EXECFD: c_ulong = 2; /* file descriptor of program */
			pub const AT_PHDR: c_ulong = 3; /* program headers for program */
			pub const AT_PHENT: c_ulong = 4; /* size of program header entry */
			pub const AT_PHNUM: c_ulong = 5; /* number of program headers */
			pub const AT_PAGESZ: c_ulong = 6; /* system page size */
			pub const AT_BASE: c_ulong = 7; /* base address of interpreter */
			pub const AT_FLAGS: c_ulong = 8; /* flags */
			pub const AT_ENTRY: c_ulong = 9; /* entry point of program */
			pub const AT_NOTELF: c_ulong = 10; /* program is not ELF */
			pub const AT_UID: c_ulong = 11; /* real uid */
			pub const AT_EUID: c_ulong = 12; /* effective uid */
			pub const AT_GID: c_ulong = 13; /* real gid */
			pub const AT_EGID: c_ulong = 14; /* effective gid */
			pub const AT_PLATFORM: c_ulong = 15; /* string identifying CPU for optimizations */
			pub const AT_HWCAP: c_ulong = 16; /* arch dependent hints at CPU capabilities */
			pub const AT_CLKTCK: c_ulong = 17; /* frequency at which times() increments */
			/* AT_* values 18 through 22 are reserved */
			pub const AT_SECURE: c_ulong = 23; /* secure mode boolean */
			pub const AT_BASE_PLATFORM: c_ulong = 24; /* string identifying real platform, may
			 * differ from AT_PLATFORM. */
			pub const AT_RANDOM: c_ulong = 25; /* address of 16 random bytes */
			pub const AT_EXECFN: c_ulong = 31; /* filename of program */

			pub fn getauxval(type_: c_ulong) -> c_ulong {
				#[cfg(target_os = "linux")]
				{
					unsafe extern "C" {
						safe fn getauxval(type_: c_ulong) -> c_ulong;
					}

					getauxval(key)
				}

				#[cfg(not(target_os = "linux"))]
				invalid_platform!()
			}
		}

		pub mod semaphore {
			use crate::sys::unix;

			pub const SEM_FAILED: *mut unix::semaphore::sem_t = core::ptr::null_mut::<unix::semaphore::sem_t>();
		}

		pub mod error {
			use super::*;

			pub const ENOENT: c_int = 2;
			pub const ENOSYS: c_int = 38;
		}

		// #if defined __USE_POSIX199506 || defined __USE_UNIX98

		// 	#define PTHREAD_MUTEX_INITIALIZER \
		//  { {  __PTHREAD_MUTEX_INITIALIZER (PTHREAD_MUTEX_TIMED_NP) } }

		// #ifdef __USE_GNU
		// # define PTHREAD_RECURSIVE_MUTEX_INITIALIZER_NP \
		//  { {  __PTHREAD_MUTEX_INITIALIZER (PTHREAD_MUTEX_RECURSIVE_NP) } }

		// # define PTHREAD_ERRORCHECK_MUTEX_INITIALIZER_NP \
		//  { {  __PTHREAD_MUTEX_INITIALIZER (PTHREAD_MUTEX_ERRORCHECK_NP) } }

		// # define PTHREAD_ADAPTIVE_MUTEX_INITIALIZER_NP \
		//  { {  __PTHREAD_MUTEX_INITIALIZER (PTHREAD_MUTEX_ADAPTIVE_NP) } }
		// #endif

		// #endif

		/* Read-write lock initializers.  */
		// #if defined __USE_UNIX98 || defined __USE_XOPEN2K

		// # define PTHREAD_RWLOCK_INITIALIZER \
		// { { __PTHREAD_RWLOCK_INITIALIZER (PTHREAD_RWLOCK_DEFAULT_NP) } }

		// # ifdef __USE_GNU
		// #  define PTHREAD_RWLOCK_WRITER_NONRECURSIVE_INITIALIZER_NP \
		// { { __PTHREAD_RWLOCK_INITIALIZER (PTHREAD_RWLOCK_PREFER_WRITER_NONRECURSIVE_NP) } }
		// # endif

		// #endif  /* Unix98 or XOpen2K */

		// #define PTHREAD_COND_INITIALIZER { { {0}, {0}, {0, 0}, {0, 0}, 0, 0, {0, 0} } }

		/* Mutex types.  */
		// enum {
		//   PTHREAD_MUTEX_TIMED_NP,
		//   PTHREAD_MUTEX_RECURSIVE_NP,
		//   PTHREAD_MUTEX_ERRORCHECK_NP,
		//   PTHREAD_MUTEX_ADAPTIVE_NP
		// #if defined __USE_UNIX98 || defined __USE_XOPEN2K8
		//   ,
		//   PTHREAD_MUTEX_NORMAL = PTHREAD_MUTEX_TIMED_NP,
		//   PTHREAD_MUTEX_RECURSIVE = PTHREAD_MUTEX_RECURSIVE_NP,
		//   PTHREAD_MUTEX_ERRORCHECK = PTHREAD_MUTEX_ERRORCHECK_NP,
		//   PTHREAD_MUTEX_DEFAULT = PTHREAD_MUTEX_NORMAL
		// #endif

		// #ifdef __USE_GNU
		//   /* For compatibility.  */
		//   , PTHREAD_MUTEX_FAST_NP = PTHREAD_MUTEX_TIMED_NP
		// #endif
		// };
	}

	pub mod android {
		// enum {
		//   PTHREAD_MUTEX_NORMAL = 0,
		//   PTHREAD_MUTEX_RECURSIVE = 1,
		//   PTHREAD_MUTEX_ERRORCHECK = 2,
		//   PTHREAD_MUTEX_ERRORCHECK_NP = PTHREAD_MUTEX_ERRORCHECK,
		//   PTHREAD_MUTEX_RECURSIVE_NP  = PTHREAD_MUTEX_RECURSIVE,
		//   PTHREAD_MUTEX_DEFAULT = PTHREAD_MUTEX_NORMAL
		// };

		// #define PTHREAD_MUTEX_INITIALIZER { { ((PTHREAD_MUTEX_NORMAL & 3) << 14) } }
		// #define PTHREAD_RECURSIVE_MUTEX_INITIALIZER_NP { { ((PTHREAD_MUTEX_RECURSIVE & 3) << 14) } }
		// #define PTHREAD_ERRORCHECK_MUTEX_INITIALIZER_NP { { ((PTHREAD_MUTEX_ERRORCHECK & 3) << 14) } }

		// #define PTHREAD_COND_INITIALIZER  { { 0 } }
		// #define PTHREAD_COND_INITIALIZER_MONOTONIC_NP  { { 1 << 1 } }

		// #define PTHREAD_RWLOCK_INITIALIZER  { { 0 } }
		// enum {
		//   PTHREAD_RWLOCK_PREFER_READER_NP = 0,
		//   PTHREAD_RWLOCK_PREFER_WRITER_NONRECURSIVE_NP = 1,
		// };

		// #define PTHREAD_ONCE_INIT 0
	}

	// #[cfg(target_vendor = "apple")]
	pub mod apple {
		#![allow(non_camel_case_types, non_upper_case_globals)]

		use saga_core::ffi::{c_char, c_int, c_long, c_ulong, c_void};

		use super::*;

		const ERROR_MSG: &str = "Apple API called on non-apple platform";

		macro_rules! link {
			($($rest:tt)*) => (super::link_impl!(target_vendor = "apple", "C"; $($rest)*););
		}

		macro_rules! link_fn {
			($($rest:tt)*) => (super::link_fn_impl!(target_vendor = "apple", "C"; $($rest)*););
		}

		// #define _PTHREAD_MUTEX_SIG_init		0x32AAABA7

		// #define _PTHREAD_ERRORCHECK_MUTEX_SIG_init      0x32AAABA1
		// #define _PTHREAD_RECURSIVE_MUTEX_SIG_init       0x32AAABA2
		// #define _PTHREAD_FIRSTFIT_MUTEX_SIG_init       0x32AAABA3

		// #define _PTHREAD_COND_SIG_init		0x3CB0B1BB
		// #define _PTHREAD_ONCE_SIG_init		0x30B1BCBA
		// #define _PTHREAD_RWLOCK_SIG_init    0x2DA8B3B4

		const _PTHREAD_MUTEX_SIG_init: c_long = 0x32AAABA7;
		const _PTHREAD_ERRORCHECK_MUTEX_SIG_init: c_long = 0x32AAABA1;
		const _PTHREAD_RECURSIVE_MUTEX_SIG_init: c_long = 0x32AAABA2;
		const _PTHREAD_FIRSTFIT_MUTEX_SIG_init: c_long = 0x32AAABA3;

		const _PTHREAD_COND_SIG_init: c_long = 0x3CB0B1BB;
		const _PTHREAD_ONCE_SIG_init: c_long = 0x30B1BCBA;
		const _PTHREAD_RWLOCK_SIG_init: c_long = 0x2DA8B3B4;

		cfg_if::cfg_if! {
			if #[cfg(target_pointer_width = "64")] {
				const __PTHREAD_SIZE__: usize = 8176;
				const __PTHREAD_ATTR_SIZE__: usize = 56;

				const __PTHREAD_MUTEXATTR_SIZE__: usize = 8;
				const __PTHREAD_MUTEX_SIZE__: usize = 56;

				const __PTHREAD_CONDATTR_SIZE__: usize = 8;
				const __PTHREAD_COND_SIZE__: usize = 40;

				const __PTHREAD_ONCE_SIZE__: usize = 8;

				const __PTHREAD_RWLOCK_SIZE__: usize = 192;
				const __PTHREAD_RWLOCKATTR_SIZE__: usize = 16;
			} else {
				const __PTHREAD_SIZE__: usize = 4088;
				const __PTHREAD_ATTR_SIZE__: usize = 36;

				const __PTHREAD_MUTEXATTR_SIZE__: usize = 8;
				const __PTHREAD_MUTEX_SIZE__: usize = 40;

				const __PTHREAD_CONDATTR_SIZE__: usize = 4;
				const __PTHREAD_COND_SIZE__: usize = 24;

				const __PTHREAD_ONCE_SIZE__: usize = 4;

				const __PTHREAD_RWLOCK_SIZE__: usize = 124;
				const __PTHREAD_RWLOCKATTR_SIZE__: usize = 12;
			}
		}

		#[repr(C)]
		#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct __darwin_pthread_mutex_t {
			__sig: c_long,
			__opaque: [u8; __PTHREAD_MUTEX_SIZE__],
		}

		impl Default for __darwin_pthread_mutex_t {
			#[inline]
			fn default() -> Self { PTHREAD_MUTEX_INITIALIZER }
		}

		#[repr(C)]
		#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct __darwin_pthread_cond_t {
			__sig: c_long,
			__opaque: [u8; __PTHREAD_COND_SIZE__],
		}

		impl Default for __darwin_pthread_cond_t {
			#[inline]
			fn default() -> Self { PTHREAD_COND_INITIALIZER }
		}

		#[repr(C)]
		#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct __darwin_pthread_rwlock_t {
			__sig: c_long,
			__opaque: [u8; __PTHREAD_RWLOCK_SIZE__],
		}

		impl Default for __darwin_pthread_rwlock_t {
			#[inline]
			fn default() -> Self { PTHREAD_RWLOCK_INITIALIZER }
		}

		#[repr(C)]
		#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct __darwin_pthread_once_t {
			__sig: c_long,
			__opaque: [u8; __PTHREAD_ONCE_SIZE__],
		}

		pub type pthread_cond_t = __darwin_pthread_cond_t;
		pub type pthread_mutex_t = __darwin_pthread_mutex_t;
		pub type pthread_rwlock_t = __darwin_pthread_rwlock_t;
		pub type pthread_once_t = __darwin_pthread_once_t;

		impl Default for __darwin_pthread_once_t {
			#[inline]
			fn default() -> Self { PTHREAD_ONCE_INIT }
		}

		pub const PTHREAD_COND_INITIALIZER: pthread_cond_t = __darwin_pthread_cond_t {
			__sig: _PTHREAD_COND_SIG_init,
			__opaque: [0; __PTHREAD_COND_SIZE__],
		};

		pub const PTHREAD_MUTEX_INITIALIZER: pthread_mutex_t = __darwin_pthread_mutex_t {
			__sig: _PTHREAD_MUTEX_SIG_init,
			__opaque: [0; __PTHREAD_MUTEX_SIZE__],
		};

		pub const PTHREAD_RWLOCK_INITIALIZER: pthread_rwlock_t = __darwin_pthread_rwlock_t {
			__sig: _PTHREAD_RWLOCK_SIG_init,
			__opaque: [0; __PTHREAD_RWLOCK_SIZE__],
		};

		pub const PTHREAD_ONCE_INIT: pthread_once_t = __darwin_pthread_once_t {
			__sig: _PTHREAD_ONCE_SIG_init,
			__opaque: [0; __PTHREAD_ONCE_SIZE__],
		};

		#[repr(transparent)]
		#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct mach_port_t(pub u32);

		#[repr(transparent)]
		#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct dispatch_time_t(pub u64);

		pub type pthread_workqueue_function_t = extern "C" fn(queue_priority: c_int, options: c_int, ctx: *mut c_void);
		pub type pthread_workqueue_function2_t = extern "C" fn(priority: unix::pthread::pthread_priority_t);

		pub const DISPATCH_TIME_NOW: dispatch_time_t = dispatch_time_t(0);
		pub const DISPATCH_TIME_FOREVER: dispatch_time_t = dispatch_time_t(!0);

		// https://github.com/apple/swift-corelibs-libdispatch/blob/main/dispatch/object.h
		// #define DISPATCH_DECL(name) typedef struct name##_s *name##_t
		// #define DISPATCH_DECL_SUBCLASS(name, base) typedef base##_t name##_t
		// DISPATCH_DECL(dispatch_object);
		// DISPATCH_DECL(dispatch_queue);
		// DISPATCH_DECL(dispatch_group);
		// DISPATCH_DECL(dispatch_io);

		pub mod semaphore {
			use super::*;

			pub const SEM_FAILED: *mut unix::semaphore::sem_t = -1isize as *mut _;
		}

		pub mod dispatch {
			use super::*;

			macro_rules! lib_link {
				(
					$lib:literal;
					safe fn $fn_name:ident$($rest:tt)*
				) => {
					link_fn!(
						#[link_name = concat!($lib, "_", stringify!($fn_name))]
						unsafe fn $fn_name$($rest)*
					);
				};
				(
					$lib:literal;
					$(unsafe)? fn $fn_name:ident$($rest:tt)*
				) => {
					link_fn!(
						#[link_name = concat!($lib, "_", stringify!($fn_name))]
						unsafe fn $fn_name$($rest)*
					);
				};
			}

			macro_rules! dispatch_link {
				($($rest:tt)*) => (lib_link!("dispatch"; $($rest)*););
			}

			#[repr(C)]
			#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
			pub struct dispatch_object_s {
				_inner: [u8; 0],
			}
			pub type dispatch_object_t = *mut dispatch_object_s;

			#[repr(C)]
			#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
			pub struct dispatch_semaphore_s {
				_inner: [u8; 0],
			}
			pub type dispatch_semaphore_t = *mut dispatch_semaphore_s;

			dispatch_link!(
				unsafe fn get_global_queue(priority: c_int, flags: c_int) -> dispatch_object_t
			);

			link_fn!(
				#[link_name = "dispatch_retain"]
				unsafe fn retain(object: dispatch_object_t)
			);
			link_fn!(
				#[link_name = "dispatch_release"]
				unsafe fn release(object: dispatch_object_t)
			);

			link_fn!(
				#[link_name = "dispatch_semaphore_create"]
				unsafe fn semaphore_create(value: isize) -> dispatch_semaphore_t
			);
			link_fn!(
				#[link_name = "dispatch_semaphore_wait"]
				unsafe fn semaphore_wait(sem: dispatch_semaphore_t, timeout: dispatch_time_t) -> isize
			);
			link_fn!(
				#[link_name = "dispatch_semaphore_signal"]
				unsafe fn semaphore_signal(sem: dispatch_semaphore_t) -> isize
			);

			link_fn!(
				#[link_name = "dispatch_time"]
				unsafe fn time(when: dispatch_time_t, delta: i64) -> dispatch_time_t
			);
		}

		// region: futex (https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/ulock.h)

		pub const UL_COMPARE_AND_WAIT: u32 = 1;
		pub const UL_UNFAIR_LOCK: u32 = 2;
		pub const UL_COMPARE_AND_WAIT_SHARED: u32 = 3;
		pub const UL_UNFAIR_LOCK64_SHARED: u32 = 4;
		pub const UL_COMPARE_AND_WAIT64: u32 = 5;
		pub const UL_COMPARE_AND_WAIT64_SHARED: u32 = 6;

		pub const ULF_WAKE_ALL: u32 = 0x100;
		pub const ULF_WAKE_THREAD: u32 = 0x200;

		link_fn!(unsafe fn __ulock_wait(
				operation: u32,
				addr: *mut c_void,
				value: u64,
				timeout: u32 // microseconds
			) -> c_int);

		link_fn!(unsafe fn __ulock_wake(
				operation: u32,
				addr: *mut c_void,
				wake_value: u64
			) -> c_int);

		pub mod pthread {
			use super::*;

			// region: pthread extensions
			// np: non-portable
			link_fn!(safe fn pthread_is_threaded_np() -> c_int); // bool

			link_fn!(unsafe fn pthread_create_suspend_np(
				thread: *mut unix::pthread::pthread_t,
				attr: *const unix::pthread::pthread_attr_t,
			) -> c_int);
			link_fn!(safe fn pthread_main_np() -> c_int);
			link_fn!(safe fn pthread_main_thread_np() -> unix::pthread::pthread_t);
			link_fn!(safe fn pthread_is_exiting_np() -> c_int); // bool
			link_fn!(safe fn pthread_cpu_number_np(cpu_id: *mut usize) -> c_int);
			link_fn!(safe fn pthread_setname_np(name: *const c_char) -> c_int);
			link_fn!(unsafe fn pthread_attr_setcpupercent_np(attr: *mut unix::pthread::pthread_attr_t, percent: c_int, refillms: c_ulong) -> c_int);
			// #[link("libSystem")]
			link_fn!(unsafe fn pthread_current_stack_contains_np(addr: *const c_void, len: usize) -> c_int);

			link_fn!(unsafe fn pthread_workqueue_setdispatch_np(worker_func: pthread_workqueue_function_t) -> c_int);
			link_fn!(unsafe fn pthread_workqueue_setdispatchoffset_np(offset: c_int) -> c_int);
			link_fn!(unsafe fn pthread_workqueue_addthreads_np(queue_priority: c_int, options: c_int, umthreads: c_int,) -> c_int);

			link_fn!(unsafe fn pthread_threadid_np(thread: *mut unix::pthread::pthread_t, thread_id: *mut u64) -> c_int);
			link_fn!(unsafe fn pthread_getname_np(thread: *mut unix::pthread::pthread_t, name: *mut c_char, len: usize) -> c_int);
			link_fn!(unsafe fn pthread_get_stackaddr_np(thread: unix::pthread::pthread_t) -> *mut c_void);
			link_fn!(unsafe fn pthread_get_stacksize_np(thread: unix::pthread::pthread_t) -> usize);

			link_fn!(unsafe fn pthread_create_from_mach_thread(
				thread: *mut unix::pthread::pthread_t,
				attr: *const unix::pthread::pthread_attr_t,
				start_routine: extern "C" fn(*mut c_void) -> *mut c_void,
				arg: *mut c_void,
			) -> c_int);
			link_fn!(unsafe fn pthread_mach_thread_np(thread: unix::pthread::pthread_t) -> mach_port_t);
			link_fn!(unsafe fn pthread_from_mach_thread_np(kernel_thread: mach_port_t) -> unix::pthread::pthread_t);
			// endregion: pthread extensions
		}
	}

	pub mod xbox {

		// #if defined(SDL_PLATFORM_XBOXONE)
		// 	#include <d3d12_x.h>
		// #else /* SDL_PLATFORM_XBOXSERIES */
		// 	#include <d3d12_xs.h>
		// #endif
	}

	// ps4 os based on freebsd-9, p5 on freebsd-11
	// x86_64-sony-orbis-ps4 or x86_64-sony-orbis-ps5 or x86_64-sony-prospero-ps5
	// x86_64-sony-ps4 or x86_64-sony-ps5
	// BaseSDKPath = env == ps4 ? "SCE_ORBIS_SDK_DIR" : "SCE_PROSPERO_SDK_DIR";
	// doens't support .init_array
	#[cfg(target_os = "orbis")]
	pub mod orbis {
		use super::*;

		use saga_core::ffi::{c_char, c_int, c_short, c_uint, c_ushort, c_void};

		type EventFilter = i16;
		type EventFlag = u16;
		type FilterFlag = c_uint;

		#[repr(C)]
		#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct OrbisKernelSwVersion {
			pub unk1: u64,
			pub version_str: [u8; 0x1C],
			pub version: u32,
			pub pad1: u64,
		}

		#[repr(C)]
		#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct OrbisKernelEqueue {
			_inner: [u8; 0],
		}

		#[repr(C)]
		#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct kevent {
			pub ident: uintptr_t,
			pub filter: EventFilter,
			pub flags: EventFlag,
			pub fflags: FilterFlag,
			pub data: i64,
			pub udata: *mut c_void,
			pub ext: [i64; 4],
		}

		#[link("kernel")]
		unsafe extern "C" {
			fn sceKernelGetSystemSwVersion(out: *mut OrbisKernelSwVersion) -> c_int;

			fn sceKernelCreateEqueue(outEq: *mut OrbisKernelEqueue, name: *const c_char) -> c_int;
			fn sceKernelWaitEqueue(
				eq: OrbisKernelEqueue,
				evt: *const kevent,
				num: c_int,
				out: *mut c_int,
				usecs: c_int,
			) -> c_int;
			fn sceKernelAddFileEvent(eq: OrbisKernelEqueue, fd: c_int, events: c_short, udata: *mut c_void) -> c_int;

			fn sceKernelUsleep(usec: c_uint) -> c_int;
		}

		#[link("SceGnmDriver")]
		unsafe extern "C" {}

		// Target {
		// 	llvm_target: "x86_64-sie-ps5".into(),
		// }

		// let mut base_opts = base::freebsd::opts();
		// Target {
		// 	llvm_target: "x86_64-scei-ps4".into(),
		// 	metadata: crate::spec::TargetMetadata {
		// 		description: Some("Playstation 4".into()),
		// 		tier: Some(3),
		// 		host_tools: Some(false),
		// 		std: Some(true),
		// 	},
		// 	arch: "x86_64".into(),
		// 	pointer_width: 64,
		// "e" + "-m:e" + "-p270:32:32-p271:32:32-p272:64:64" + "-i64:64-i128:128" + "-f80:128" + "-n8:16:32:64" + "-S128"
		// 	data_layout: "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128".into(),

		// 	options: TargetOptions {
		// 		cpu: "mpcore".into(),
		// 		vendor: "nintendo".into(),
		// 		os: "orbis".into(),
		// 		env: "newlib".into(),
		// 		abi: "eabihf".into(),
		// 		families: cvs!["unix"],
		// 		linker: Some("arm-none-eabi-gcc".into()),
		// 		relocation_model: RelocModel::Static,
		// 		features: "+vfp2".into(),
		// 		pre_link_args,
		// 		exe_suffix: ".elf".into(),
		// 		no_default_libraries: false,
		// 		has_thread_local: true,
		// 		max_atomic_width: Some(128),
		// 		..Default::default()
		// 	},
		// }
	}

	pub mod nintendo {}

	// nintendos os for switch/3ds/wiiu
	// https://github.com/Meziu/rust-horizon
	pub mod horizon {
		// armv6k-nintendo-3ds
		// Target {
		// 	llvm_target: "armv6k-none-eabihf".into(),
		// 	metadata: crate::spec::TargetMetadata {
		// 		description: Some("Armv6K Nintendo 3DS, Horizon (Requires devkitARM toolchain)".into()),
		// 		tier: Some(3),
		// 		host_tools: Some(false),
		// 		std: None, // ?
		// 	},
		// 	pointer_width: 32,
		// 	data_layout: "e-m:e-p:32:32-Fi8-i64:64-v128:64:128-a:0:32-n32-S64".into(),
		// 	arch: "arm".into(),

		// 	options: TargetOptions {
		// 		cpu: "mpcore".into(),
		// 		vendor: "nintendo".into(),
		// 		os: "horizon".into(),
		// 		env: "newlib".into(),
		// 		abi: "eabihf".into(),

		// 		families: cvs!["unix"],
		// 		linker: Some("arm-none-eabi-gcc".into()),

		// 		relocation_model: RelocModel::Static,
		// 		features: "+vfp2".into(),
		// 		pre_link_args,
		// 		exe_suffix: ".elf".into(),
		// 		no_default_libraries: false,
		// 		has_thread_local: true,
		// 		..Default::default()
		// 	},
		// }

		// aarch64-nintendo-switch-freestanding
		// Target {
		// 	llvm_target: "aarch64-unknown-none".into(),
		// 	metadata: crate::spec::TargetMetadata {
		// 		description: Some("ARM64 Nintendo Switch, Horizon".into()),
		// 		tier: Some(3),
		// 		host_tools: Some(false),
		// 		std: Some(false),
		// 	},
		// 	pointer_width: 64,
		// 	data_layout: "e-m:e-i8:8:32-i16:16:32-i64:64-i128:128-n32:64-S128-Fn32".into(),
		// 	arch: "aarch64".into(),

		// 	options: TargetOptions {
		// 		features: "+v8a".into(),
		// 		linker_flavor: LinkerFlavor::Gnu(Cc::No, Lld::Yes),
		// 		linker: Some("rust-lld".into()),
		// 		link_script: Some(LINKER_SCRIPT.into()),
		// 		os: "horizon".into(),
		// 		max_atomic_width: Some(128),
		// 		stack_probes: StackProbeType::Inline,
		// 		panic_strategy: PanicStrategy::Abort,
		// 		position_independent_executables: true,
		// 		dynamic_linking: true,
		// 		relro_level: RelroLevel::Off,
		// 		..Default::default()
		// 	},
		// }
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_thread_local() {
		extern "C" {
			#[saga_pal_macros::thread_local(extern "C")]
			static errno: c_int;
		}
	}
}
