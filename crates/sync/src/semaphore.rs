use saga_core::time::Duration;

pub struct TryAcquireError {
	_inner: (),
}

mod os {
	use super::*;

	use saga_core::{
		pin::Pin,
		ptr::{NonNull, addr_of_mut},
	};

	#[cfg(windows)]
	use pal::windows::sync::Semaphore as Impl;

	#[cfg(target_vendor = "apple")]
	use pal::apple::sync::Semaphore as Impl;

	#[cfg(all(not(windows), not(target_vendor = "apple"), unix))]
	use pal::unix::sync::Semaphore as Impl;

	use pal::SemaphoreInitError;
	#[cfg(not(any(windows, unix, target_vendor = "apple")))]
	use pal::unsupported::sync::Semaphore as Impl; // or compile_error!("unsupported target");

	pub struct Semaphore {
		imp: Impl,
	}

	impl Semaphore {
		// In place: https://github.com/rust-lang/rust/blob/8a63c84af5e7a201239e87d2175128907495b028/library/std/src/sys/sync/thread_parking/id.rs#L55
		pub unsafe fn new_in_place<'a>(
			semaphore: NonNull<Semaphore>,
			count: usize,
			max_count: usize,
		) -> Result<&'a Self, SemaphoreInitError> {
			Impl::new_in_place(
				NonNull::new_unchecked(addr_of_mut!((*semaphore.as_ptr()).imp)),
				count,
				max_count,
			)?;

			Ok(semaphore.as_ref())
		}

		pub fn acquire(self: Pin<&Self>) -> bool { self.imp().acquire() }

		pub fn acquire_for(self: Pin<&Self>, timeout: Duration) -> bool { self.imp().acquire_for(timeout) }

		pub fn acquire_many(self: Pin<&Self>, count: usize) -> bool { self.imp().acquire_many(count) }

		pub fn acquire_many_for(self: Pin<&Self>, count: usize, timeout: Duration) -> bool {
			unimplemented!("acquire_many_for is not implemented with os semaphores");
			false
		}

		pub fn try_acquire(self: Pin<&Self>) -> Result<(), TryAcquireError> { self.try_acquire_many(1) }

		pub fn try_acquire_many(self: Pin<&Self>, count: usize) -> Result<(), TryAcquireError> { todo!() }

		pub fn release(self: Pin<&Self>, permits: usize) -> bool { self.imp().release(permits) }

		fn imp(self: Pin<&Self>) -> Pin<&Impl> { unsafe { self.map_unchecked(|s| &s.imp) } }
	}

	#[cfg(test)]
	mod tests {
		use super::*;

		use saga_core::mem::MaybeUninit;

		use test_log::test;

		#[test]
		fn test_semaphore() {
			let mut semaphore = MaybeUninit::<Semaphore>::uninit();
			println!("{:p}", &semaphore);
			let semaphore = unsafe {
				Pin::new_unchecked(
					Semaphore::new_in_place(NonNull::new_unchecked(semaphore.as_mut_ptr()), 1, 1).unwrap(),
				)
			};
			println!("{:p}", unsafe { Pin::into_inner_unchecked(semaphore) });

			// assert!(semaphore.acquire());

			std::thread::scope(|s| {
				let semaphore = semaphore.as_ref();

				let _handle = s.spawn(move || {
					semaphore.acquire();
					log::debug!(target: "Thread 2", "Semaphore acquired");
					std::thread::sleep(std::time::Duration::from_secs(1));
					log::debug!(target: "Thread 2", "Releasing semaphore");
					semaphore.release(1);
				});

				std::thread::sleep(std::time::Duration::from_millis(300));
				log::debug!(target: "Main Thread", "Acquiring semaphore");
				semaphore.acquire();
				log::debug!(target: "Main Thread", "Semaphore acquired");
				semaphore.release(1);
			});
		}
	}
}

mod futex {
	use super::*;

	use saga_core::time::Duration;

	use crate::{
		FutexEx,
		atomic::{AtomicUsize, Ordering},
	};

	pub struct Semaphore<const MAX_PERMITS: usize = SEMAPHORE_MAX> {
		permits: AtomicUsize,
	}

