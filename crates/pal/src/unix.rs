use saga_core::{cell::UnsafeCell, marker::PhantomPinned, pin::Pin, time::Duration};

use super::*;

pub use super::sys::unix as sys;

pub fn errno() -> c_int { sys::errno() }

pub unsafe fn mmap(
	ptr: Option<NonNull<u8>>,
	len: usize,
	protection: u32,
	flags: u32,
	file_descriptor: i32,
	offset: u64,
) -> Result<NonNull<[u8]>, MMapError> {
	#[cfg(unix)]
	{
		let res = unsafe {
			sys::mman::mmap(
				ptr.map(|ptr| ptr.as_ptr().cast()).unwrap_or(ptr::null_mut()),
				len,
				protection as i32,
				flags as i32,
				file_descriptor,
				offset as i64,
			)
		};
		match res == sys::MAP_FAILED {
			true => Err(MMapError::from(res as i32)),
			false => Ok(unsafe { NonNull::new_unchecked(core::slice::from_raw_parts_mut(res as *mut u8, len)) }),
		}
	}

	#[cfg(not(unix))]
	{
		let _ = (ptr, len, protection, flags, file_descriptor, offset);
		unreachable!("unix API called on non-unix platform")
	}
}

pub unsafe fn munmap(address: NonNull<[u8]>) -> Result<(), Error> {
	#[cfg(unix)]
	{
		let res = unsafe { sys::mman::munmap(address.as_ptr().cast(), address.len()) };
		match res == sys::UNMAP_FAILED {
			true => Err(Error::last_os_error()),
			false => Ok(()),
		}
	}

	#[cfg(not(unix))]
	{
		let _ = address;
		unreachable!("unix API called on non-unix platform")
	}
}

/// The Operating System returned an undocumented error code.
///
/// This error is in theory not possible, but it would be better
/// to handle this error than to invoke undefined behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnexpectedError {
	pub code: c_int,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MMapError {
	// A file descriptor refers to a non-regular file. Or a file mapping was requested, but the file descriptor is not open for reading. Or MAP.SHARED was requested and PROT_WRITE is set, but the file descriptor is not open in RDWR mode. Or PROT_WRITE is set, but the file is append-only.
	AccessDenied,

	LockedMemoryLimitExceeded,
	// The underlying filesystem of the specified file does not support memory mapping.
	MemoryMappingNotSupported,

	OutOfMemory,
	// The prot argument asks for PROT_EXEC but the mapped area belongs to a file on a filesystem that was mounted no-exec.
	PermissionDenied,

	ProcessFdQuotaExceeded,
	SystemFdQuotaExceeded,
	// The Operating System returned an undocumented error code.
	// This error is in theory not possible, but it would be better to handle this error than to invoke undefined behavior.
	// When this error code is observed, it usually means the Zig Standard Library needs a small patch to add the error code to the error set for the respective function.
	Unexpected(UnexpectedError),
}

impl From<c_int> for MMapError {
	fn from(code: c_int) -> Self {
		match code {
			sys::EACCES => MMapError::AccessDenied,
			sys::EAGAIN => MMapError::LockedMemoryLimitExceeded,
			sys::EEXIST => MMapError::MemoryMappingNotSupported,
			sys::ENOMEM => MMapError::OutOfMemory,
			sys::EPERM => MMapError::PermissionDenied,
			sys::EPROCMAX => MMapError::ProcessFdQuotaExceeded,
			sys::ENFILE => MMapError::SystemFdQuotaExceeded,
			_ => MMapError::Unexpected(UnexpectedError { code }),
		}
	}
}

pub mod sync {
	use saga_core::ffi::{CStr, c_long};

	use super::*;

	const SEMAPHORE_NOT_SHARED: i32 = 0;
	const SEMAPHORE_SHARED: i32 = 1;

	pub struct SemaphoreInner {
		semaphore: UnsafeCell<sys::semaphore::sem_t>,
		_pin: PhantomPinned,
	}

	pub struct Semaphore {
		semaphore: UnsafeCell<sys::semaphore::sem_t>,
		_pin: PhantomPinned,
	}

	unsafe impl Send for Semaphore {}
	unsafe impl Sync for Semaphore {}

	impl Semaphore {
		pub unsafe fn new_in_place(this: NonNull<Self>, count: usize, _max: usize) -> Result<(), SemaphoreInitError> {
			let result = unsafe {
				sys::semaphore::sem_init((*this.as_ptr()).semaphore.get(), SEMAPHORE_NOT_SHARED, count as u32)
			};
			match result {
				0 => Ok(()),
				_ => Err(SemaphoreInitError),
			}
		}

		pub fn acquire(self: Pin<&Self>) -> bool { unsafe { sys::semaphore::sem_wait(self.semaphore.get()) == 0 } }

		pub fn acquire_for(self: Pin<&Self>, timeout: Duration) -> bool {
			let ts = {
				let mut ts = core::mem::MaybeUninit::<sys::time::timespec>::uninit();
				let res = unsafe { sys::time::clock_gettime(sys::CLOCK_REALTIME, ts.as_mut_ptr()) };
				assert!(res == 0, "failed to get current time");
				unsafe { ts.assume_init() }
			};

			unsafe {
				sys::semaphore::sem_timedwait(
					self.semaphore.get(),
					&sys::time::timespec {
						tv_sec: ts.tv_sec + timeout.as_secs() as isize,
						tv_nsec: ts.tv_nsec + timeout.subsec_nanos() as c_long,
					},
				) == 0
			}
		}

