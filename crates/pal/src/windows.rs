#![allow(non_camel_case_types)]

use saga_core::{
	ffi::c_void,
	ptr::{self, NonNull},
	time::Duration,
};

use super::Error;

pub use super::sys::windows as sys;

pub fn errno() -> i32 { get_last_error().code as i32 }

pub fn get_last_error() -> WinError {
	// SAFETY: This just returns a thread-local u32 and has no other effects.
	unsafe {
		WinError {
			code: sys::GetLastError(),
		}
	}
}

fn ram_size() -> usize {
	use crate::unsupported;
	use sys::sysinfo::MEMORYSTATUSEX;

	let mut status = MEMORYSTATUSEX {
		dwLength: core::mem::size_of::<MEMORYSTATUSEX>() as u32,
		..Default::default()
	};

	unsafe {
		match sys::sysinfo::GlobalMemoryStatusEx(&mut status) == sys::TRUE {
			true => status.ullTotalPhys as usize,
			false => unsupported::DEFAULT_RAM_SIZE,
		}
	}
}

pub enum ExtendedParamDesc<'a> {
	AddressRequirements(&'a sys::memory::MEM_ADDRESS_REQUIREMENTS),
	NumaNode(u32),
	Attributes(u32),
}

#[repr(transparent)]
pub struct ExtendedParam<'a> {
	param: sys::memory::MEM_EXTENDED_PARAMETER,
	_phantom: core::marker::PhantomData<ExtendedParamDesc<'a>>,
}

impl<'a> ExtendedParam<'a> {
	pub fn new(desc: ExtendedParamDesc<'a>) -> Self {
		Self {
			param: match desc {
				ExtendedParamDesc::AddressRequirements(req) => sys::memory::MEM_EXTENDED_PARAMETER {
					Anonymous1: sys::memory::MEM_EXTENDED_PARAMETER_0 {
						_bitfield: sys::memory::MemExtendedParameterAddressRequirements.cast_unsigned() as u64,
					},
					Anonymous2: sys::memory::MEM_EXTENDED_PARAMETER_1 {
						Pointer: ptr::from_ref(req).cast_mut().cast(),
					},
				},
				ExtendedParamDesc::NumaNode(node) => sys::memory::MEM_EXTENDED_PARAMETER {
					Anonymous1: sys::memory::MEM_EXTENDED_PARAMETER_0 {
						_bitfield: sys::memory::MemExtendedParameterNumaNode.cast_unsigned() as u64,
					},
					Anonymous2: sys::memory::MEM_EXTENDED_PARAMETER_1 { ULong: node },
				},
				ExtendedParamDesc::Attributes(flags) => sys::memory::MEM_EXTENDED_PARAMETER {
					Anonymous1: sys::memory::MEM_EXTENDED_PARAMETER_0 {
						_bitfield: sys::memory::MemExtendedParameterAttributeFlags.cast_unsigned() as u64,
					},
					Anonymous2: sys::memory::MEM_EXTENDED_PARAMETER_1 { ULong: flags },
				},
			},
			_phantom: core::marker::PhantomData,
		}
	}
}

pub unsafe fn virtual_alloc(
	address: Option<NonNull<u8>>,
	size: usize,
	allocation_type: AllocationType,
	protection_flags: PageProtection,
	params: &[ExtendedParam<'_>],
) -> Result<NonNull<[u8]>, Error> {
	let address = match address {
		Some(addr) => addr.cast::<c_void>().as_ptr(),
		None => ptr::null_mut(),
	};

	let res = unsafe {
		sys::memory::VirtualAlloc2(
			sys::process::GetCurrentProcess(),
			address,
			size,
			allocation_type.bits(),
			protection_flags.bits(),
			params.as_ptr().cast_mut().cast(),
			params.len() as u32,
		)
	};

	match res.is_null() {
		true => Err(Error::last_os_error()),
		false => Ok(unsafe { NonNull::new_unchecked(core::slice::from_raw_parts_mut(res.cast::<u8>(), size)) }),
	}
}

pub enum FreeAction {
	Release { base_ptr: NonNull<u8> },
	Decommit { ptr: NonNull<[u8]> },
}

pub unsafe fn virtual_free(ptr: NonNull<[u8]>, free_type: FreeType) -> Result<(), Error> {
	#[cfg(windows)]
	{
		let res = unsafe { sys::memory::VirtualFree(ptr.as_ptr().cast(), ptr.len(), free_type.bits()) };
		match res == 0 {
			true => Err(Error::last_os_error()),
			false => Ok(()),
		}
	}

	#[cfg(not(windows))]
	{
		unreachable!("windows API call on non-windows platform")
	}
}

fn null_to_error<T: ?Sized>(ptr: *mut T) -> Result<NonNull<T>, Error> {
	match ptr.is_null() {
		true => Err(Error::last_os_error()),
		false => Ok(unsafe { NonNull::new_unchecked(ptr) }),
	}
}

#[doc(hidden)]
pub trait IsMinusOne {
	fn is_minus_one(&self) -> bool;
}

macro_rules! impl_is_minus_one {
    ($($t:ident)*) => ($(impl IsMinusOne for $t {
        fn is_minus_one(&self) -> bool {
            *self == -1
        }
    })*)
}

impl_is_minus_one! { i8 i16 i32 i64 isize }

fn cvt<T: IsMinusOne>(res: T) -> Result<T, Error> {
	if res.is_minus_one() { Err(Error::last_os_error()) } else { Ok(res) }
}

// match res.is_minus_one() {
// 	false => Ok(res),
// 	true => Err(Error::last_os_error()),
// }

/// An error code as returned by [`get_last_error`].
///
/// This is usually a 16-bit Win32 error code but may be a 32-bit HRESULT or NTSTATUS.
/// Check the documentation of the Windows API function being called for expected errors.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct WinError {
	pub code: u32,
}

bitflags::bitflags! {
	pub struct AllocationType: u32 {
		const COMMIT = sys::MEM_COMMIT;
		const RESERVE = sys::MEM_RESERVE;
		const RESERVE_PLACEHOLDER = sys::MEM_RESERVE_PLACEHOLDER;
		const RESET = sys::MEM_RESET;
		const RESET_UNDO = sys::MEM_RESET_UNDO;
		const REPLACE_PLACEHOLDER = sys::MEM_REPLACE_PLACEHOLDER;
		const FREE = sys::MEM_FREE;
		const LARGE_PAGES = sys::MEM_LARGE_PAGES;

		const PHYSICAL = sys::MEM_PHYSICAL;
		const TOP_DOWN = sys::MEM_TOP_DOWN;
		const WRITE_WATCH = sys::MEM_WRITE_WATCH;
	}
}

bitflags::bitflags! {
	pub struct FreeType: u32 {
		const COALESCE_PLACEHOLDERS = sys::MEM_COALESCE_PLACEHOLDERS;
		const PRESERVE_PLACEHOLDER = sys::MEM_PRESERVE_PLACEHOLDER;

		const DECOMMIT = sys::MEM_DECOMMIT;
		const RELEASE = sys::MEM_RELEASE;
	}
}

bitflags::bitflags! {
	pub struct PageProtection: u32 {
		const NOACCESS = sys::PAGE_NOACCESS;
		const READONLY = sys::PAGE_READONLY;
		const READWRITE = sys::PAGE_READWRITE;
		const WRITECOPY = sys::PAGE_WRITECOPY;

		const EXECUTE = sys::PAGE_EXECUTE;
		const EXECUTE_READ = sys::PAGE_EXECUTE_READ;
		const EXECUTE_READWRITE = sys::PAGE_EXECUTE_READWRITE;
		const EXECUTE_WRITECOPY = sys::PAGE_EXECUTE_WRITECOPY;

		const GUARD = sys::PAGE_GUARD;
		const NOCACHE = sys::PAGE_NOCACHE;
		const WRITECOMBINE = sys::PAGE_WRITECOMBINE;

		const TARGETS_INVALID = sys::PAGE_TARGETS_INVALID;
		const TARGETS_NO_UPDATE = sys::PAGE_TARGETS_NO_UPDATE;
	}
}

pub mod handle {
	use saga_core::{fmt::Debug, mem::ManuallyDrop, ops::Deref, ptr::NonNull};

	use crate::Error;

	use super::sys;

	#[derive(Debug, PartialEq, Eq)]
	pub struct GetHandleInformationError;

	pub trait AsHandle {
		fn as_handle(&self) -> BorrowedHandle<'_>;
	}

	pub trait AsRawHandle {
		fn as_raw_handle(&self) -> sys::HANDLE;
	}

	#[repr(transparent)]
	#[derive(Debug)]
	pub struct Handle {
		raw: sys::HANDLE,
	}

	static_assertions::assert_eq_size!(Handle, sys::HANDLE);
	static_assertions::assert_eq_align!(Handle, sys::HANDLE);

	unsafe impl Send for Handle {}
	unsafe impl Sync for Handle {}

	impl Handle {
		#[inline]
		pub fn get_info(&self) -> Result<sys::DWORD, GetHandleInformationError> {
			let mut info = 0;
			let res = unsafe { sys::handle::GetHandleInformation(self.raw, &mut info) };

			match res != 0 {
				true => Ok(info),
				false => Err(GetHandleInformationError),
			}
		}

		#[inline]
		pub fn set_info(&mut self, flags: sys::DWORD) -> bool {
			unsafe { sys::handle::SetHandleInformation(self.raw, flags, flags) == sys::TRUE }
		}

		pub fn duplicate(&self, access: u32, inherit: bool, options: DuplicateOptions) -> Result<Handle, Error> {
			let handle = self.raw;
			if handle.is_null() {
				return Ok(unsafe { Self::from_raw(handle) });
			}

			// Handles can be pseudo-handles which hold `sys::INVALID_HANDLE_VALUE` as the value.
			if handle == sys::INVALID_HANDLE_VALUE {
				return Ok(unsafe { Self::from_raw(handle) });
			}

			let mut cloned_handle: sys::HANDLE = sys::INVALID_HANDLE_VALUE;
			let process_handle: sys::HANDLE = unsafe { sys::process::GetCurrentProcess() };
			let res = unsafe {
				sys::handle::DuplicateHandle(
					process_handle,
					handle,
					process_handle,
					&mut cloned_handle,
					access,
					inherit as sys::BOOL,
					options.bits(),
				)
			};

			match res != sys::FALSE {
				true => Ok(unsafe { Self::from_raw(cloned_handle) }),
				false => Err(Error::last_os_error()),
			}
		}

		#[inline]
		pub fn compare_object_handles(&self, other: &Self) -> bool {
			unsafe { sys::handle::CompareObjectHandles(self.raw, other.raw) == sys::TRUE }
		}

		#[inline]
		pub const fn borrow(&self) -> BorrowedHandle<'_> { BorrowedHandle::from_handle(self) }

		#[inline]
		pub const fn as_raw(&self) -> sys::HANDLE { self.raw }

		#[inline]
		pub fn close(self) -> bool {
			let this = ManuallyDrop::new(self);
			unsafe { sys::handle::CloseHandle(this.raw) == sys::TRUE }
		}

		#[inline]
		pub fn into_raw(self) -> sys::HANDLE {
			let handle = self.raw;
			core::mem::forget(self);
			handle
		}

		#[inline]
		pub const unsafe fn from_valid_handle(handle: NonNull<core::ffi::c_void>) -> Self {
			Self { raw: handle.as_ptr() }
		}

		#[inline]
		pub const unsafe fn from_raw(handle: sys::HANDLE) -> Self { Handle { raw: handle } }

		#[inline]
		fn is_pseudo_handle(&self) -> bool { self.raw == sys::INVALID_HANDLE_VALUE }
	}

	impl PartialEq for Handle {
		#[inline]
		fn eq(&self, other: &Self) -> bool { self.compare_object_handles(other) }
	}

	impl Clone for Handle {
		#[inline]
		fn clone(&self) -> Self { self.duplicate(0, false, DuplicateOptions::SAME_ACCESS).unwrap() }
	}

	impl Drop for Handle {
		#[inline]
		fn drop(&mut self) {
			if !self.is_pseudo_handle() {
				unsafe { sys::handle::CloseHandle(self.raw) };
			}
		}
	}

	#[cfg(all(windows, feature = "std"))]
	impl std::os::windows::io::AsHandle for Handle {
		#[inline]
		fn as_handle(&self) -> std::os::windows::prelude::BorrowedHandle<'_> {
			unsafe { std::os::windows::io::BorrowedHandle::borrow_raw(self.raw) }
		}
	}

	#[repr(transparent)]
	#[derive(Clone, Copy)]
	pub struct BorrowedHandle<'handle> {
		handle: sys::HANDLE,
		_phantom: core::marker::PhantomData<&'handle Handle>,
	}

	unsafe impl Send for BorrowedHandle<'_> {}
	unsafe impl Sync for BorrowedHandle<'_> {}

	impl<'handle> BorrowedHandle<'handle> {
		#[inline]
		pub const fn from_handle(handle: &'handle Handle) -> Self {
			Self {
				handle: handle.raw,
				_phantom: core::marker::PhantomData,
			}
		}

		#[inline]
		pub const unsafe fn borrow_raw(handle: sys::HANDLE) -> Self {
			Self {
				handle,
				_phantom: core::marker::PhantomData,
			}
		}

		#[inline]
		pub const fn as_raw(&self) -> sys::HANDLE { self.handle }
	}

	impl Debug for BorrowedHandle<'_> {
		#[inline]
		fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
			f.debug_tuple("BorrowedHandle").field(&self.handle).finish()
		}
	}

	impl Deref for BorrowedHandle<'_> {
		type Target = Handle;

		#[inline]
		fn deref(&self) -> &Self::Target { unsafe { &*(self as *const Self as *const Handle) } }
	}

	bitflags::bitflags! {
		pub struct DuplicateOptions: u32 {
			const CLOSE_SOURCE = sys::handle::DUPLICATE_CLOSE_SOURCE;
			const SAME_ACCESS = sys::handle::DUPLICATE_SAME_ACCESS;
		}
	}
}

pub struct AccessMask {
	mask: u32,
}

impl AccessMask {
	pub const fn new(mask: u32) -> Self { Self { mask } }

	pub const fn standard_access_rights(&self) -> StandardAccessRights {
		// TODO: 1. shift mask by 16 bits to the right (mask >> 16)
		// TODO: 2. read the first 8 bits of the mask (mask & 0xFF)

		todo!()
	}

	pub const fn generic_access_rights(&self) -> GenericAccessRights {
		// TODO: read the highest 4 bits of the mask (mask & 0xF0000000)
		todo!()
	}
}

pub struct GenericAccessRights {
	pub read: bool,
	pub write: bool,
	pub execute: bool,
}

impl GenericAccessRights {
	#[inline]
	pub const fn all(&self) -> bool { self.read && self.write && self.execute }
}

pub struct StandardAccessRights {
	pub delete: bool,
	pub read_control: bool,
	pub write_dac: bool,
	pub write_owner: bool,
	pub synchronize: bool,
}

impl StandardAccessRights {
	#[inline]
	pub const fn execute(&self) -> bool { self.read_control }

	#[inline]
	pub const fn read(&self) -> bool { self.read_control }

	#[inline]
	pub const fn write(&self) -> bool { self.read_control }

	#[inline]
	pub const fn required(&self) -> bool { self.delete && self.read_control && self.write_dac && self.write_owner }

	#[inline]
	pub const fn all(&self) -> bool {
		self.delete && self.read_control && self.write_dac && self.write_owner && self.synchronize
	}
}

pub mod sysinfo {
	use saga_core::{num::NonZero, ptr::NonNull};

	use super::sys;

	enum ProcessorArchitecture {
		X86 = 0,
		IA64 = 6,
		X64 = 9,
		ARM = 5,
		ARM64 = 12,
		Unknown,
	}