	impl<const MAX_PERMITS: usize> Semaphore<MAX_PERMITS> {
		const MAX: usize = MAX_PERMITS;

		pub const fn new(count: usize) -> Self {
			Semaphore {
				permits: AtomicUsize::new(count),
			}
		}

		pub fn acquire(&self) -> Permit<'_, MAX_PERMITS> { unsafe { self.acquire_impl(1, None).unwrap_unchecked() } }

		pub fn acquire_for(&self, timeout: Duration) -> Option<Permit<'_, MAX_PERMITS>> {
			self.acquire_impl(1, Some(timeout))
		}

		pub fn acquire_many(&self, count: usize) -> Permit<'_, MAX_PERMITS> {
			unsafe { self.acquire_impl(count, None).unwrap_unchecked() }
		}

		pub fn acquire_many_for(&self, count: usize, timeout: Duration) -> Option<Permit<'_, MAX_PERMITS>> {
			self.acquire_impl(count, Some(timeout))
		}

		pub fn try_acquire(&self) -> Result<Permit<'_, MAX_PERMITS>, TryAcquireError> { self.try_acquire_many(1) }

		pub fn try_acquire_many(&self, count: usize) -> Result<Permit<'_, MAX_PERMITS>, TryAcquireError> {
			self.try_acquire_impl(self.permits.load(Ordering::Relaxed), count)
		}

		fn spin(&self) -> usize {
			let mut spin = 100;
			loop {
				// We only use `load` (and not `swap` or `compare_exchange`)
				// while spinning, to be easier on the caches.
				let permits = self.permits.load(Ordering::Relaxed);
				// We stop spinning when there are permits available or when we run out of spins.
				if permits > 0 || spin == 0 {
					return permits;
				}

				core::hint::spin_loop();
				spin -= 1;
			}
		}

		fn acquire_impl(&self, count: usize, timeout: Option<Duration>) -> Option<Permit<'_, MAX_PERMITS>> {
			let mut permits = self.permits.load(Ordering::Acquire);

			loop {
				match self
					.permits
					.compare_exchange_weak(permits, permits - 1, Ordering::Acquire, Ordering::Relaxed)
				{
					Ok(_) => {
						return Some(Permit {
							permits: count,
							semaphore: self,
						});
					},
					Err(x) => {
						permits = x;

						if permits == 0 {
							permits = self.spin();
							match timeout {
								Some(timeout) => {
									if permits == 0 && !self.permits.wait_for(permits, timeout) {
										return None;
									}
								},
								None => {
									if permits == 0 {
										self.permits.wait(permits);
									}
								},
							}
						}
					},
				}
			}
		}

		fn try_acquire_impl(&self, old: usize, count: usize) -> Result<Permit<'_, MAX_PERMITS>, TryAcquireError> {
			loop {
				if old == 0 {
					return Err(TryAcquireError { _inner: () });
				}

				if self
					.permits
					.compare_exchange_weak(old, old - count, Ordering::Acquire, Ordering::Relaxed)
					.is_ok()
				{
					return Ok(Permit {
						permits: count,
						semaphore: self,
					});
				}
			}
		}

		fn release(&self, permits: usize) { self.release_impl(permits); }

		fn release_impl(&self, update: usize) {
			let old = self.permits.fetch_add(update, Ordering::Release);

			assert!(update <= MAX_PERMITS - old, "update is greater than the expected value");

			if old == 0 {
				self.permits.notify_all();
			}
		}
	}

	pub struct Permit<'a, const MAX_PERMITS: usize> {
		permits: usize,
		semaphore: &'a Semaphore<MAX_PERMITS>,
	}

	impl<'a, const MAX_PERMITS: usize> Drop for Permit<'a, MAX_PERMITS> {
		fn drop(&mut self) { self.semaphore.release(self.permits); }
	}
}

#[cfg(use_futex)]
use futex::Semaphore as Impl;

#[cfg(not(use_futex))]
use os::Semaphore as Impl;

const SEMAPHORE_MAX: usize = isize::MAX as usize;

pub struct Semaphore<const MAX_PERMITS: usize = SEMAPHORE_MAX> {
	imp: Impl,
}