		pub fn acquire_many(self: Pin<&Self>, count: usize) -> bool {
			for i in 0..count {
				// NOTE: We can either retry or release all acquired semaphores, when one of them fails to acquire. For now, we release all acquired semaphores.
				if !self.acquire() {
					self.release(i);
					return false;
				}
			}

			true
		}

		pub fn try_aquire(self: Pin<&Self>) -> bool {
			const SUCCESS: i32 = 0;

			let result = unsafe { sys::semaphore::sem_trywait(self.semaphore.get()) };
			matches!(result, SUCCESS)
		}

		pub fn try_aquire_many(self: Pin<&Self>, count: usize) -> bool {
			for i in 0..count {
				if !self.try_aquire() {
					self.release(i);
					return false;
				}
			}

			true
		}

		pub fn release(self: Pin<&Self>, count: usize) -> bool {
			let mut any_errors = 0u8;
			for _ in 0..count {
				any_errors |= unsafe { sys::semaphore::sem_post(self.semaphore.get()) != 0 } as u8;
			}

			any_errors == 0
		}
	}

	impl Drop for Semaphore {
		#[inline]
		fn drop(&mut self) {
			fn trampoline(this: Pin<&Semaphore>) {
				let result = unsafe { sys::semaphore::sem_destroy(this.semaphore.get()) };
				assert_eq!(result, 0, "failed to destroy semaphore");
			}

			trampoline(unsafe { Pin::new_unchecked(self) });
		}
	}
	// This semaphore may be used in subsequent calls to sem_wait(), sem_timedwait(), sem_trywait(), sem_post(), and sem_close().
	pub struct SharedSem<'a> {
		sem: NonNull<sys::semaphore::sem_t>,
		name: &'a CStr,
	}

	unsafe impl Send for SharedSem<'_> {}
	unsafe impl Sync for SharedSem<'_> {}

	impl<'a> SharedSem<'a> {
		pub fn create(name: &'a CStr, initial_count: usize) -> Result<Self, Error> {
			const O_CREATE: c_int = 0;

			#[cfg(target_os = "linux")]
			const O_CREATE: c_int = sys::semaphore::O_CREAT | sys::semaphore::O_EXCL;

			let Some(sem) = NonNull::new(unsafe { sys::semaphore::sem_open(name.as_ptr(), O_CREATE) }) else {
				return Err(Error::last_os_error());
			};

			unsafe { sys::semaphore::sem_init(sem.as_ptr(), SEMAPHORE_SHARED, initial_count as u32) };

			Ok(Self { sem, name })
		}

		pub fn open(name: &'a CStr) -> Result<Self, Error> {
			// When opening an already existing semaphore, we only need to pass the name the flags are ignored.
			// Safety: The name is a valid C string
			match NonNull::new(unsafe { sys::semaphore::sem_open(name.as_ptr(), 0) }) {
				Some(sem) => Ok(Self { sem, name }),
				None => Err(Error::last_os_error()),
			}
		}

		pub fn acquire(self: Pin<&Self>) -> bool { unsafe { sys::semaphore::sem_wait(self.sem.as_ptr()) == 0 } }

		pub fn acquire_for(self: Pin<&Self>, timeout: Duration) -> bool { todo!("implement acquire_for for SharedSem") }

		pub fn release(self: Pin<&Self>, count: usize) -> bool { todo!("implement release for SharedSem") }

		pub fn unlink(self) -> Result<(), Error> {
			let result = unsafe { sys::semaphore::sem_unlink(self.name.as_ptr()) };
			match result == 0 {
				true => Ok(()),
				false => Err(Error::last_os_error()),
			}
		}
	}

	impl Clone for SharedSem<'_> {
		fn clone(&self) -> Self { Self::open(self.name).unwrap() }
	}

	impl Drop for SharedSem<'_> {
		fn drop(&mut self) {
			let result = unsafe { sys::semaphore::sem_close(self.sem.as_ptr()) };
			assert_eq!(result, 0, "failed to close unix semaphore");
		}
	}

	pub struct Permit<'a> {
		semaphore: &'a Semaphore,
		count: usize,
	}

	impl Drop for Permit<'_> {
		fn drop(&mut self) { unsafe { Pin::new_unchecked(self.semaphore).as_ref().release(self.count) }; }
	}
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn ram_size() -> usize {
	let mut info = sys::sysinfo::default();
	unsafe { sys::sysinfo(&mut info) };

	(info.totalram * (info.mem_unit as u64)) as usize
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "freebsd")),))]
fn ram_size() -> usize {
	pub const _SC_PHYS_PAGES: c_int = 85;
	pub const _SC_PAGESIZE: c_int = 87;

	let pages = unsafe { sys::sysconf(_SC_PHYS_PAGES) } as usize;
	let page_size = unsafe { sys::sysconf(_SC_PAGESIZE) } as usize;

	(pages * page_size) as usize
}