	impl ProcessorArchitecture {
		pub const INTEL: Self = Self::X86;
		pub const AMD64: Self = Self::X64;
	}

	enum ProcessorLevel {
		Intel,
		IntelItanium = 1,
		// Intel 80386 or 80486	A value of the form xxyz.
		// If xx is equal to 0xFF, y - 0xA is the model number, and z is the stepping identifier.
		// If xx is not equal to 0xFF, xx + 'A' is the stepping letter and yz is the minor stepping.
		Intel80386 = 3,
		Intel80486 = 4,
		IntelPentium = 5,
		IntelPentiumProPentiumII = 6,
	}

	// pub enum ProcessorDescriptor {
	// 	Intel386 { model: u8, stepping: u8 },
	// 	The high byte is the model and the low byte is the stepping.
	// 	For example, if the value is xxyy, the model number and stepping can be displayed as follows: Model xx, Stepping yy
	// 	IntelPentium { model: u8, stepping: u8 },
	// }

	pub struct Processor {
		pub architecture: ProcessorArchitecture,
		pub level: ProcessorLevel,
		pub revision: u16,
	}

	pub struct SystemInfo {
		pub page_size: u32,
		pub min_app_address: NonZero<usize>,
		pub max_app_address: NonZero<usize>,
		pub active_processor_mask: usize,
		pub number_of_processors: u32,
		pub processor: Processor,
	}

	impl SystemInfo {
		pub fn get() -> Self {
			pub use sys::sysinfo::{GetSystemInfo, SYSTEM_INFO};

			let info = {
				let mut info = SYSTEM_INFO::default();
				unsafe { GetSystemInfo(&mut info) };
				info
			};

			Self {
				page_size: info.dwPageSize,
				min_app_address: NonZero::new(info.lpMinimumApplicationAddress.addr()).unwrap(),
				max_app_address: NonZero::new(info.lpMaximumApplicationAddress.addr()).unwrap(),
				active_processor_mask: info.dwActiveProcessorMask,
				number_of_processors: info.dwNumberOfProcessors,
				processor: Processor {
					architecture: match unsafe { info.Anonymous.Anonymous.wProcessorArchitecture } {
						// sys::PROCESSOR_ARCHITECTURE_AMD64 => ProcessorArchitecture::AMD64,
						// sys::PROCESSOR_ARCHITECTURE_ARM => ProcessorArchitecture::ARM,
						// sys::PROCESSOR_ARCHITECTURE_ARM64 => ProcessorArchitecture::ARM64,
						// sys::PROCESSOR_ARCHITECTURE_IA64 => ProcessorArchitecture::IA64,
						// sys::PROCESSOR_ARCHITECTURE_INTEL => ProcessorArchitecture::INTEL,
						_ => ProcessorArchitecture::Unknown,
					},
					level: match unsafe { info.wProcessorLevel } {
						_ => ProcessorLevel::Intel,
					},
					revision: info.wProcessorRevision,
				},
			}
		}
	}
}

pub mod sync {
	use saga_core::{
		cell::UnsafeCell,
		mem::{MaybeUninit, size_of},
	};

	use crate::SemaphoreInitError;

	use super::*;

	use handle::{BorrowedHandle, Handle};

	// region: Timeout

	#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub enum Timeout {
		#[default]
		Infinite,
		/// Excluding `u32::MAX`
		Duration(u32),
	}

	impl Timeout {
		#[inline]
		pub fn as_millis(self) -> u32 {
			match self {
				Timeout::Infinite => sys::INFINITE,
				Timeout::Duration(duration) => duration,
			}
		}
	}

	impl From<u32> for Timeout {
		#[inline]
		fn from(duration: u32) -> Self {
			match duration {
				sys::INFINITE => Timeout::Infinite,
				_ => Timeout::Duration(duration),
			}
		}
	}

	impl From<Duration> for Timeout {
		#[inline]
		fn from(duration: Duration) -> Self {
			let millis = duration.as_millis() as u32;
			match millis {
				sys::INFINITE => Timeout::Infinite,
				_ => Timeout::Duration(millis),
			}
		}
	}

	impl From<Option<Duration>> for Timeout {
		#[inline]
		fn from(duration: Option<Duration>) -> Self {
			match duration {
				Some(duration) => duration.into(),
				None => Timeout::Infinite,
			}
		}
	}

	// endregion: Timeout

	// NOTE: https://learn.microsoft.com/en-us/windows/win32/sync/synchronization-objects
	// Waitable objects:
	// - Change notification
	// - Console input
	// - Event
	// - Memory resource notification
	// - Mutex
	// - Process
	// - Semaphore
	// - Thread
	// - Waitable timer
	pub unsafe trait Waitable: AsRef<Handle> {
		#[inline]
		fn wait(&self) -> Result<(), Error> { self.wait_for(Timeout::Infinite) }

		#[inline]
		fn wait_for(&self, timeout: Timeout) -> Result<(), Error> {
			// WAIT_OBJECT_0: 0x00000000L
			// The state of the specified object is signaled.
			const WAIT_OBJECT_0: u32 = sys::sync::WAIT_OBJECT_0;

			// WAIT_ABANDONED: 0x00000080L
			// The specified object is a mutex object that was not released by the thread that owned the mutex object before the owning thread terminated. Ownership of the mutex object is granted to the calling thread and the mutex state is set to nonsignaled.
			// If the mutex was protecting persistent state information, you should check it for consistency.
			const WAIT_ABANDONED: u32 = 0x00000080;

			// WAIT_TIMEOUT: 0x00000102L
			// The time-out interval elapsed, and the object's state is nonsignaled.
			const WAIT_TIMEOUT: u32 = 0x00000102;

			// WAIT_FAILED: (DWORD)0xFFFFFFFF
			// The function has failed. To get extended error information, call GetLastError.
			const WAIT_FAILED: u32 = 0xFFFFFFFF;

			match unsafe { sys::sync::WaitForSingleObject(self.as_ref().as_raw(), timeout.as_millis()) } {
				WAIT_OBJECT_0 => Ok(()),
				WAIT_ABANDONED => Err(Error::last_os_error()),
				WAIT_TIMEOUT => Err(Error::last_os_error()),
				WAIT_FAILED => Err(Error::last_os_error()),
				_ => unreachable!("Unexpected return value from WaitForSingleObject"),
			}
		}
	}

	#[repr(transparent)]
	#[derive(Debug, Copy, Clone)]
	pub struct WaitableObject<'handle> {
		handle: handle::BorrowedHandle<'handle>,
	}

	static_assertions::assert_eq_size!(WaitableObject<'_>, sys::HANDLE);

	impl<'handle> WaitableObject<'handle> {
		#[inline]
		pub const fn as_raw(&self) -> sys::HANDLE { self.handle.as_raw() }
	}

	impl<'handle, T: Waitable> From<&'handle T> for WaitableObject<'handle> {
		#[inline]
		fn from(handle: &'handle T) -> Self {
			Self {
				handle: handle.as_ref().borrow(),
			}
		}
	}

	#[derive(Debug)]
	pub enum WaitOnMultipleError {
		EmptyWaitables,
		Timeout,
		Abandoned(u32),
		Failed(Error),
	}

	const MAX_WAIT_OBJECTS: usize = sys::sync::MAXIMUM_WAIT_OBJECTS as usize;

	pub fn wait_on_multiple(
		waitables: &[WaitableObject<'_>],
		wait_all: bool,
		timeout: impl Into<Timeout>,
	) -> Result<u32, WaitOnMultipleError> {
		const WAIT_OBJECT_0: u32 = 0x00000000;
		const WAIT_ABANDONED_0: u32 = 0x00000080;
		const WAIT_TIMEOUT: u32 = sys::sync::WAIT_TIMEOUT;
		const WAIT_FAILED: u32 = 0xFFFFFFFF;

		// let (handles, count) = collect_waitables(waitables)?;

		let (handles, count) = (waitables, waitables.len() as u32);

		let wait_object_count = WAIT_OBJECT_0 + count - 1;
		let wait_abandoned_count = WAIT_ABANDONED_0 + count - 1;

		match unsafe {
			sys::sync::WaitForMultipleObjects(
				count,
				handles.as_ptr().cast(),
				if wait_all { sys::TRUE } else { sys::FALSE },
				timeout.into().as_millis(),
			)
		} {
			code if (WAIT_OBJECT_0..=wait_object_count).contains(&code) => Ok(code - WAIT_OBJECT_0),
			code if (WAIT_ABANDONED_0..=wait_abandoned_count).contains(&code) => {
				Err(WaitOnMultipleError::Abandoned(code - WAIT_ABANDONED_0))
			},
			WAIT_TIMEOUT => Err(WaitOnMultipleError::Timeout),
			WAIT_FAILED => Err(WaitOnMultipleError::Failed(Error::last_os_error())),
			_ => unreachable!("Unexpected return value from WaitForMultipleObjects"),
		}
	}

	fn collect_waitables(
		waitables: impl Iterator<Item = impl Waitable>,
	) -> Result<([MaybeUninit<sys::HANDLE>; MAX_WAIT_OBJECTS], u32), WaitOnMultipleError> {
		let mut handles = unsafe { MaybeUninit::<[MaybeUninit<sys::HANDLE>; 64]>::uninit().assume_init() };
		let mut count = MAX_WAIT_OBJECTS;

		if waitables.size_hint().0 == 0 {
			return Err(WaitOnMultipleError::EmptyWaitables);
		}

		let mut waitables = waitables.into_iter();
		for waitable in &mut waitables {
			if count == 0 {
				break;
			}

			unsafe {
				handles
					.get_unchecked_mut(MAX_WAIT_OBJECTS - count)
					.write(waitable.as_ref().as_raw())
			};
			count -= 1;
		}

		if waitables.next().is_some() {
			// TODO: Maybe instead of just ignoring the rest of the waitables, return an error or log a warning. (log/tracing)
		}

		Ok((handles, MAX_WAIT_OBJECTS as u32 - count as u32))
	}

	#[inline]
	pub fn wait_on_address<T, U>(address: &T, compare_address: &U, timeout: impl Into<Timeout>) -> bool {
		const {
			let size = size_of::<T>();
			assert!(size == size_of::<U>());
			assert!(size == 8 || size == 4 || size == 2 || size == 1);
		}

		unsafe {
			sys::sync::WaitOnAddress(
				ptr::from_ref(address).cast(),
				ptr::from_ref(compare_address).cast(),
				size_of::<T>(),
				timeout.into().as_millis(),
			) == (sys::TRUE as u32)
		}
	}

	#[inline]
	pub fn wake_by_address_single<T>(address: &T) {
		unsafe { sys::sync::WakeByAddressSingle(ptr::from_ref(address).cast()) }
	}

	#[inline]
	pub fn wake_by_address_all<T>(address: &T) { unsafe { sys::sync::WakeByAddressAll(ptr::from_ref(address).cast()) } }

	// region: Event

	#[derive(Debug, Clone, PartialEq)]
	pub struct Event {
		handle: Handle,
	}

	#[cfg(not(feature = "utf-16"))]
	use sys::sync::CreateEventA as CreateEvent;
	#[cfg(feature = "utf-16")]
	use sys::sync::CreateEventW as CreateEvent;

	impl Event {
		pub fn new() -> Result<Self, Error> {
			let handle = unsafe { CreateEvent(ptr::null_mut(), sys::FALSE, sys::FALSE, ptr::null_mut()) };

			Ok(Self {
				handle: unsafe { Handle::from_raw(null_to_error(handle)?.as_ptr()) },
			})
		}

		pub fn named(initial_state: bool, name: impl AsRef<str>) -> Result<Self, Error> {
			Ok(Self {
				handle: unsafe {
					Handle::from_raw(
						null_to_error(CreateEvent(
							ptr::null_mut(),
							sys::FALSE,
							initial_state as sys::BOOL,
							name.as_ref().as_ptr() as _,
						))?
						.as_ptr(),
					)
				},
			})
		}

		pub fn set(&self) -> Result<(), ()> {
			match unsafe { sys::sync::SetEvent(self.handle.as_raw()) == sys::TRUE } {
				true => Ok(()),
				false => Err(()),
			}
		}
	}

	impl AsRef<Handle> for Event {
		#[inline]
		fn as_ref(&self) -> &Handle { &self.handle }
	}

	unsafe impl Waitable for Event {}

	// endregion: Event

	// region: Semaphore

	#[derive(Debug, PartialEq)]
	pub struct Semaphore {
		semaphore: Handle,
	}

	unsafe impl Send for Semaphore {}
	unsafe impl Sync for Semaphore {}

	impl Semaphore {
		pub unsafe fn new_in_place(this: NonNull<Self>, count: usize, max: usize) -> Result<(), SemaphoreInitError> {
			assert!(max >= count);
			assert!(
				count <= i32::MAX as usize && max <= i32::MAX as usize,
				"count and max are only allowed to be smaller than or equal to i32::MAX"
			);

			let handle =
				unsafe { sys::sync::CreateSemaphoreW(ptr::null_mut(), count as i32, max as i32, ptr::null_mut()) };

			if handle.is_null() {
				return Err(SemaphoreInitError);
			}

			unsafe {
				this.as_ptr().write(Semaphore {
					semaphore: Handle::from_raw(handle),
				})
			};
			Ok(())
		}

		pub fn acquire(&self) -> bool {
			unsafe {
				sys::sync::WaitForSingleObject(self.semaphore.as_raw(), sys::INFINITE) == sys::sync::WAIT_OBJECT_0
			}
		}

		pub fn acquire_for(&self, timeout: impl Into<Timeout>) -> bool {
			unsafe {
				sys::sync::WaitForSingleObject(self.semaphore.as_raw(), timeout.into().as_millis())
					== sys::sync::WAIT_OBJECT_0
			}
		}

		pub fn acquire_many(&self, count: usize) -> bool {
			for _ in 0..count {
				if !self.acquire() {
					self.release(count);
					return false;
				}
			}

			true
		}

		pub fn release(&self, count: usize) -> bool {
			assert!(
				count <= i32::MAX as usize,
				"count is only allowed to be smaller than or equal to i32::MAX"
			);
			unsafe { sys::sync::ReleaseSemaphore(self.semaphore.as_raw(), count as i32, ptr::null_mut()) != sys::FALSE }
		}
	}

	// endregion: Semaphore

	// region: RwLock

	#[derive(Debug)]
	pub struct RwLock {
		lock: UnsafeCell<sys::sync::SRWLOCK>,
	}

	unsafe impl Send for RwLock {}
	unsafe impl Sync for RwLock {}

	impl RwLock {
		pub const fn new() -> Self {
			Self {
				lock: UnsafeCell::new(sys::sync::SRWLOCK_INIT),
			}
		}

		pub fn read(&self) -> RwLockReadLock {
			unsafe { sys::sync::AcquireSRWLockShared(self.lock.get()) };
			RwLockReadLock { lock: self }
		}

		pub fn write(&self) -> RwLockWriteLock {
			unsafe { sys::sync::AcquireSRWLockExclusive(self.lock.get()) };
			RwLockWriteLock { lock: self }
		}

		pub fn try_read(&self) -> bool {
			unsafe { sys::sync::TryAcquireSRWLockShared(self.lock.get()) != (sys::FALSE as _) }
		}

		pub fn try_write(&self) -> bool {
			unsafe { sys::sync::TryAcquireSRWLockExclusive(self.lock.get()) != (sys::FALSE as _) }
		}
	}

	impl Default for RwLock {
		#[inline]
		fn default() -> Self { Self::new() }
	}

	impl PartialEq for RwLock {
		#[inline]
		fn eq(&self, other: &Self) -> bool { unsafe { *self.lock.get() == *other.lock.get() } }
	}

	#[derive(Debug, PartialEq)]
	pub struct RwLockReadLock<'a> {
		lock: &'a RwLock,
	}

	impl<'a> Drop for RwLockReadLock<'a> {
		#[inline]
		fn drop(&mut self) { unsafe { sys::sync::ReleaseSRWLockShared(self.lock.lock.get()) }; }
	}

	#[derive(Debug, PartialEq)]
	pub struct RwLockWriteLock<'a> {
		lock: &'a RwLock,
	}

	impl<'a> Drop for RwLockWriteLock<'a> {
		#[inline]
		fn drop(&mut self) { unsafe { sys::sync::ReleaseSRWLockExclusive(self.lock.lock.get()) }; }
	}

	// endregion: RwLock

	#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	struct Futex<T> {
		futex: T,
	}

	impl<T> Futex<T> {
		#[inline]
		pub const fn new(futex: T) -> Self {
			const {
				let size = size_of::<T>();
				assert!(
					size == 8 || size == 4 || size == 2 || size == 1,
					"Futex size must be 1, 2, 4, or 8 bytes"
				);
			}

			Self { futex }
		}

		#[inline]
		pub fn wait(&self, expected: T, timeout: Timeout) -> bool { wait_on_address(&self.futex, &expected, timeout) }

		#[inline]
		pub fn wake(&self) { wake_by_address_single(&self.futex) }

		#[inline]
		pub fn wake_all(&self, count: usize) { wake_by_address_all(&self.futex) }
	}

	#[cfg(test)]
	mod tests {
		use super::*;

		#[test]
		fn waitable_test() {
			// let futex = Futex::new(Duration::from_micros(0));

			let event = Event::new().unwrap();
			let waitable = WaitableObject::from(&event);
			wait_on_multiple(&[waitable], false, None).unwrap();
			// let futex = Futex::new(0u32);
		}
	}
}

