use saga_core::marker::PhantomData;

use super::*;

pub use super::sys::apple as sys;

#[repr(C)]
#[derive(Debug)]
pub struct DispatchObject<T> {
	object: NonNull<sys::dispatch::dispatch_object_s>,
	_phantom: PhantomData<*mut T>,
}

unsafe impl<T> Send for DispatchObject<T> {}
unsafe impl<T> Sync for DispatchObject<T> {}

impl<T> DispatchObject<T> {
	#[inline]
	pub const fn new(object: NonNull<T>) -> Self {
		Self {
			object: object.cast::<sys::dispatch::dispatch_object_s>(),
			_phantom: PhantomData,
		}
	}

	#[inline]
	pub const unsafe fn new_unchecked(object: *mut T) -> Self {
		Self {
			object: unsafe { NonNull::new_unchecked(object.cast::<sys::dispatch::dispatch_object_s>()) },
			_phantom: PhantomData,
		}
	}

	#[inline]
	pub const fn as_ptr(&self) -> *mut T { self.object.cast::<T>().as_ptr() }

	#[inline]
	pub const fn as_raw(&self) -> sys::dispatch::dispatch_object_t { self.object.as_ptr() }
}

impl<T> Clone for DispatchObject<T> {
	fn clone(&self) -> Self {
		unsafe { sys::dispatch::retain(self.object.as_ptr()) };

		Self {
			object: self.object,
			_phantom: PhantomData,
		}
	}
}

impl<T> Drop for DispatchObject<T> {
	#[inline]
	fn drop(&mut self) { unsafe { sys::dispatch::release(self.object.as_ptr()) }; }
}

pub mod sync {
	use saga_core::time::Duration;

	use saga_core::log::warn;

	use super::*;

	// region: Semaphore

	#[derive(Debug, Clone)]
	pub struct Semaphore {
		semaphore: DispatchObject<sys::dispatch::dispatch_semaphore_s>,
	}

	unsafe impl Send for Semaphore {}
	unsafe impl Sync for Semaphore {}

	impl Semaphore {
		pub unsafe fn new_in_place(this: NonNull<Self>, count: usize, _max: usize) -> Result<(), SemaphoreInitError> {
			let semaphore = unsafe { sys::dispatch::semaphore_create(count as isize) };
			if semaphore.is_null() {
				return Err(SemaphoreInitError);
			}

			unsafe {
				this.as_ptr().write(Semaphore {
					semaphore: DispatchObject::new_unchecked(semaphore),
				})
			};

			Ok(())
		}

		pub fn acquire(&self) -> bool {
			unsafe { sys::dispatch::semaphore_wait(self.semaphore.as_ptr(), sys::DISPATCH_TIME_FOREVER) == 0 }
		}

		pub fn acquire_for(&self, timeout: Duration) -> bool {
			// assert!(
			// 	timeout.as_nanos() <= i64::MAX as u128,
			// 	"timeout is too large, must be smaller than i64::MAX nanoseconds"
			// );

			if timeout.as_nanos() > i64::MAX as u128 {
				warn!("timeout is too large, truncated to i64::MAX nanoseconds");
			}

			let timeout = timeout.as_nanos().min(i64::MAX as u128) as i64;

			unsafe {
				sys::dispatch::semaphore_wait(
					self.semaphore.as_ptr(),
					sys::dispatch::time(sys::DISPATCH_TIME_NOW, timeout),
				) == 0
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
			let mut any_errors = 0u8;
			for _ in 0..count {
				any_errors |= unsafe { sys::dispatch::semaphore_signal(self.semaphore.as_ptr()) != 0 } as u8;
			}

			any_errors == 0
		}
	}

	// endregion: Semaphore

	// region: RwLock
	// endregion: RwLock

	// region: Mutex
	// endregion: Mutex

	// region: Futex
	// endregion: Futex
}