pub mod process {
	use super::*;
}

pub mod threads {
	use saga_core::{cell::Cell, marker::PhantomData};

	use super::{sys::DWORD, *};

	pub struct TlsOutOfStorage;

	pub struct ThreadLocalKey {
		key: DWORD,
	}

	impl ThreadLocalKey {
		pub fn new() -> Result<Self, TlsOutOfStorage> {
			match sys::thread::TlsAlloc() {
				sys::thread::TLS_OUT_OF_INDEXES => Err(TlsOutOfStorage),
				key => Ok(Self { key }),
			}
		}

		pub fn free(self) -> Result<(), Error> {
			match unsafe { sys::thread::TlsFree(self.key) } {
				sys::FALSE => Err(Error::last_os_error()),
				_ => Ok(()),
			}
		}

		pub const fn as_raw(&self) -> DWORD { self.key }
	}

	impl Drop for ThreadLocalKey {
		fn drop(&mut self) { unsafe { sys::thread::TlsFree(self.key) }; }
	}

	pub struct ThreadLocalStorage<'a, T: 'a> {
		key: ThreadLocalKey,
		_marker: PhantomData<(&'a (), Cell<T>)>,
		// inner: fn(Option<&mut Option<T>>) -> *const T,
	}

	impl<'a, T: 'a> ThreadLocalStorage<'a, T> {
		pub fn new(value: &'a T) -> Result<Self, TlsOutOfStorage> {
			let me = Self {
				key: ThreadLocalKey::new()?,
				_marker: PhantomData,
			};

			me.set(value);

			Ok(me)
		}

		#[inline(always)]
		pub fn get(&self) -> T
		where
			T: Copy,
		{
			// We know for sure that there
			let storage = sys::thread::TlsGetValue(self.key.as_raw());
			unsafe { *storage.cast::<T>().as_ref().unwrap_unchecked() }
		}

		#[inline(always)]
		#[allow(clippy::should_implement_trait)]
		pub fn borrow(&self) -> &'a T {
			// We know for sure that there
			let storage = sys::thread::TlsGetValue(self.key.as_raw());
			unsafe { storage.cast::<T>().as_ref().unwrap_unchecked() }
		}

		// https://www.reddit.com/r/C_Programming/comments/1456en6/is_setjmplongjmp_per_se_an_antipattern/

		#[inline(always)]
		pub fn set(&self, value: &'a T) {
			sys::thread::TlsSetValue(self.key.as_raw(), NonNull::from(value).cast().as_ptr());
		}
	}

	impl<'a, T: 'a> core::borrow::Borrow<T> for ThreadLocalStorage<'a, T> {
		fn borrow(&self) -> &T { self.borrow() }
	}

	pub mod pool {
		use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};
		use saga_core::{
			cell::UnsafeCell,
			fmt::Debug,
			future::{Future, poll_fn},
			marker::PhantomData,
			mem::{ManuallyDrop, MaybeUninit},
			ops::{Deref, DerefMut},
			panic::{RefUnwindSafe, UnwindSafe},
			pin::{Pin, pin},
			task::{Poll, Waker, ready},
		};

		use super::*;
		use atomic_waker::AtomicWaker;
		use pin_project_lite::pin_project;
		use saga_core::log::{info, trace};
		use sync::{Timeout, WaitableObject};
		use sys::thread::pool as sys_threadpool;

		#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct ThreadpoolBuilder {
			min_threads: Option<u16>,
			max_threads: Option<u16>,
			stack_reserve: Option<usize>,
			stack_commit: Option<usize>,
		}

		impl ThreadpoolBuilder {
			#[inline]
			pub const fn new() -> Self {
				Self {
					min_threads: None,
					max_threads: None,
					stack_reserve: None,
					stack_commit: None,
				}
			}

			#[inline]
			pub const fn threads(self, min_max: u16) -> Self {
				Self {
					min_threads: Some(min_max),
					max_threads: Some(min_max),
					..self
				}
			}

			#[inline]
			pub const fn min_threads(self, count: u16) -> Self {
				Self {
					min_threads: Some(count),
					..self
				}
			}

			#[inline]
			pub const fn max_threads(self, count: u16) -> Self {
				Self {
					max_threads: Some(count),
					..self
				}
			}

			#[inline]
			pub const fn stack_reserve(mut self, size: usize) -> Self {
				Self {
					stack_reserve: Some(size),
					..self
				}
			}

			#[inline]
			pub const fn stack_commit(mut self, size: usize) -> Self {
				Self {
					stack_commit: Some(size),
					..self
				}
			}

			pub fn build<'a>(self) -> Result<Threadpool<'a>, Error> { Threadpool::new(self) }
		}

		#[derive(Default, Clone, Copy)]
		pub struct Environment {
			env: sys_threadpool::TP_CALLBACK_ENVIRON,
		}

		unsafe impl Send for Environment {}
		unsafe impl Sync for Environment {}

		impl Environment {
			#[inline]
			pub const fn new() -> Self {
				Self {
					env: sys_threadpool::TP_CALLBACK_ENVIRON::const_default(),
				}
			}

			pub fn set_callback_priority(&mut self, prio: sys_threadpool::TP_CALLBACK_PRIORITY) -> &mut Self {
				unsafe { sys_threadpool::SetThreadpoolCallbackPriority(self.as_raw_mut(), prio) };
				self
			}

			pub fn set_threadpool(&mut self, pool: NonNull<sys_threadpool::TP_POOL>) -> &mut Self {
				unsafe { sys_threadpool::SetThreadpoolCallbackPool(self.as_raw_mut(), pool.as_ptr()) };
				self
			}

			pub fn set_cleanup_group(&mut self, group: &CleanupGroup) -> &mut Self {
				unsafe { sys_threadpool::SetThreadpoolCallbackCleanupGroup(self.as_raw_mut(), group.as_raw(), None) };
				self
			}

			pub fn set_cleanup_group_with_cancel_callback(
				&mut self,
				group: &CleanupGroup,
				cancel_callback: sys_threadpool::TP_CLEANUP_GROUP_CANCEL_CALLBACK,
			) -> &mut Self {
				unsafe {
					sys_threadpool::SetThreadpoolCallbackCleanupGroup(
						self.as_raw_mut(),
						group.as_raw(),
						Some(cancel_callback),
					)
				};
				self
			}

			#[inline(always)]
			fn as_raw(&self) -> *const sys_threadpool::TP_CALLBACK_ENVIRON { ptr::from_ref(&self.env) }

			#[inline(always)]
			fn as_raw_mut(&mut self) -> *mut sys_threadpool::TP_CALLBACK_ENVIRON { ptr::from_mut(&mut self.env) }
		}

		impl Debug for Environment {
			fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
				f.debug_struct("Environment").finish()
			}
		}

		pub struct Threadpool<'a> {
			pool: Option<NonNull<sys_threadpool::TP_POOL>>,
			env: Option<Environment>,
			wait_group: Option<CleanupGroup>,
			/// Makes the `'a` lifetime invariant.
			_invariant_marker: PhantomData<core::cell::UnsafeCell<&'a ()>>,
		}

		unsafe impl Send for Threadpool<'_> {}
		unsafe impl Sync for Threadpool<'_> {}

		impl UnwindSafe for Threadpool<'_> {}
		impl RefUnwindSafe for Threadpool<'_> {}

		impl Threadpool<'static> {
			pub const fn process_pool() -> Threadpool<'static> {
				Self {
					pool: None,
					env: None,
					wait_group: None,
					_invariant_marker: PhantomData,
				}
			}
		}

		impl<'a> Threadpool<'a> {
			pub fn builer() -> ThreadpoolBuilder { ThreadpoolBuilder::default() }

			pub fn new(builer: ThreadpoolBuilder) -> Result<Self, Error> {
				let ptr_pool = null_to_error(unsafe { sys_threadpool::CreateThreadpool(ptr::null_mut()) })?;
				let max_threads = builer.max_threads.unwrap_or(1) as u32;
				let min_threads = builer.min_threads.unwrap_or(1) as u32;

				info!("max_threads: {}, min_threads: {}", max_threads, min_threads);

				unsafe {
					if sys_threadpool::SetThreadpoolThreadMinimum(ptr_pool.as_ptr(), min_threads) == sys::FALSE {
						return Err(Error::last_os_error());
					}

					sys_threadpool::SetThreadpoolThreadMaximum(ptr_pool.as_ptr(), max_threads);
				}

				let mut env = Environment::default();
				env.set_threadpool(ptr_pool);

				let wait_group = CleanupGroup::new(&mut env)?;

				// std::time::SystemTime::

				Ok(Self {
					pool: Some(ptr_pool),
					env: Some(env),
					wait_group: Some(wait_group),
					_invariant_marker: core::marker::PhantomData,
				})
			}

			/// # Safety
			/// - The callback function must be kept alive until the callback is complete.
			/// - The callback function must never be dropped, the threadpool will take care of it.
			pub unsafe fn try_submit_callback<F: FnOnce() + Send + 'a>(
				&self,
				callback: Pin<&mut ManuallyDrop<F>>,
			) -> Result<(), Error> {
				unsafe extern "system" fn trampoline<F: FnOnce() + Send>(
					_instance: *mut sys_threadpool::TP_CALLBACK_INSTANCE,
					context: *mut c_void,
				) {
					unsafe { context.cast::<F>().read()() }
					// (unsafe { ManuallyDrop::take(&mut *(context.cast::<ManuallyDrop<F>>())) })()
				}

				unsafe {
					match sys_threadpool::TrySubmitThreadpoolCallback(
						Some(trampoline::<F>),
						ptr::from_mut(&mut *Pin::get_unchecked_mut(callback)).cast(),
						self.env.as_ref().map(Environment::as_raw).unwrap_or(ptr::null()),
					) {
						sys::TRUE => Ok(()),
						_ => Err(Error::last_os_error()),
					}
				}
			}

			pub fn create_cleanup_group(&mut self) -> CleanupGroup {
				CleanupGroup::new(self.env.as_mut().unwrap()).unwrap()
			}

			pub async fn wait_on(&self, waitable: impl sync::Waitable) {
				todo!("wait");
			}

			#[doc(alias = "CreateThreadpoolTimer")]
			#[inline]
			pub async fn sleep(&self, duration: Duration) { sleep(duration, self.env.as_ref()).await }

			pub fn create_interval_timer(&mut self) -> Interval {
				Interval {
					timer: Sleep {
						timer: unsafe {
							Timer::from_raw(
								null_to_error(sys_threadpool::CreateThreadpoolTimer(
									None,
									ptr::null_mut(),
									ptr::null_mut(),
								))
								.unwrap(),
							)
						},
						state: SleepTimerState::Invalid,
						duration: TimeSpan::from(Duration::default()),
						waker: AtomicWaker::new(),
					},
				}
			}
		}

		impl Drop for Threadpool<'_> {
			fn drop(&mut self) {
				if let Some(pool) = self.pool {
					unsafe { sys_threadpool::CloseThreadpool(pool.as_ptr()) };
				}
			}
		}

		// region: CleanupGroup

		#[derive(Debug, PartialEq)]
		pub struct CleanupGroup {
			group: NonNull<sys_threadpool::TP_CLEANUP_GROUP>,
		}

		impl CleanupGroup {
			#[inline]
			pub async fn close(mut self) {
				self.close_members().await;
				unsafe { sys_threadpool::CloseThreadpoolCleanupGroup(ManuallyDrop::new(self).group.as_ptr()) };
			}

			pub async fn sleep(&self, duration: Duration, env: Option<&Environment>) { sleep(duration, env).await }

			pub fn interval(&self, duration: Duration) {
				todo!("interval for duration");
			}

			pub fn submit(&self, callback: impl FnOnce() + Send) {
				todo!("submit callback");
			}

			pub async fn wait_on(&self, waitable: impl sync::Waitable) {
				todo!("wait on cleanup group");
			}

			pub async fn wait_on_for(&self, waitable: impl sync::Waitable, timeout: Timeout) {
				todo!("wait on cleanup group for duration");
			}

			// TODO: make this async by adding a clenup callback in the `Environment` struct.
			pub async fn close_members(&mut self) {
				let state = CleanupGroupState {
					waker: AtomicWaker::new(),
					closed: AtomicBool::new(false),
				};

				poll_fn(move |cx| {
					if state.closed.load(Ordering::Relaxed) {
						return Poll::Ready(());
					}

					state.waker.register(cx.waker());

					unsafe {
						sys_threadpool::CloseThreadpoolCleanupGroupMembers(
							self.group.as_ptr(),
							sys::TRUE,
							ptr::from_ref(&state) as *mut c_void,
						)
					};

					info!("{:p}", &state);

					Poll::Pending
				})
				.await;
			}

			#[inline]
			pub fn as_raw(&self) -> *const sys_threadpool::TP_CLEANUP_GROUP { self.group.as_ptr().cast_const() }

			#[inline]
			pub fn as_raw_mut(&mut self) -> *mut sys_threadpool::TP_CLEANUP_GROUP { self.group.as_ptr() }

			fn new(env: &mut Environment) -> Result<Self, Error> {
				unsafe extern "system" fn cleanup_callback(ObjectContext: *mut c_void, CleanupContext: *mut c_void) {
					if CleanupContext.is_null() {
						return;
					}

					let state = unsafe { &*(CleanupContext.cast::<CleanupGroupState>()) };
					state.closed.store(true, Ordering::Relaxed);
					state.waker.wake();
				}

				let group = Self {
					group: null_to_error(unsafe { sys_threadpool::CreateThreadpoolCleanupGroup() })?,
				};

				env.set_cleanup_group_with_cancel_callback(&group, cleanup_callback);

				Ok(group)
			}

			async fn close_inner(&mut self) {}
		}

		impl Drop for CleanupGroup {
			fn drop(&mut self) {
				unsafe {
					sys_threadpool::CloseThreadpoolCleanupGroupMembers(
						self.group.as_ptr(),
						sys::FALSE,
						ptr::null_mut(),
					);
					sys_threadpool::CloseThreadpoolCleanupGroup(self.group.as_ptr());
				}
			}
		}

		#[derive(Debug)]
		struct CleanupGroupState {
			waker: AtomicWaker,
			closed: AtomicBool,
		}

		// endregion: CleanupGroup

		// region: Wait

		#[repr(transparent)]
		struct Wait<'a> {
			wait: NonNull<sys_threadpool::TP_WAIT>,
			_marker: PhantomData<WaitableObject<'a>>,
		}

		unsafe impl Send for Wait<'_> {}
		unsafe impl Sync for Wait<'_> {}

		impl<'a> Wait<'a> {
			pub unsafe fn from_raw(wait: NonNull<sys_threadpool::TP_WAIT>) -> Self {
				Self {
					wait,
					_marker: PhantomData,
				}
			}

			pub fn close(self) {
				let this = ManuallyDrop::new(self);
				unsafe { sys_threadpool::CloseThreadpoolWait(this.wait.as_ptr()) };
			}

			pub fn as_raw(&self) -> *mut sys_threadpool::TP_WAIT { self.wait.as_ptr() }

			pub fn set(&mut self, waitable: impl Into<WaitableObject<'a>>, timeout: Option<impl Into<TimeSpan>>) {
				unsafe {
					sys_threadpool::SetThreadpoolWait(
						self.wait.as_ptr(),
						waitable.into().as_raw(),
						match timeout {
							Some(timeout) => &timeout.into().as_filetime(),
							None => ptr::null(),
						},
					)
				};
			}

			pub fn set_ex(
				&mut self,
				waitable: impl Into<WaitableObject<'a>>,
				timeout: Option<impl Into<TimeSpan>>,
			) -> bool {
				unsafe {
					sys_threadpool::SetThreadpoolWaitEx(
						self.wait.as_ptr(),
						waitable.into().as_raw(),
						match timeout {
							Some(timeout) => &timeout.into().as_filetime(),
							None => ptr::null(),
						},
						ptr::null_mut(),
					) == sys::TRUE
				}
			}

			pub fn unset(&mut self) -> bool {
				unsafe {
					sys_threadpool::SetThreadpoolWaitEx(
						self.wait.as_ptr(),
						ptr::null_mut(),
						ptr::null(),
						ptr::null_mut(),
					) == sys::TRUE
				}
			}
		}

		impl Drop for Wait<'_> {
			fn drop(&mut self) { unsafe { sys_threadpool::CloseThreadpoolWait(self.wait.as_ptr()) }; }
		}

		impl Debug for Wait<'_> {
			fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
				f.debug_struct("Wait").field("wait", &self.wait).finish()
			}
		}

		// endregion: Wait

		// region: Timer

		#[repr(transparent)]
		struct Timer {
			timer: NonNull<sys_threadpool::TP_TIMER>,
		}

		unsafe impl Send for Timer {}
		unsafe impl Sync for Timer {}

		impl Timer {
			pub const fn from_raw(timer: NonNull<sys_threadpool::TP_TIMER>) -> Self { Self { timer } }

			pub fn sleep(timer: NonNull<sys_threadpool::TP_TIMER>, duration: Duration) -> Self {
				let mut this = Self::from_raw(timer);
				this.set(Some(TimeSpan::from(duration)), None, None);
				this
			}

			pub fn interval(timer: NonNull<sys_threadpool::TP_TIMER>, period: Duration) -> Self {
				let mut this = Self::from_raw(timer);
				this.set_interval(period);
				this
			}

			pub const fn as_raw(&self) -> *mut sys_threadpool::TP_TIMER { self.timer.as_ptr() }

			pub fn is_set(&self) -> bool {
				unsafe { sys_threadpool::IsThreadpoolTimerSet(self.timer.as_ptr()) == sys::TRUE }
			}

			pub fn fire_immediately(&mut self) {
				if self.unset() {
					self.trigger_now();
				}
			}

			pub fn trigger_now(&mut self) { self.set(Some(TimeSpan::NOW), None, None); }

			pub fn set(
				&mut self,
				due_time: Option<TimeSpan>,
				period: Option<Duration>,
				window_length: Option<Duration>,
			) {
				unsafe {
					sys_threadpool::SetThreadpoolTimer(
						self.timer.as_ptr(),
						due_time.map_or(ptr::null(), |t| ptr::from_ref(&t.as_filetime()).cast()),
						period.map_or(0, |p| dur2timeout(Some(p))),
						window_length.map_or(0, |w| dur2timeout(Some(w))),
					)
				}
			}

			pub fn set_ex(
				&mut self,
				due_time: Option<TimeSpan>,
				period: Option<Duration>,
				window_length: Option<Duration>,
			) -> bool {
				unsafe {
					sys_threadpool::SetThreadpoolTimerEx(
						self.timer.as_ptr(),
						due_time.map_or(ptr::null(), |t| ptr::from_ref(&t.as_filetime()).cast()),
						period.map_or(0, |p| dur2timeout(Some(p))),
						window_length.map_or(0, |w| dur2timeout(Some(w))),
					) == sys::TRUE
				}
			}

			pub fn set_interval(&mut self, period: Duration) {
				self.set(None, Some(period), Some(Duration::from_millis(0)));
			}

			pub fn unset(&mut self) -> bool {
				unsafe { sys_threadpool::SetThreadpoolTimerEx(self.timer.as_ptr(), ptr::null(), 0, 0) == sys::TRUE }
			}

			pub fn wait(&mut self, cancel_pending: bool) {
				unsafe {
					sys_threadpool::WaitForThreadpoolTimerCallbacks(self.timer.as_ptr(), cancel_pending as sys::BOOL)
				};
			}

			pub fn close(self) {
				// let this = ManuallyDrop::new(self);
				// unsafe { sys_threadpool::CloseThreadpoolTimer(this.timer.as_ptr()) };
			}
		}

		impl Drop for Timer {
			fn drop(&mut self) { unsafe { sys_threadpool::CloseThreadpoolTimer(self.timer.as_ptr()) }; }
		}

		impl Debug for Timer {
			fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
				f.debug_struct("Timer").field("timer", &self.timer).finish()
			}
		}

		// endregion: Timer

		// region: Work

		#[repr(transparent)]
		struct Work {
			work: NonNull<sys_threadpool::TP_WORK>,
		}

		unsafe impl Send for Work {}
		unsafe impl Sync for Work {}

		impl Work {
			pub const unsafe fn from_raw(work: NonNull<sys_threadpool::TP_WORK>) -> Self { Self { work } }

			pub const fn as_raw(&self) -> *mut sys_threadpool::TP_WORK { self.work.as_ptr() }

			pub fn submit(&mut self) { unsafe { sys_threadpool::SubmitThreadpoolWork(self.work.as_ptr()) }; }

			pub fn wait(&mut self, cancel_pending: bool) {
				unsafe {
					sys_threadpool::WaitForThreadpoolWorkCallbacks(self.work.as_ptr(), cancel_pending as sys::BOOL)
				};
			}
		}

		impl Debug for Work {
			fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
				f.debug_struct("Work").field("work", &self.work).finish()
			}
		}

		impl Drop for Work {
			fn drop(&mut self) { unsafe { sys_threadpool::CloseThreadpoolWork(self.work.as_ptr()) }; }
		}

		// endregion: Work

		// region: I/O

		#[repr(transparent)]
		struct Io {
			io: NonNull<sys_threadpool::TP_IO>,
		}

		unsafe impl Send for Io {}
		unsafe impl Sync for Io {}

		impl Io {
			pub const unsafe fn from_raw(io: NonNull<sys_threadpool::TP_IO>) -> Self { Self { io } }

			pub const fn as_raw(&self) -> *mut sys_threadpool::TP_IO { self.io.as_ptr() }

			pub fn start(&mut self) { unsafe { sys_threadpool::StartThreadpoolIo(self.io.as_ptr()) } }

			pub fn cancel(&mut self) { unsafe { sys_threadpool::CancelThreadpoolIo(self.io.as_ptr()) } }

			pub fn wait(&mut self, cancel_pending: bool) {
				unsafe { sys_threadpool::WaitForThreadpoolIoCallbacks(self.io.as_ptr(), cancel_pending as sys::BOOL) };
			}
		}

		impl Debug for Io {
			fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
				f.debug_struct("Io").field("io", &self.io).finish()
			}
		}

		impl Drop for Io {
			fn drop(&mut self) { unsafe { sys_threadpool::CloseThreadpoolIo(self.io.as_ptr()) }; }
		}

		// endregion: I/O

		pub struct Cleaner<F: FnOnce()> {
			cleanup: ManuallyDrop<F>,
		}

		impl<F: FnOnce()> Cleaner<F> {
			pub const fn new(cleanup: F) -> Self {
				Self {
					cleanup: ManuallyDrop::new(cleanup),
				}
			}
		}

		impl<F: FnOnce()> Drop for Cleaner<F> {
			fn drop(&mut self) { unsafe { ManuallyDrop::take(&mut self.cleanup)() } }
		}

		async fn wait<'handle>(
			waitable: impl Into<sync::WaitableObject<'handle>>,
			env: Option<&Environment>,
		) -> Result<(), TimeoutError> {
			let mut wait_slot = pin!(MaybeUninit::uninit());
			let res = unsafe { Waiter::new_in_place_uninit(wait_slot.as_mut(), waitable, env).unwrap() }.await;
			unsafe { wait_slot.get_unchecked_mut().assume_init_drop() };
			res
		}

		async fn sleep(duration: Duration, env: Option<&Environment>) {
			let mut sleep_slot = pin!(MaybeUninit::uninit());
			info!("sleeping for {:?}", duration);
			unsafe { Sleep::new_in_place_uninit(sleep_slot.as_mut(), duration, env).unwrap() }.await;
			info!("done sleeping for {:?}", duration);
			unsafe { sleep_slot.get_unchecked_mut().assume_init_drop() };
		}

		async fn sleep2(duration: Duration, env: Option<&Environment>) {
			let sleep = pin!(MaybeUninit::uninit());
			unsafe { Sleep::new_in_place_guarded(sleep, duration, env).unwrap() }.await;
		}

		fn sleep3(duration: Duration, env: Option<&Environment>) -> SleepFuture<'_> { SleepFuture::new(duration, env) }

		type SleepFuture<'a> = ThreadPoolFuture<'a, Sleep>;
		type WaitFuture<'a> = ThreadPoolFuture<'a, Waiter<'a>>;
		type TimerFuture<'a> = ThreadPoolFuture<'a, Timer>;
		type WorkFuture<'a> = ThreadPoolFuture<'a, Work>;

		pub trait InPlaceFuture: Future + Sized {
			type Input;

			unsafe fn new_in_place_uninit<'a, 'b>(
				slot: Pin<&'a mut MaybeUninit<Self>>,
				input: Self::Input,
				env: Option<&'b Environment>,
			) -> Result<Pin<&'a mut Self>, Error>
			where
				'b: 'a;

			unsafe fn new_in_place_guarded<'a, 'b>(
				mut slot: Pin<&'a mut MaybeUninit<Self>>,
				input: Self::Input,
				env: Option<&'b Environment>,
			) -> Result<InplaceInitGuardRef<'a, Self>, Error>
			where
				'b: 'a,
			{
				unsafe { Self::new_in_place_uninit(slot.as_mut(), input, env) }?;
				Ok(unsafe { InplaceInitGuardRef::new(slot) })
			}
		}

		pin_project! {
			pub struct ThreadPoolFuture<'a, T: InPlaceFuture> {
				#[pin]
				storage: MaybeUninit<T>,
				state: ThreadPoolFutureState<'a, T>,
			}
		}

		impl<'a, T: InPlaceFuture> ThreadPoolFuture<'a, T> {
			pub const fn new(input: T::Input, env: Option<&'a Environment>) -> Self {
				Self {
					storage: MaybeUninit::uninit(),
					state: ThreadPoolFutureState::Idle {
						input: Some(input),
						env,
					},
				}
			}
		}

		impl<'a, T: InPlaceFuture> Future for ThreadPoolFuture<'a, T> {
			type Output = T::Output;

			fn poll(mut self: Pin<&mut Self>, cx: &mut core::task::Context<'_>) -> Poll<Self::Output> {
				let mut this = self.as_mut().project();

				match *this.state {
					ThreadPoolFutureState::Idle { ref mut input, env } => {
						unsafe {
							T::new_in_place_uninit(
								this.storage.as_mut(),
								input.take().expect("Future must not be polled after it has completed"),
								env,
							)
						}
						.unwrap();

						*this.state = ThreadPoolFutureState::Waiting {
							fut: InplaceInitGuard {
								slot: NonNull::from(unsafe { this.storage.get_unchecked_mut() }),
							},
						};

						self.poll(cx)
					},
					ThreadPoolFutureState::Waiting { ref mut fut } => fut.pin_mut().poll(cx),
					// SleepFutureState::Waiting { ref mut sleep } => { unsafe { this.sleep_storage.as_mut().map_unchecked_mut(|sleep| sleep.assume_init_mut()) }.poll(cx) }
				}
			}
		}

		impl<'a, T: InPlaceFuture + Debug> Debug for ThreadPoolFuture<'a, T>
		where
			T::Input: Debug,
		{
			fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
				f.debug_struct("ThreadPoolFuture")
					.field("storage", &self.storage)
					.field("state", &self.state)
					.finish()
			}
		}

		#[derive(Debug)]
		enum ThreadPoolFutureState<'a, T: InPlaceFuture> {
			Idle {
				input: Option<T::Input>,
				env: Option<&'a Environment>,
			},
			Waiting {
				fut: InplaceInitGuard<T>,
			},
		}

		#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct TimeoutError;

		// region: Waiter

		pin_project! {
			#[project(!Unpin)]
			#[derive(Debug)]
			pub struct Waiter<'handle> {
				wait: Wait<'handle>,
				timeout: Option<TimeSpan>,
				waitable: sync::WaitableObject<'handle>,
				result: Option<Result<(), TimeoutError>>,
				state: atomic::Atomic<WaiterState>,
				waker: AtomicWaker,
			}
		}

		static_assertions::assert_impl_all!(Waiter<'_>: Send);

		impl<'handle> Waiter<'handle> {
			/// # Safety
			///
			/// Should only be called once.
			#[inline]
			pub unsafe fn new_in_place_uninit<'a, 'b>(
				slot: Pin<&'a mut MaybeUninit<Self>>,
				waitable: impl Into<sync::WaitableObject<'handle>>,
				env: Option<&'b Environment>,
			) -> Result<Pin<&'a mut Self>, Error>
			where
				'b: 'a,
			{
				let slot = unsafe { slot.get_unchecked_mut() };
				Self::new_in_place_priv(unsafe { NonNull::new_unchecked(slot.as_mut_ptr()) }, waitable, env)?;
				// unsafe { slot.assume_init_read() };
				unsafe { Ok(Pin::new_unchecked(slot.assume_init_mut())) }
			}

			fn new_in_place_priv(
				this: NonNull<Self>,
				waitable: impl Into<sync::WaitableObject<'handle>>,
				env: Option<&Environment>,
			) -> Result<(), Error> {
				extern "system" fn trampoline(
					instance: *mut sys_threadpool::TP_CALLBACK_INSTANCE,
					context: *mut c_void,
					wait: sys_threadpool::PTP_WAIT,
					waitresult: u32,
				) {
					let this = unsafe { &mut *(context.cast::<Waiter>()) };
					this.result = Some(match waitresult {
						sys::sync::WAIT_OBJECT_0 => Ok(()),
						sys::sync::WAIT_TIMEOUT => Err(TimeoutError),
						_ => unreachable!(),
					});
					this.state.store(WaiterState::Ready, Ordering::Relaxed);
					this.waker.wake();
				}

				unsafe {
					let wait = null_to_error(sys_threadpool::CreateThreadpoolWait(
						Some(trampoline),
						this.as_ptr().cast(),
						env.map(Environment::as_raw).unwrap_or(ptr::null()),
					))?;

					this.as_ptr().write(Self {
						wait: Wait::from_raw(wait),
						timeout: None,
						waitable: waitable.into(),
						result: None,
						state: atomic::Atomic::new(WaiterState::Idle),
						waker: AtomicWaker::new(),
					});
				}

				Ok(())
			}

			pub fn poll_wait(self: Pin<&mut Self>, cx: &mut core::task::Context<'_>) -> Poll<Result<(), TimeoutError>> {
				if matches!(self.state.load(Ordering::Relaxed), WaiterState::Ready) {
					return Poll::Ready(self.project().result.take().expect("`Waiter` polled after completion"));
				}

				self.waker.register(cx.waker());

				let (waitable, timeout) = (self.waitable, self.timeout);

				let this = self.project();
				match this.state.swap(WaiterState::Idle, Ordering::Relaxed) {
					WaiterState::Idle => {
						this.wait.set(waitable, timeout);
						Poll::Pending
					},
					WaiterState::Waiting => Poll::Pending,
					WaiterState::Invalid => panic!("timer left in invalid state"),
					WaiterState::Ready => Poll::Ready(this.result.take().expect("`Waiter` polled after completion")),
				}
			}
		}

		impl Future for Waiter<'_> {
			type Output = Result<(), TimeoutError>;

			fn poll(self: Pin<&mut Self>, cx: &mut core::task::Context<'_>) -> Poll<Self::Output> { self.poll_wait(cx) }
		}

		#[repr(u8)]
		#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, bytemuck::NoUninit)]
		enum WaiterState {
			Invalid = 0,
			Idle,
			Waiting,
			Ready,
		}

		// endregion: Waiter

		// region: Interval

		pin_project! {
			#[derive(Debug)]
			pub struct Interval {
				#[pin]
				timer: Sleep,
			}
		}

		impl Interval {
			// async fn tick(&mut self) { self.timer.await; }

			pub fn poll_tick(self: Pin<&mut Self>, cx: &mut core::task::Context<'_>) -> Poll<()> {
				self.project().timer.poll_readiness(cx)
			}
		}

		// endregion: Interval

		// region: Sleep

		pin_project! {
			#[project(!Unpin)]
			#[derive(Debug)]
			pub struct Sleep {
				timer: Timer,
				// Because the sleep is tied to the ThreadPool as a runtime, we don't need to have atomic state.
				duration: TimeSpan,
				waker: AtomicWaker,
				state: SleepTimerState,
			}
		}

		static_assertions::assert_impl_all!(Sleep: Send);

		impl Sleep {
			#[inline]
			pub unsafe fn new_in_place(this: NonNull<Self>, duration: impl Into<TimeSpan>) -> Result<(), Error> {
				Self::new_in_place_priv(this, duration, None)
			}

			#[inline]
			pub unsafe fn with_env_in_place(
				this: NonNull<Self>,
				duration: impl Into<TimeSpan>,
				env: &Environment,
			) -> Result<(), Error> {
				Self::new_in_place_priv(this, duration, Some(env))
			}

			/// # Safety
			///
			/// Should only be called once.
			#[inline]
			pub unsafe fn new_in_place_uninit<'a, 'b>(
				slot: Pin<&'a mut MaybeUninit<Self>>,
				duration: impl Into<TimeSpan>,
				env: Option<&'b Environment>,
			) -> Result<Pin<&'a mut Self>, Error>
			where
				'b: 'a,
			{
				let slot = unsafe { slot.get_unchecked_mut() };
				Self::new_in_place_priv(unsafe { NonNull::new_unchecked(slot.as_mut_ptr()) }, duration, env)?;
				unsafe { Ok(Pin::new_unchecked(slot.assume_init_mut())) }
			}

			/// # Safety
			///
			/// Should only be called once.
			#[inline]
			pub unsafe fn new_in_place_guarded<'a, 'b>(
				slot: Pin<&'a mut MaybeUninit<Self>>,
				duration: impl Into<TimeSpan>,
				env: Option<&'b Environment>,
			) -> Result<InplaceInitGuardRef<'a, Self>, Error>
			where
				'b: 'a,
			{
				let slot = unsafe { slot.get_unchecked_mut() };
				Self::new_in_place_priv(unsafe { NonNull::new_unchecked(slot.as_mut_ptr()) }, duration, env)?;
				Ok(unsafe { InplaceInitGuardRef::new(Pin::new_unchecked(slot)) })
			}

			fn new_in_place_priv(
				this: NonNull<Self>,
				duration: impl Into<TimeSpan>,
				env: Option<&Environment>,
			) -> Result<(), Error> {
				unsafe {
					let timer = null_to_error(sys_threadpool::CreateThreadpoolTimer(
						Some(sleep_timer_cb),
						this.as_ptr().cast(),
						env.map(Environment::as_raw).unwrap_or(ptr::null()),
					))?;

					this.as_ptr().write(Self {
						timer: Timer::from_raw(timer),
						duration: duration.into(),
						state: SleepTimerState::new(timer),
						waker: AtomicWaker::new(),
					});
				}

				Ok(())
			}

			pub fn poll_readiness(mut self: Pin<&mut Self>, cx: &mut core::task::Context<'_>) -> core::task::Poll<()> {
				if matches!(self.state, SleepTimerState::Ready) {
					return Poll::Ready(());
				}

				self.waker.register(cx.waker());

				let duration = self.duration;
				let this = self.as_mut().project();
				let timer = this.timer;

				match core::mem::replace(this.state, SleepTimerState::Invalid) {
					SleepTimerState::Created { state } => {
						timer.set(Some(duration), None, None);
						// assert!(!timer.set_ex(Some(duration), None, None));

						if state
							.compare_exchange(State::IDLE, State::PENDING, Ordering::Release, Ordering::Relaxed)
							.is_err()
						{
							timer.fire_immediately();
						}

						*this.state = SleepTimerState::Pending;
						core::task::Poll::Pending
					},
					SleepTimerState::Pending => {
						*this.state = SleepTimerState::Pending;
						core::task::Poll::Pending
					},
					SleepTimerState::Ready => {
						*this.state = SleepTimerState::Ready;
						core::task::Poll::Ready(())
					},
					SleepTimerState::Invalid => panic!("timer left in invalid state"),
				}
			}
		}

		impl Future for Sleep {
			type Output = ();

			fn poll(self: Pin<&mut Self>, cx: &mut core::task::Context<'_>) -> core::task::Poll<Self::Output> {
				self.poll_readiness(cx)
			}
		}

		impl InPlaceFuture for Sleep {
			type Input = Duration;

			unsafe fn new_in_place_uninit<'a, 'b>(
				slot: Pin<&'a mut MaybeUninit<Self>>,
				duration: Self::Input,
				env: Option<&'b Environment>,
			) -> Result<Pin<&'a mut Self>, Error>
			where
				'b: 'a,
			{
				unsafe { Self::new_in_place_uninit(slot, duration, env) }
			}
		}

		#[derive(Debug)]
		enum SleepTimerState {
			Created { state: AtomicU8 },
			Pending,
			Ready,
			Invalid,
		}

		impl SleepTimerState {
			pub const fn new(timer: NonNull<sys_threadpool::TP_TIMER>) -> Self {
				let _ = timer;
				Self::Created {
					// timer,
					state: AtomicU8::new(State::IDLE),
				}
			}
		}

		extern "system" fn sleep_timer_cb(
			_instance: sys_threadpool::PTP_CALLBACK_INSTANCE,
			context: *mut c_void,
			_timer: sys_threadpool::PTP_TIMER,
		) {
			trace!("sleep timer cb called");

			let state = unsafe { &mut *(context.cast::<Sleep>()) };
			state.state = SleepTimerState::Ready;
			state.waker.wake();
		}

		pub struct State;

		impl State {
			const IDLE: u8 = 0;
			const PENDING: u8 = 1;
			const CANCELED: u8 = 2;
			const INVALID: u8 = 3;
		}

		// endregion: Sleep

		// region: Worker

		pin_project! {
			#[project(!Unpin)]
			#[derive(Debug)]
			pub struct Worker<T: 'static, F: FnOnce() -> T> {
				work: Work,
				callback: Option<F>,
				output: Option<F::Output>,
				waker: AtomicWaker,
				state: WorkerState,
			}
		}

		impl<T: Send + 'static, F: FnOnce() -> T + Send + Sync> Worker<T, F> {
			pub unsafe fn new_in_place_uninit<'a, 'b>(
				slot: Pin<&'a mut MaybeUninit<Self>>,
				callback: F,
				env: Option<&'b Environment>,
			) -> Result<Pin<&'a mut Self>, Error>
			where
				'b: 'a,
			{
				let slot = unsafe { slot.get_unchecked_mut() };
				Self::new_in_place_priv(unsafe { NonNull::new_unchecked(slot.as_mut_ptr()) }, callback, env)?;
				unsafe { Ok(Pin::new_unchecked(slot.assume_init_mut())) }
			}

			fn new_in_place_priv(this: NonNull<Self>, cb: F, env: Option<&Environment>) -> Result<(), Error> {
				unsafe extern "system" fn trampoline<T: 'static, F: FnOnce() -> T>(
					_instance: *mut sys_threadpool::TP_CALLBACK_INSTANCE,
					ctx: *mut c_void,
					_work: *mut sys_threadpool::TP_WORK,
				) {
					let this = unsafe { &mut *(ctx.cast::<Worker<T, F>>()) };
					this.output = Some(this.callback.take().expect("callback called more than once")());
					this.state = WorkerState::Ready;
					this.waker.wake();
				}

				unsafe {
					let work = null_to_error(sys_threadpool::CreateThreadpoolWork(
						Some(trampoline::<T, F>),
						this.as_ptr().cast(),
						env.map(Environment::as_raw).unwrap_or(ptr::null()),
					))?;

					this.as_ptr().write(Self {
						work: Work::from_raw(work),
						callback: Some(cb),
						output: None,
						state: WorkerState::new(work),
						waker: AtomicWaker::new(),
					});
				}

				Ok(())
			}
		}

		impl<T: Send + 'static, F: FnOnce() -> T + Send + Sync> Future for Worker<T, F> {
			type Output = F::Output;

			fn poll(self: Pin<&mut Self>, cx: &mut core::task::Context<'_>) -> core::task::Poll<Self::Output> {
				let this = self.project();

				if matches!(this.state, WorkerState::Ready) {
					return Poll::Ready(this.output.take().expect("`Worker` polled after completion"));
				}

				this.waker.register(cx.waker());

				match core::mem::replace(this.state, WorkerState::Invalid) {
					WorkerState::Idle => {
						this.work.submit();
						*this.state = WorkerState::Working;
						Poll::Pending
					},
					WorkerState::Working => Poll::Pending,
					WorkerState::Ready => Poll::Ready(this.output.take().expect("`Worker` polled after completion")),
					WorkerState::Invalid => panic!("worker left in invalid state"),
				}
			}
		}

		impl<T: Send + 'static, F: FnOnce() -> T + Send + Sync> InPlaceFuture for Worker<T, F> {
			type Input = F;

			unsafe fn new_in_place_uninit<'a, 'b>(
				slot: Pin<&'a mut MaybeUninit<Self>>,
				input: Self::Input,
				env: Option<&'b Environment>,
			) -> Result<Pin<&'a mut Self>, Error>
			where
				'b: 'a,
			{
				unsafe { Self::new_in_place_uninit(slot, input, env) }
			}
		}

		#[derive(Debug)]
		enum WorkerState {
			Idle,
			Working,
			Ready,
			Invalid,
		}

		impl WorkerState {
			pub const fn new(_work: NonNull<sys_threadpool::TP_WORK>) -> Self { Self::Idle }
		}

		// endregion: Worker

		struct File {
			handle: handle::Handle,
			io_op: ThreadPoolFuture<'static, IoOp<'static>>,
		}

		impl File {
			pub async fn open(path: impl AsRef<str>) -> Result<Self, Error> {
				// TODO: spwan the file open operation on the thread pool
				let path = path.as_ref();
				let handle = ThreadPoolFuture::<'_, Worker<_, _>>::new(
					|| unsafe {
						null_to_error(sys::fs::CreateFile(
							path.as_ptr().cast(),
							sys::fs::GENERIC_READ | sys::fs::GENERIC_WRITE,
							sys::fs::FILE_SHARE_READ | sys::fs::FILE_SHARE_WRITE,
							ptr::null_mut(),
							sys::fs::OPEN_EXISTING,
							sys::fs::FILE_FLAG_OVERLAPPED,
							ptr::null_mut(),
						))
						.map(|handle| handle::Handle::from_raw(handle.as_ptr()))
					},
					None,
				)
				.await?;

				let io_op = ThreadPoolFuture::new(
					unsafe {
						core::mem::transmute::<handle::BorrowedHandle<'_>, handle::BorrowedHandle<'static>>(
							handle.borrow(),
						)
					},
					None,
				);
				Ok(Self { handle, io_op })
			}
		}

		// region: IoOp

		pin_project! {
			#[project(!Unpin)]
			#[derive(Debug)]
			pub struct IoOp<'a> {
				io: Io,
				request: Request,
				result: Option<Result<usize, Error>>,
				waker: AtomicWaker,
				state: WorkerState,
				_marker: PhantomData<handle::BorrowedHandle<'a>>,
			}
		}

		impl<'a> IoOp<'a> {
			pub unsafe fn new_in_place_uninit<'b, 'c>(
				slot: Pin<&'b mut MaybeUninit<Self>>,
				handle: handle::BorrowedHandle<'a>,
				env: Option<&'b Environment>,
			) -> Result<Pin<&'b mut Self>, Error>
			where
				'c: 'b,
			{
				let slot = unsafe { slot.get_unchecked_mut() };
				Self::new_in_place_priv(unsafe { NonNull::new_unchecked(slot.as_mut_ptr()) }, handle, env)?;
				unsafe { Ok(Pin::new_unchecked(slot.assume_init_mut())) }
			}

			fn new_in_place_priv(
				this: NonNull<Self>,
				handle: handle::BorrowedHandle<'a>,
				env: Option<&Environment>,
			) -> Result<(), Error> {
				unsafe extern "system" fn trampoline(
					_instance: *mut sys_threadpool::TP_CALLBACK_INSTANCE,
					ctx: *mut c_void,
					overlapped: *mut windows_sys::Win32::System::IO::OVERLAPPED,
					io_result: u32,
					number_of_bytes_transferred: usize,
					_work: *mut sys_threadpool::TP_IO,
				) {
					#[repr(C)]
					struct IoRequest {
						overlapped: Overlapped,
						result: Result<usize, Error>,
					}

					// let this = unsafe { &mut *(ctx.cast::<IoOp>()) };
					// this.output = Some(this.callback.take().expect("callback called more than once")());
					// this.state = WorkerState::Ready;

					let request = unsafe { &mut *overlapped.cast::<IoRequest>() };
					request.result = match io_result {
						windows_sys::Win32::Foundation::NO_ERROR => Ok(number_of_bytes_transferred),
						error => Err(<Error as crate::WindowsErrorExt>::from_win32(error as crate::ErrorCode)),
					};
					request.overlapped.request.wake();
				}

				unsafe {
					let io = null_to_error(sys_threadpool::CreateThreadpoolIo(
						handle.as_raw(),
						Some(trampoline),
						this.as_ptr().cast(),
						env.map(Environment::as_raw).unwrap_or(ptr::null()),
					))?;

					this.as_ptr().write(Self {
						io: Io::from_raw(io),
						request: AtomicWaker::new(),
						_marker: PhantomData,
						result: None,
						state: todo!(),
						waker: AtomicWaker::new(),
					});
				}

				Ok(())
			}
		}

		impl<'a> InPlaceFuture for IoOp<'a> {
			type Input = handle::BorrowedHandle<'a>;

			unsafe fn new_in_place_uninit<'b, 'c>(
				slot: Pin<&'b mut MaybeUninit<Self>>,
				handle: Self::Input,
				env: Option<&'b Environment>,
			) -> Result<Pin<&'b mut Self>, Error>
			where
				'c: 'b,
			{
				unsafe { Self::new_in_place_uninit(slot, handle, env) }
			}
		}

		impl<'a> Future for IoOp<'a> {
			type Output = Result<usize, Error>;

			fn poll(self: Pin<&mut Self>, cx: &mut core::task::Context<'_>) -> core::task::Poll<Self::Output> {
				let this = self.project();

				if matches!(this.state, WorkerState::Ready) {
					return Poll::Ready(this.result.take().expect("`IoOp` polled after completion"));
				}

				this.waker.register(cx.waker());

				match core::mem::replace(this.state, WorkerState::Idle) {
					WorkerState::Idle => {
						this.io.start();
						Poll::Pending
					},
					WorkerState::Working => Poll::Pending,
					WorkerState::Ready => Poll::Ready(this.result.take().expect("`IoOp` polled after completion")),
					WorkerState::Invalid => panic!("worker left in invalid state"),
				}
			}
		}

		// endregion: IoWorker

		// region: Overlapped

		type Request = AtomicWaker;

		// NOTE: Instead of using an event to ditinguish between the overlapped operations, we add a custom field that is cheaper than creating a new event.
		#[repr(C)]
		struct Overlapped {
			inner: UnsafeCell<windows_sys::Win32::System::IO::OVERLAPPED>,
			request: Request,
		}

		unsafe impl Send for Overlapped {}
		unsafe impl Sync for Overlapped {}

		impl Overlapped {
			pub const fn new(request: Request) -> Self {
				Self {
					inner: UnsafeCell::new(unsafe { core::mem::zeroed() }),
					request,
				}
			}

			pub const fn with_offset(request: Request, offset: u64) -> Self {
				Self {
					inner: UnsafeCell::new(windows_sys::Win32::System::IO::OVERLAPPED {
						Anonymous: windows_sys::Win32::System::IO::OVERLAPPED_0 {
							Anonymous: windows_sys::Win32::System::IO::OVERLAPPED_0_0 {
								Offset: offset as u32,
								OffsetHigh: (offset >> 32) as u32,
							},
						},
						..unsafe { core::mem::zeroed() }
					}),
					request,
				}
			}

			pub const fn is_pending(&self) -> bool {
				unsafe { self.inner.get().read().Internal as i32 == windows_sys::Win32::Foundation::STATUS_PENDING }
			}

			pub fn event(&self) -> Option<sys::HANDLE> {
				let event = unsafe { self.inner.get().read().hEvent };
				match event.is_null() || event == sys::INVALID_HANDLE_VALUE {
					true => None,
					false => Some(event),
				}
			}

			pub fn add_event(&mut self, event: sys::HANDLE) { self.inner.get_mut().hEvent = event }

			pub unsafe fn from_ptr(overlapped: *mut windows_sys::Win32::System::IO::OVERLAPPED) -> *mut Self {
				overlapped.cast::<Self>()
			}

			pub const fn as_ptr(&self) -> *mut windows_sys::Win32::System::IO::OVERLAPPED { self.inner.get() as *mut _ }

			pub const unsafe fn from_raw(
				overlapped: windows_sys::Win32::System::IO::OVERLAPPED,
				request: Request,
			) -> Self {
				Self {
					inner: UnsafeCell::new(overlapped),
					request,
				}
			}
		}

		impl Debug for Overlapped {
			#[inline]
			fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
				f.debug_struct("Overlapped").field("request", &self.request).finish()
			}
		}

		// endregion: Overlapped

		trait OverlappedIo {
			fn poll_overlapped(
				self: Pin<&mut Self>,
				cx: &mut core::task::Context<'_>,
				overlapped: &mut Overlapped,
			) -> Poll<Result<usize, Error>>;
		}

		impl<T: ?Sized + OverlappedIo + Unpin> OverlappedIo for &mut T {
			fn poll_overlapped(
				mut self: Pin<&mut Self>,
				cx: &mut core::task::Context<'_>,
				overlapped: &mut Overlapped,
			) -> Poll<Result<usize, Error>> {
				Pin::new(&mut **self).poll_overlapped(cx, overlapped)
			}
		}

		pin_project! {
			#[project(!Unpin)]
			pub struct OverlappedFuture<'a, O: ?Sized> {
				io: &'a mut O,
				overlapped: Overlapped,
			}
		}

		impl<'a, R: ?Sized> OverlappedFuture<'a, R> {
			pub fn new(io: &'a mut R, request: Request) -> Self {
				Self {
					io,
					overlapped: Overlapped::new(request),
				}
			}
		}

		impl<'a, R> Future for OverlappedFuture<'a, R>
		where
			R: OverlappedIo + Unpin + ?Sized,
		{
			type Output = Result<usize, Error>;

			fn poll(self: Pin<&mut Self>, cx: &mut core::task::Context<'_>) -> Poll<Self::Output> {
				let this = self.project();
				Pin::new(this.io).poll_overlapped(cx, this.overlapped)
			}
		}

		// region: Reader

		unsafe trait OverlappedRead {}

		#[derive(Debug)]
		pub struct FileReader<'a, R: ?Sized> {
			handle: handle::BorrowedHandle<'a>,
			buffer: &'a mut [u8],
			started: bool,
			_phantom: PhantomData<&'a mut R>,
		}

		impl<'a, R> FileReader<'a, R> {
			pub fn new<Handle: ?Sized + Unpin + OverlappedRead + handle::AsHandle>(
				handle: &'a Handle,
				buffer: &'a mut [u8],
			) -> Self {
				Self {
					handle: handle.as_handle(),
					buffer,
					started: false,
					_phantom: PhantomData,
				}
			}
		}

		impl<'a, R> OverlappedIo for FileReader<'a, R>
		where
			R: ?Sized + Unpin + OverlappedRead + handle::AsHandle,
		{
			fn poll_overlapped(
				mut self: Pin<&mut Self>,
				cx: &mut core::task::Context<'_>,
				overlapped: &mut Overlapped,
			) -> Poll<Result<usize, Error>> {
				match self.started {
					false => {
						cvt(unsafe {
							windows_sys::Win32::Storage::FileSystem::ReadFile(
								self.handle.as_raw(),
								self.buffer.as_mut_ptr().cast(),
								self.buffer.len() as u32,
								ptr::null_mut(),
								overlapped.as_ptr(),
							)
						})?;

						// We don't need to set it for the error case because the overlapped can be reused if the operation fails.
						self.started = true;
						Poll::Pending
					},
					true => {
						let mut bytes_transferred = 0;
						cvt(unsafe {
							windows_sys::Win32::System::IO::GetOverlappedResult(
								self.handle.as_raw(),
								overlapped.as_ptr(),
								&mut bytes_transferred,
								sys::FALSE,
							)
						})?;
						Poll::Ready(Ok(bytes_transferred as usize))
					},
				}
			}
		}

		// endregion: Reader

		// region: Writer

		// endregion: Writer

		// A time period expressed in 100-nanosecond units.
		#[derive(Debug, Clone, Copy, PartialEq, Eq)]
		pub struct TimeSpan(i64);

		impl TimeSpan {
			// const NOW: sys::time::FILETIME = sys::time::FILETIME {
			// 	dwLowDateTime: 0,
			// 	dwHighDateTime: 0,
			// };

			const NOW: TimeSpan = TimeSpan(0);

			#[inline]
			pub const fn as_filetime(&self) -> sys::time::FILETIME {
				// sys::time::FILETIME {
				// 	dwLowDateTime: self.0 as u32,
				// 	dwHighDateTime: (self.0 >> 32) as u32,
				// }
				let ft = FILETIME64 { quad: self.0 };
				unsafe { ft.ft }
			}

			#[inline]
			pub const fn as_quad(&self) -> i64 { self.0 }
		}

		impl From<Duration> for TimeSpan {
			#[inline]
			fn from(duration: Duration) -> Self { Self(dur2filetime(duration)) }
		}

		impl From<Option<Duration>> for TimeSpan {
			#[inline]
			fn from(duration: Option<Duration>) -> Self { Self(duration.map(dur2filetime).unwrap_or(0)) }
		}

		// region: InplaceInitGuard

		#[derive(Debug)]
		struct InplaceInitGuard<T> {
			slot: NonNull<MaybeUninit<T>>,
		}

		impl<T> InplaceInitGuard<T> {
			#[inline]
			pub const unsafe fn new(slot: NonNull<MaybeUninit<T>>) -> Self { Self { slot } }

			#[inline]
			pub const fn get(&self) -> &T { unsafe { self.slot.cast::<T>().as_ref() } }

			#[inline]
			pub fn pin_mut(&mut self) -> Pin<&mut T> {
				unsafe { Pin::new_unchecked(self.slot.as_mut().assume_init_mut()) }
			}
		}

		impl<T> Deref for InplaceInitGuard<T> {
			type Target = T;

			fn deref(&self) -> &Self::Target { self.get() }
		}

		impl<T: Unpin> DerefMut for InplaceInitGuard<T> {
			#[inline]
			fn deref_mut(&mut self) -> &mut Self::Target { Pin::into_inner(self.pin_mut()) }
		}

		impl<T> Drop for InplaceInitGuard<T> {
			#[inline]
			fn drop(&mut self) {
				// unsafe { ptr::drop_in_place(self.val) };
				unsafe { self.slot.drop_in_place() };
			}
		}

		impl<T: Future> Future for InplaceInitGuard<T> {
			type Output = T::Output;

			fn poll(self: Pin<&mut Self>, cx: &mut core::task::Context<'_>) -> Poll<Self::Output> {
				Self::pin_mut(self.get_mut()).poll(cx)
			}
		}

		#[derive(Debug)]
		pub struct InplaceInitGuardRef<'a, T> {
			val: &'a mut MaybeUninit<T>,
		}

		impl<'a, T> InplaceInitGuardRef<'a, T> {
			/// # Safety
			/// This function is unsafe because it assumes that the value has been initialized and that it takes ownership of the
			/// value -> the struct is responsible for dropping it.
			#[inline]
			pub unsafe fn new(pinned_value: Pin<&'a mut MaybeUninit<T>>) -> InplaceInitGuardRef<'a, T> {
				InplaceInitGuardRef {
					val: unsafe { Pin::into_inner_unchecked(pinned_value) },
				}
			}

			#[inline]
			pub const fn get(&self) -> &T { unsafe { self.val.assume_init_ref() } }

			#[inline]
			pub fn pin_mut(&mut self) -> Pin<&mut T> { unsafe { Pin::new_unchecked(self.val.assume_init_mut()) } }
		}

		impl<T> Deref for InplaceInitGuardRef<'_, T> {
			type Target = T;

			#[inline]
			fn deref(&self) -> &Self::Target { self.get() }
		}

		impl<T: Unpin> DerefMut for InplaceInitGuardRef<'_, T> {
			#[inline]
			fn deref_mut(&mut self) -> &mut Self::Target { Pin::into_inner(self.pin_mut()) }
		}

		impl<T> Drop for InplaceInitGuardRef<'_, T> {
			#[inline]
			fn drop(&mut self) {
				// unsafe { ptr::drop_in_place(self.val) };
				unsafe { self.val.assume_init_drop() };
			}
		}

		impl<T: Future> Future for InplaceInitGuardRef<'_, T> {
			type Output = T::Output;

			fn poll(self: Pin<&mut Self>, cx: &mut core::task::Context<'_>) -> Poll<Self::Output> {
				Self::pin_mut(self.get_mut()).poll(cx)
			}
		}

		pub const fn dur2filetime(dur: Duration) -> i64 {
			const FILTIME_RATIO: u64 = 100;
			let dur = -((dur.as_nanos() as u64 / FILTIME_RATIO) as i64);
			// assert!(dur == -50000000);
			dur
		}

		// endregion: InplaceInitGuard

		#[repr(C)]
		#[derive(Clone, Copy)]
		union FILETIME64 {
			quad: i64,
			ft: sys::time::FILETIME,
		}

		// pub fn dur2filetime(dur: Duration) -> sys::time::FILETIME {
		// 	const FILTIME_RATIO: u64 = 100;
		// 	let ratio_dur = -((dur.as_nanos() as u64 / FILTIME_RATIO) as i64);
		// 	let filetime = sys::time::FILETIME {
		// 		dwLowDateTime: ratio_dur as u32,
		// 		dwHighDateTime: (ratio_dur >> 32) as u32,
		// 	};

		// 	let ratio_dur = dur.as_millis() as i64 * 10000;
		// 	let ft = FILETIME64 { quad: -ratio_dur };
		// 	let ratio_dur = unsafe { ft.quad };

		// 	assert!(filetime == unsafe { ft.ft });

		// 	filetime
		// }

		pub fn dur2timeout(dur: Option<Duration>) -> u32 {
			const INFINITE: u32 = u32::MAX;
			// Note that a duration is a (u64, u32) (seconds, nanoseconds) pair, and the
			// timeouts in windows APIs are typically u32 milliseconds. To translate, we
			// have two pieces to take care of:
			//
			// * Nanosecond precision is rounded up
			// * Greater than u32::MAX milliseconds (50 days) is rounded up to INFINITE
			//   (never time out).
			let Some(dur) = dur else { return INFINITE };

			dur.as_secs()
				.checked_mul(1000)
				.and_then(|ms| ms.checked_add((dur.subsec_nanos() as u64) / 1_000_000))
				.and_then(|ms| ms.checked_add(if dur.subsec_nanos() % 1_000_000 > 0 { 1 } else { 0 }))
				.map(|ms| if ms > u32::MAX as u64 { INFINITE } else { ms as u32 })
				.unwrap_or(INFINITE)
		}

		mod task {
			use core::sync::atomic::AtomicUsize;
			use saga_core::{
				alloc::Layout,
				cell::UnsafeCell,
				future::Future,
				marker::PhantomData,
				ptr::NonNull,
				task::RawWaker,
			};

			mod cache_padded {
				use saga_core::{
					fmt,
					ops::{Deref, DerefMut},
				};

				/// Pads and aligns a value to the length of a cache line.
				///
				/// In concurrent programming, sometimes it is desirable to make sure commonly accessed pieces of
				/// data are not placed into the same cache line. Updating an atomic value invalidates the whole
				/// cache line it belongs to, which makes the next access to the same cache line slower for other
				/// CPU cores. Use `CachePadded` to ensure updating one piece of data doesn't invalidate other
				/// cached data.
				///
				/// # Size and alignment
				///
				/// Cache lines are assumed to be N bytes long, depending on the architecture:
				///
				/// * On x86-64, aarch64, and powerpc64, N = 128.
				/// * On arm, mips, mips64, sparc, and hexagon, N = 32.
				/// * On all others, N = 64.
				///
				/// Note that N is just a reasonable guess and is not guaranteed to match the actual cache line
				/// length of the machine the program is running on. On modern Intel architectures, spatial
				/// prefetcher is pulling pairs of 64-byte cache lines at a time, so we pessimistically assume that
				/// cache lines are 128 bytes long.
				///
				/// The size of `CachePadded<T>` is the smallest multiple of N bytes large enough to accommodate
				/// a value of type `T`.
				///
				/// The alignment of `CachePadded<T>` is the maximum of N bytes and the alignment of `T`.
				///
				/// # Examples
				///
				/// Alignment and padding:
				///
				/// ```
				/// use crossbeam_utils::CachePadded;
				///
				/// let array = [CachePadded::new(1i8), CachePadded::new(2i8)];
				/// let addr1 = &*array[0] as *const i8 as usize;
				/// let addr2 = &*array[1] as *const i8 as usize;
				///
				/// assert!(addr2 - addr1 >= 32);
				/// assert_eq!(addr1 % 32, 0);
				/// assert_eq!(addr2 % 32, 0);
				/// ```
				///
				/// When building a concurrent queue with a head and a tail index, it is wise to place them in
				/// different cache lines so that concurrent threads pushing and popping elements don't invalidate
				/// each other's cache lines:
				///
				/// ```
				/// use crossbeam_utils::CachePadded;
				/// use std::sync::atomic::AtomicUsize;
				///
				/// struct Queue<T> {
				///     head: CachePadded<AtomicUsize>,
				///     tail: CachePadded<AtomicUsize>,
				///     buffer: *mut T,
				/// }
				/// ```
				#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
				// Starting from Intel's Sandy Bridge, spatial prefetcher is now pulling pairs of 64-byte cache
				// lines at a time, so we have to align to 128 bytes rather than 64.
				//
				// Sources:
				// - https://www.intel.com/content/dam/www/public/us/en/documents/manuals/64-ia-32-architectures-optimization-manual.pdf
				// - https://github.com/facebook/folly/blob/1b5288e6eea6df074758f877c849b6e73bbb9fbb/folly/lang/Align.h#L107
				//
				// ARM's big.LITTLE architecture has asymmetric cores and "big" cores have 128-byte cache line size.
				//
				// Sources:
				// - https://www.mono-project.com/news/2016/09/12/arm64-icache/
				//
				// powerpc64 has 128-byte cache line size.
				//
				// Sources:
				// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_ppc64x.go#L9
				// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/powerpc/include/asm/cache.h#L26
				#[cfg_attr(
					any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "powerpc64",),
					repr(align(128))
				)]
				// arm, mips, mips64, sparc, and hexagon have 32-byte cache line size.
				//
				// Sources:
				// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_arm.go#L7
				// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_mips.go#L7
				// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_mipsle.go#L7
				// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_mips64x.go#L9
				// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/sparc/include/asm/cache.h#L17
				// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/hexagon/include/asm/cache.h#L12
				#[cfg_attr(
					any(
						target_arch = "arm",
						target_arch = "mips",
						target_arch = "mips32r6",
						target_arch = "mips64",
						target_arch = "mips64r6",
						target_arch = "sparc",
						target_arch = "hexagon",
					),
					repr(align(32))
				)]
				// x86, wasm, riscv, and sparc64 have 64-byte cache line size.
				//
				// Sources:
				// - https://github.com/golang/go/blob/dda2991c2ea0c5914714469c4defc2562a907230/src/internal/cpu/cpu_x86.go#L9
				// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_wasm.go#L7
				// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/riscv/include/asm/cache.h#L10
				// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/sparc/include/asm/cache.h#L19
				//
				// All others are assumed to have 64-byte cache line size.
				#[cfg_attr(
					not(any(
						target_arch = "x86_64",
						target_arch = "aarch64",
						target_arch = "powerpc64",
						target_arch = "arm",
						target_arch = "mips",
						target_arch = "mips32r6",
						target_arch = "mips64",
						target_arch = "mips64r6",
						target_arch = "sparc",
						target_arch = "hexagon",
					)),
					repr(align(64))
				)]
				pub struct CachePadded<T> {
					value: T,
				}

				unsafe impl<T: Send> Send for CachePadded<T> {}
				unsafe impl<T: Sync> Sync for CachePadded<T> {}

				impl<T> CachePadded<T> {
					/// Pads and aligns a value to the length of a cache line.
					///
					/// # Examples
					///
					/// ```
					/// let padded_value = CachePadded::new(1);
					/// ```
					pub const fn new(t: T) -> CachePadded<T> { CachePadded::<T> { value: t } }

					/// Returns the inner value.
					///
					/// # Examples
					///
					/// ```
					/// let padded_value = CachePadded::new(7);
					/// let value = padded_value.into_inner();
					/// assert_eq!(value, 7);
					/// ```
					pub fn into_inner(self) -> T { self.value }
				}

				impl<T> Deref for CachePadded<T> {
					type Target = T;

					fn deref(&self) -> &T { &self.value }
				}

				impl<T> DerefMut for CachePadded<T> {
					fn deref_mut(&mut self) -> &mut T { &mut self.value }
				}

				impl<T: fmt::Debug> fmt::Debug for CachePadded<T> {
					fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
						f.debug_struct("CachePadded").field("value", &self.value).finish()
					}
				}

				impl<T> From<T> for CachePadded<T> {
					fn from(t: T) -> Self { CachePadded::new(t) }
				}

				impl<T: fmt::Display> fmt::Display for CachePadded<T> {
					fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.value, f) }
				}
			}

			// # This struct should be cache padded to avoid false sharing. The cache padding rules are copied
			// from crossbeam-utils/src/cache_padded.rs. Old/Discontinued Architectures have been removed.
			//
			// Starting from Intel's Sandy Bridge, spatial prefetcher is now pulling pairs of 64-byte cache
			// lines at a time, so we have to align to 128 bytes rather than 64.
			//
			// Sources:
			// - https://www.intel.com/content/dam/www/public/us/en/documents/manuals/64-ia-32-architectures-optimization-manual.pdf
			// - https://github.com/facebook/folly/blob/1b5288e6eea6df074758f877c849b6e73bbb9fbb/folly/lang/Align.h#L107
			//
			// ARM's big.LITTLE architecture has asymmetric cores and "big" cores have 128-byte cache line size.
			//
			// Sources:
			// - https://www.mono-project.com/news/2016/09/12/arm64-icache/
			//
			// powerpc64 has 128-byte cache line size.
			//
			// Sources:
			// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_ppc64x.go#L9
			#[cfg_attr(
				any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "powerpc64",),
				repr(align(128))
			)]
			// arm, mips, mips64, sparc, and hexagon have 32-byte cache line size.
			//
			// Sources:
			// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_arm.go#L7
			// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_mips.go#L7
			// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_mipsle.go#L7
			// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_mips64x.go#L9
			// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/hexagon/include/asm/cache.h#L12
			#[cfg_attr(
				any(
					target_arch = "arm",
					target_arch = "mips",
					target_arch = "mips64",
					target_arch = "hexagon",
				),
				repr(align(32))
			)]
			// x86, riscv, wasm, and sparc64 have 64-byte cache line size.
			//
			// Sources:
			// - https://github.com/golang/go/blob/dda2991c2ea0c5914714469c4defc2562a907230/src/internal/cpu/cpu_x86.go#L9
			// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_wasm.go#L7
			// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/sparc/include/asm/cache.h#L19
			// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/riscv/include/asm/cache.h#L10
			//
			// All others are assumed to have 64-byte cache line size.
			#[cfg_attr(
				not(any(
					target_arch = "x86_64",
					target_arch = "aarch64",
					target_arch = "powerpc64",
					target_arch = "arm",
					target_arch = "mips",
					target_arch = "mips64",
					target_arch = "hexagon",
				)),
				repr(align(64))
			)]
			#[repr(C)]
			pub(super) struct Cell<T: Future, S> {
				/// Hot task state data
				pub(super) header: Header,

				/// Either the future or output, depending on the execution stage.
				pub(super) core: Core<T, S>,

				/// Cold data
				pub(super) trailer: Trailer,
			}

			pub struct Header {
				pub(crate) state: AtomicUsize,
				/// The task's vtable.
				pub(crate) vtable: &'static TaskVTable,
				// / Metadata associated with the task.
				// /
				// / This metadata may be provided to the user.
				// pub(crate) metadata: M,
			}

			pub struct Core<T: Future, S> {
				/// The schedule function.
				pub(crate) schedule: S,

				/// The future to poll or output of the task.
				pub(crate) stage: UnsafeCell<Stage<T>>,
			}

			pub enum Stage<T: Future> {
				Running(T),
				Complete(Result<T::Output, Panic>),
				Consumed,
			}

			pub struct Trailer {
				/// The task's ref count.
				pub(crate) ref_count: core::sync::atomic::AtomicUsize,
			}

			#[cfg(feature = "std")]
			pub(crate) type Panic = std::boxed::Box<dyn core::any::Any + Send + 'static>;

			#[cfg(not(feature = "std"))]
			pub(crate) type Panic = core::convert::Infallible;

			/// An owned handle to the task, tracked by ref count.
			#[repr(transparent)]
			pub(crate) struct Task<S: 'static> {
				raw: RawTask,
				_p: PhantomData<S>,
			}

			impl<S: 'static> Task<S> {
				pub const fn new(raw: RawTask) -> Self { Self { raw, _p: PhantomData } }
			}

			unsafe impl<S> Send for Task<S> {}
			unsafe impl<S> Sync for Task<S> {}

			#[derive(Debug, Clone, Copy, PartialEq, Eq)]
			pub struct AllocError;

			pub trait TaskAllocator {
				fn alloc(&mut self, layout: Layout) -> Result<NonNull<RawTask>, AllocError>;
				unsafe fn dealloc(&mut self, task: NonNull<RawTask>, layout: Layout);
			}

			/// A raw task handle.
			pub struct RawTask {
				// header: *const Header<M>,
				// schedule: *const S,
				// future: *mut F,
				// output: *mut Result<T, Panic>,
			}

			impl RawTask {
				pub fn allocate<'a, F, T>(
					future: F,
					alloc: &mut impl TaskAllocator,
				) -> Result<NonNull<Self>, AllocError>
				where
					F: Future<Output = T> + 'a,
				{
					unsafe {
						// Allocate enough space for the entire task.
						let ptr = alloc.alloc(Layout::new::<F>())?;
						ptr.write(Self {});

						// let raw = Self::from_ptr(ptr.as_ptr());
					}
					todo!("allocate task");
				}

				/// Creates a `RawTask` from a raw task pointer.
				#[inline]
				pub(crate) fn from_ptr(ptr: *const ()) -> Self {
					// let task_layout = Self::task_layout();
					let p = ptr as *const u8;

					// unsafe {
					// 	Self {
					// 		header: p as *const Header<M>,
					// 		schedule: p.add(task_layout.offset_s) as *const S,
					// 		future: p.add(task_layout.offset_f) as *mut F,
					// 		output: p.add(task_layout.offset_r) as *mut Result<T, Panic>,
					// 	}
					// }

					todo!("create raw task from ptr")
				}
			}

			/// The vtable for a task.
			pub(crate) struct TaskVTable {
				/// Drops the future inside the task.
				pub(crate) drop_future: unsafe fn(*const ()),

				/// Returns a pointer to the output stored after completion.
				pub(crate) get_output: unsafe fn(*const ()) -> *const (),

				/// Drops the task reference (`Runnable` or `Waker`).
				pub(crate) drop_ref: unsafe fn(ptr: *const ()),

				/// Destroys the task.
				pub(crate) destroy: unsafe fn(*const ()),

				/// Runs the task.
				pub(crate) run: unsafe fn(*const ()) -> bool,

				/// Creates a new waker associated with the task.
				pub(crate) clone_waker: unsafe fn(ptr: *const ()) -> RawWaker,

				/// The memory layout of the task. This information enables
				/// debuggers to decode raw task memory blobs. Do not remove
				/// the field, even if it appears to be unused.
				#[allow(unused)]
				pub(crate) layout_info: &'static TaskLayout,
			}

			/// Memory layout of a task.
			///
			/// This struct contains the following information:
			///
			/// 1. How to allocate and deallocate the task.
			/// 2. How to access the fields inside the task.
			#[derive(Clone, Copy)]
			pub(crate) struct TaskLayout {
				/// Memory layout of the whole task.
				pub(crate) layout: Layout,

				/// Offset into the task at which the schedule function is stored.
				pub(crate) offset_s: usize,

				/// Offset into the task at which the future is stored.
				pub(crate) offset_f: usize,

				/// Offset into the task at which the output is stored.
				pub(crate) offset_r: usize,
			}
		}

		#[cfg(test)]
		mod test {
			use super::*;

			use saga_core::{
				alloc::Layout,
				future,
				marker::PhantomPinned,
				mem,
				num::{NonZeroU8, NonZeroUsize},
				ops::{Deref, DerefMut, RangeBounds},
				pin::pin,
				sync::atomic::AtomicUsize,
				task::{Context, RawWaker, RawWakerVTable, Waker},
				u8,
			};

			use std::{
				collections::{LinkedList, VecDeque},
				sync::{Condvar, Mutex},
			};

			use saga_core::num::{NonMax, NonMaxU8};
			use sys::sync::CreateEventA;

			#[derive(Debug, Clone, Copy, PartialEq, Eq)]
			struct AllocError;

			type BucketAtomic = AtomicU8;
			const INDEX_SENTINEL: u8 = u8::MAX;

			struct Bucket {
				arena: NonNull<[u8]>,
				task_size: usize,
				current: BucketAtomic,
				free_index: BucketAtomic,
			}

			impl Bucket {
				pub fn new(bucket_size: u8, task_size: usize) -> Result<Self, AllocError> {
					let layout =
						Layout::from_size_align(bucket_size as usize * task_size, Layout::new::<u8>().align()).unwrap();
					let tasks_arena = NonNull::new(unsafe { std::alloc::alloc(layout) }).ok_or(AllocError)?;
					Ok(Self {
						arena: NonNull::slice_from_raw_parts(tasks_arena, bucket_size as usize * task_size),
						task_size,
						current: BucketAtomic::new(0),
						free_index: BucketAtomic::new(INDEX_SENTINEL),
					})
				}

				#[inline]
				pub const fn bucket_size(&self) -> usize { self.arena.len() / self.task_size }

				#[inline]
				pub const fn task_size(&self) -> usize { self.task_size }

				#[inline]
				pub fn is_full(&self) -> bool { self.current.load(Ordering::Relaxed) as usize == self.bucket_size() }

				pub fn alloc(&self, layout: Layout) -> Result<NonNull<task::RawTask>, task::AllocError> {
					if layout.size() > self.task_size {
						return Err(task::AllocError);
					}

					let free_index = self.free_index.load(Ordering::Acquire);

					let mut next_index = INDEX_SENTINEL;
					if free_index != INDEX_SENTINEL {
						next_index =
							unsafe { self.arena.cast::<u8>().add(free_index as usize * self.task_size).read() };
						loop {
							match self.free_index.compare_exchange_weak(
								free_index,
								next_index,
								Ordering::AcqRel,
								Ordering::Relaxed,
							) {
								Ok(_) => break,
								Err(current) => {
									// TODO: Write the current value
									todo!()
								},
							}
						}
					}

					// I think we only need `Release` because we don't care about the load order since we just want a correct index.
					// Any ordering guarantees that we never get an invalid value. The `Release` for the store is important
					// for checking if the bucket is full.
					let index = self.current.fetch_add(1, Ordering::Release);
					let index = NonMax::<u8>::new(index as u8).expect("Max Allocations exceeded").get() as usize;

					let allocation = NonNull::slice_from_raw_parts(
						unsafe { self.arena.cast::<u8>().add(index * self.task_size) },
						self.task_size,
					)
					.cast::<task::RawTask>();

					unsafe { allocation.write(task::RawTask {}) };

					Ok(allocation)
				}

				pub fn dealloc(&self, task: NonNull<task::RawTask>) {
					let index = (unsafe { task.as_ptr().sub(self.arena.cast::<u8>().as_ptr() as usize) as usize })
						/ self.task_size;

					let next_index = self.free_index.swap(index as u8, Ordering::AcqRel);

					unsafe { task.cast::<u8>().write(next_index) }
				}

				#[inline]
				fn arena(&self) -> &[u8] { unsafe { self.arena.as_ref() } }

				#[inline]
				fn arena_mut(&mut self) -> &mut [u8] { unsafe { self.arena.as_mut() } }
			}

			impl Drop for Bucket {
				fn drop(&mut self) {
					let layout = Layout::from_size_align(self.arena.len(), Layout::new::<u8>().align()).unwrap();
					unsafe { std::alloc::dealloc(self.arena.cast::<u8>().as_ptr(), layout) }
				}
			}

			struct TaskAllocator {
				// each task either contains a future inlined in the task itself, or a pointer to a heap-allocated future.
				buckets: Vec<Bucket>,            // 128kb per bucket
				large_task_buckets: Vec<Bucket>, // 512kb per bucket
				secondary_future_alloc: Vec<u8>,
				// secondary_future_alloc_vec_parts: (NonNull<u8>, usize, usize),
			}

			unsafe impl Sync for TaskAllocator {}

			impl TaskAllocator {
				pub fn new() -> Result<Self, AllocError> {
					Ok(Self {
						buckets: vec![Bucket::new(128, TASK_SIZE)?],
						large_task_buckets: vec![Bucket::new(32, LARGE_TASK_SIZE)?],
						secondary_future_alloc: Vec::new(),
						// secondary_future_alloc_vec_parts: (
						// 	unsafe { NonNull::new_unchecked(Vec::new().as_ptr().cast_mut()) },
						// 	0,
						// 	0,
						// ),
					})
				}

				// pub fn secondary_future_alloc(&mut self) -> ManuallyDrop<Vec<u8>> {
				// 	let (ptr, len, cap) = self.secondary_future_alloc_vec_parts;
				// 	ManuallyDrop::new(unsafe { Vec::from_raw_parts(ptr.as_ptr(), len, cap) })
				// }

				#[inline]
				fn create_bucket() -> Result<Bucket, AllocError> { Bucket::new(128, TASK_SIZE) }

				#[inline]
				fn create_large_bucket() -> Result<Bucket, AllocError> { Bucket::new(32, LARGE_TASK_SIZE) }
			}

			const KIB: usize = 1024;

			const TASKS_BUCKET_SIZE: usize = 128;
			const LARGE_TASKS_BUCKET_SIZE: usize = 512;

			const TASK_SIZE: usize = 64 * KIB;
			const LARGE_TASK_SIZE: usize = 512 * KIB;

			impl task::TaskAllocator for TaskAllocator {
				fn alloc(&mut self, layout: Layout) -> Result<NonNull<task::RawTask>, task::AllocError> {
					let task = task::RawTask {};
					let ptr = NonNull::from(&task);

					let (buckets, bucket_creater): (_, fn() -> Result<Bucket, AllocError>) = match layout.size() {
						size if size <= TASK_SIZE => (&mut self.buckets, Self::create_bucket),
						size if size > TASK_SIZE && size <= LARGE_TASK_SIZE => {
							(&mut self.large_task_buckets, Self::create_large_bucket)
						},
						_ => {
							todo!()
						},
					};

					// This is safe because we always have at least one bucket.
					let mut current_bucket = unsafe { buckets.last_mut().unwrap_unchecked() };
					if current_bucket.is_full() {
						buckets.push(bucket_creater().map_err(|_| task::AllocError)?);
						current_bucket = unsafe { buckets.last_mut().unwrap_unchecked() };
					}

					current_bucket.alloc(layout)
				}

				unsafe fn dealloc(&mut self, task: NonNull<task::RawTask>, layout: Layout) {
					todo!("dealloc task");
					// let bucket = &mut self.buckets[task.bucket as usize];
					// bucket.swap_remove(unsafe { task.as_ref().index } as usize);
				}
			}

			pub struct Handle<T> {
				bucket: u32,
				index: u32,
				_marker: PhantomData<T>,
			}

			// region: AllocGuard

			struct AllocGuard<'a, T: ?Sized> {
				task: NonNull<T>,
				alloc: &'a TaskAllocator,
				_pin: PhantomPinned,
			}

			impl<'a, T: ?Sized> AllocGuard<'a, T> {
				const fn new(task: NonNull<T>, alloc: &'a TaskAllocator) -> Self {
					Self {
						task,
						alloc,
						_pin: PhantomPinned,
					}
				}

				pub fn task(mut self: Pin<&mut Self>) -> Pin<&mut T> {
					// SAFETY: The task is pinned and we are not moving it.
					unsafe { self.map_unchecked_mut(|me| me.task.as_mut()) }
				}
			}

			impl<T: ?Sized> Deref for AllocGuard<'_, T> {
				type Target = T;

				fn deref(&self) -> &Self::Target { unsafe { self.task.as_ref() } }
			}

			impl<T: ?Sized> DerefMut for AllocGuard<'_, T> {
				fn deref_mut(&mut self) -> &mut Self::Target { unsafe { self.task.as_mut() } }
			}

			impl<T: ?Sized + Future> Future for AllocGuard<'_, T> {
				type Output = T::Output;

				fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
					unsafe { self.map_unchecked_mut(|me| me.task.as_mut()) }.poll(cx)
				}
			}

			impl<T: ?Sized> Drop for AllocGuard<'_, T> {
				fn drop(&mut self) {
					// let mut tasks = self.alloc.tasks.lock().unwrap();
					// let index = tasks.iter().position(|task| task as *const _ == self.task.as_ptr());
					// if let Some(index) = index {
					// 	tasks.remove(index);
					// }
				}
			}

			// endregion: AllocGuard

			struct TaskQueue {
				alloc: Mutex<TaskAllocator>,
				ready_tasks: VecDeque<task::RawTask>,
				// At first I wanted to reorder the tasks based on their readiness, but that's not possible since most futures are `!Unpin`.
				// We could differenciate between `Unpin` and `!Unpin` future but that would increase the API surface and deviate from other available async runtimes.
				// So instead, I'll just use a simple FIFO queue.
				// ready_count: AtomicUsize,
			}

			struct BackgroundDispatcher<'a> {
				pool: Threadpool<'a>,
				task_queue: &'a TaskQueue,
			}

			impl<'a> BackgroundDispatcher<'a> {
				pub fn spawn<'b, F>(&self, future: F) -> task::Task<F::Output>
				where
					F: Future + Send + 'b,
				{
					unsafe { self.spawn_unchecked(future) }
				}

				pub unsafe fn spawn_unchecked<'b, F>(&self, future: F) -> task::Task<F::Output>
				where
					F: Future + 'b,
				{
					// Allocate large futures on the heap.
					let ptr = if mem::size_of::<F>() >= 2048 {
						let future = async {
							let mut alloc = self.task_queue.alloc.lock().unwrap();
							let start = alloc.secondary_future_alloc.len();
							alloc.secondary_future_alloc.extend_from_slice(unsafe {
								core::slice::from_raw_parts(
									core::ptr::from_ref(&future).cast::<u8>(),
									mem::size_of::<F>(),
								)
							});

							AllocGuard::new(
								unsafe { NonNull::new_unchecked(alloc.secondary_future_alloc.as_mut_ptr()).add(start) }
									.cast::<F>(),
								&alloc,
							)
							.await
						};

						let mut alloc = self.task_queue.alloc.lock().unwrap();
						task::RawTask::allocate::<_, F::Output>(future, &mut *alloc)
					} else {
						let mut alloc = self.task_queue.alloc.lock().unwrap();
						task::RawTask::allocate::<F, F::Output>(future, &mut *alloc)
					};

					let task = task::Task::new(todo!());

					task
				}
			}

			struct MainDispatcher<'a> {
				controller: ::windows::System::DispatcherQueueController,
				queue: ::windows::System::DispatcherQueue,
				_marker: PhantomData<&'a ()>,
			}

			struct Dispatcher<'a> {
				// main: MainDispatcher<'a>,
				// background: BackgroundDispatcher<'a>,
				_marker: PhantomData<&'a ()>,
			}

			impl<'a> Dispatcher<'a> {
				pub fn main() -> &'a MainDispatcher<'a> { todo!() }

				pub fn background() -> &'a BackgroundDispatcher<'a> { todo!() }
			}

			fn create_runner<'a>(
				cb: impl FnOnce() + Send + 'a,
				queue: &'a (Mutex<u64>, Condvar),
			) -> impl FnOnce() + Send + 'a {
				let (lock, cvar) = queue;

				{
					let mut count = lock.lock().unwrap();
					*count += 1;
				}

				fn run(cb: impl FnOnce() + Send, queue: &(Mutex<u64>, Condvar)) {
					cb();

					let (lock, cvar) = queue;
					let mut count = lock.lock().unwrap();
					*count -= 1;
					cvar.notify_one();
				}

				|| run(cb, queue)
			}

			#[test]
			fn test() {
				use std::io::Write;

				let event = sync::Event::new().unwrap();
				let main_thread = std::thread::current();
				let waker =
					unsafe { Waker::from_raw(RawWaker::new(ptr::from_ref(&main_thread).cast(), THREAD_WAKER_VTABLE)) };
				// let waker = unsafe { Waker::from_raw(RawWaker::new(ptr::from_ref(&event).cast(), EVENT_WAKER_VTABLE)) };

				let pair = (Mutex::new(0u64), Condvar::new());

				let mut x1 = 5;
				let mut cb1 = pin!(ManuallyDrop::new(create_runner(
					|| {
						x1 += 1;
						let mut stdout = std::io::stdout().lock();
						writeln!(stdout, "callback 1: {}", x1);
					},
					&pair,
				)));
				// let mut cb1 = Pin::new(&mut cb1);

				let mut x2 = 6;
				let mut cb2 = pin!(ManuallyDrop::new(create_runner(
					|| {
						x2 += 1;
						let mut stdout = std::io::stdout().lock();
						writeln!(stdout, "callback 2: {}", x2);
					},
					&pair,
				)));
				// let mut cb2 = Pin::new(&mut cb2);

				let mut pool = Threadpool::builer()
					.threads(std::thread::available_parallelism().unwrap().get() as _)
					.build()
					.unwrap();

				let mut queue = TaskQueue {
					alloc: Mutex::new(TaskAllocator::new().unwrap()),
					ready_tasks: VecDeque::new(),
				};

				async fn work<T: Send + 'static, F: FnOnce() -> T + Send + Sync>(
					work: F,
					env: Option<&Environment>,
				) -> T {
					let mut slot = pin!(MaybeUninit::uninit());
					let res = unsafe { pool::Worker::new_in_place_uninit(slot.as_mut(), work, env).unwrap() }.await;
					unsafe { slot.get_unchecked_mut().assume_init_drop() };
					res
				}

				let mut task_queue = Vec::<Pin<&mut (dyn Future<Output = ()> + Send)>>::new();

				let mut sleep = sleep(Duration::from_secs(10), pool.env.as_ref());
				let mut wait = wait(&event, pool.env.as_ref());
				let mut test_work = work(|| println!("test"), pool.env.as_ref());

				// let wrapped_task = pin!(async {
				// 	unsafe { Pin::new_unchecked(&mut sleep) }.await;
				// });
				// task_queue.push(wrapped_task);
				let wrapped_task = pin!(async {
					unsafe { Pin::new_unchecked(&mut wait) }.await;
				});
				task_queue.push(wrapped_task);

				loop {
					let mut cx = Context::from_waker(&waker);
					task_queue.retain_mut(|task| match task.as_mut().poll(&mut cx) {
						Poll::Pending => true,
						Poll::Ready(_) => false,
					});

					if task_queue.is_empty() {
						break;
					}

					println!("parking...");
					std::thread::park();

					// match unsafe { Pin::new_unchecked(&mut sleep) }.poll(&mut Context::from_waker(&waker)) {
					// 	Poll::Pending => {
					// 		println!("parking...");
					// 		// std::thread::park();
					// 		unsafe { sys::sync::WaitForSingleObject(event.as_raw(), sys::INFINITE) };
					// 	},
					// 	Poll::Ready(_) => break,
					// }
				}

				println!("woken up");

				unsafe { pool.try_submit_callback(cb1.as_mut()) }.unwrap();
				unsafe { pool.try_submit_callback(cb2.as_mut()) }.unwrap();

				let (lock, cvar) = &pair;
				let mut count = lock.lock().unwrap();
				while *count > 0 {
					println!("waiting...");
					count = cvar.wait(count).unwrap();
				}

				// unsafe {
				// 	let controller = ::windows::Win32::System::WinRT::CreateDispatcherQueueController(
				// 		::windows::Win32::System::WinRT::DispatcherQueueOptions {
				// 			dwSize: size_of::<::windows::Win32::System::WinRT::DispatcherQueueOptions>() as u32,
				// 			threadType:
				// 				::windows::Win32::System::WinRT::DISPATCHERQUEUE_THREAD_TYPE::DQTYPE_THREAD_CURRENT,
				// 			apartmentType:
				// 				::windows::Win32::System::WinRT::DISPATCHERQUEUE_THREAD_APARTMENTTYPE::DQTAT_COM_NONE,
				// 		},
				// 	)
				// 	.unwrap();
				// }
			}

			const THREAD_WAKER_VTABLE: &RawWakerVTable = &RawWakerVTable::new(
				|data| {
					println!("Waker: cloning...");
					unsafe { RawWaker::new(data, THREAD_WAKER_VTABLE) }
				},
				|data| {
					println!("Waker: waking up");
					unsafe { data.cast::<std::thread::Thread>().as_ref().unwrap().unpark() };
				},
				|data| {
					println!("Waker: waking up by ref");
					unsafe { data.cast::<std::thread::Thread>().as_ref().unwrap().unpark() };
				},
				|data| {
					println!("Waker: dropping...");
				},
			);

			const EVENT_WAKER_VTABLE: &RawWakerVTable = &RawWakerVTable::new(
				|data| {
					println!("Waker: cloning...");
					unsafe { RawWaker::new(data, &EVENT_WAKER_VTABLE) }
				},
				|data| {
					println!("Waker: waking up");
					unsafe {
						sys::sync::SetEvent(data.cast::<handle::Handle>().as_ref().unwrap().as_raw());
					};
				},
				|data| {
					println!("Waker: waking up by ref");
					unsafe {
						sys::sync::SetEvent(data.cast::<handle::Handle>().as_ref().unwrap().as_raw());
					};
				},
				|data| {
					println!("Waker: dropping...");
				},
			);
		}
	}
}

pub mod memory {
	use super::*;

	pub struct MemoryResourceNotification {
		handle: handle::Handle,
	}

	impl MemoryResourceNotification {
		pub fn new(notification_type: MemoryResourceNotificationType) -> Result<Self, Error> {
			// unsafe { ::windows::Win32::System::Memory::CreateMemoryResourceNotification(notification_type) }
			todo!("call sys::CreateMemoryResourceNotification")
		}

		pub fn query(&self) -> Result<bool, Error> {
			// let mut state = 0;
			// match unsafe { ::windows::Win32::System::Memory::QueryMemoryResourceNotification(self.handle.as_raw(), &mut state) } {
			// 	0 => Err(Error::last_os_error()),
			// 	_ => Ok(state == sys::TRUE),
			// }
			todo!("call sys::QueryMemoryResourceNotification")
		}
	}

	pub enum MemoryResourceNotificationType {
		LowMemory,
		HighMemory,
	}
}

pub mod winuser {
	use super::*;

	use sync::Timeout;

	pub fn msg_wait_for_multiple_objects(
		handles: &[&handle::Handle],
		wait_all: bool,
		timeout: impl Into<Timeout>,
		wake_mask: u32,
	) -> u32 {
		todo!("call winuser::MsgWaitForMultipleObjects")
	}
}
