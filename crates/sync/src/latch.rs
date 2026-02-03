use saga_core::{mem::ManuallyDrop, ptr, time::Duration};

use alloc::sync::Arc;

use crate::atomic::{AtomicBool, AtomicU32, Ordering};

use super::{futex_wait, futex_wake_all};

pub fn latch(count: u32) -> (LatchWaiter, CountDownLatch) {
	let inner = Arc::new(Inner {
		latch: Latch::new(count),
	});

	(
		LatchWaiter {
			// inner: Arc::as_ptr(&inner),
			inner: inner.clone(),
		},
		CountDownLatch { inner },
	)
}

#[derive(Debug, Clone)]
pub struct CountDownLatch {
	inner: alloc::sync::Arc<Inner>,
}

impl CountDownLatch {
	#[inline(always)]
	pub fn arrive_and_wait(self, update: u32) {
		self.inner.latch.arrive(update);
		self.inner.latch.wait();
	}

	#[inline(always)]
	pub fn arrive(self, update: u32) { self.inner.latch.arrive(update); }

	#[inline(always)]
	pub fn wait(self) {
		let this = ManuallyDrop::new(self);
		this.inner.latch.wait();
		// self.inner.latch.wait();
	}
}

impl Drop for CountDownLatch {
	#[inline(always)]
	fn drop(&mut self) { self.inner.count_down() }
}

#[derive(Debug, Clone)]
pub struct LatchWaiter {
	inner: alloc::sync::Arc<Inner>,
}

impl LatchWaiter {
	#[inline(always)]
	pub fn arrive_and_wait(self) {
		self.inner.latch.count_down();
		self.inner.latch.wait();
	}

	#[inline(always)]
	pub fn wait(self) { self.inner.wait() }
}

#[derive(Debug)]
struct Inner {
	latch: Latch,
}

impl Inner {
	fn count_down(&self) { self.latch.count_down() }

	fn wait(&self) { self.latch.wait() }
}

#[derive(Debug)]
pub struct Latch {
	count: AtomicU32,
	#[cfg(debug_assertions)]
	overflow: AtomicBool,
}

impl Latch {
	#[inline(always)]
	pub fn new(count: u32) -> Self {
		Self {
			count: AtomicU32::new(count),
			#[cfg(debug_assertions)]
			overflow: AtomicBool::new(false),
		}
	}

	#[inline(always)]
	pub unsafe fn count_down_unchecked(&self) { unsafe { self.arrive_unchecked(1) } }

	#[inline]
	pub unsafe fn arrive_unchecked(&self, count: u32) {
		#[cfg(debug_assertions)]
		debug_assert!(!self.overflow.load(Ordering::Acquire), "Overflowed latch count");

		let count = self.count.fetch_sub(count, Ordering::Release) - count;
		if count == 0 {
			#[cfg(debug_assertions)]
			self.overflow.store(true, Ordering::Release);
			self.done();
		}
	}

	#[inline(always)]
	pub fn count_down(&self) { self.arrive(1); }

	pub fn arrive(&self, count: u32) {
		let mut counter = self.count.load(Ordering::Relaxed);

		while counter != 0 {
			let nc = if counter < count { 0 } else { counter - count };
			match self
				.count
				.compare_exchange_weak(counter, nc, Ordering::Release, Ordering::Relaxed)
			{
				Ok(_) => {
					if nc == 0 {
						self.done();
					}
					break;
				},
				Err(x) => counter = x,
			}
		}
	}

	pub fn wait(&self) {
		let mut count = self.spin();
		loop {
			if count == 0 || self.count.load(Ordering::Acquire) == 0 {
				return;
			}

			futex_wait(&self.count, count, None);

			count = self.spin();
		}
	}

	// #[inline]
	// pub fn try_wait(&self) -> Result<(), u32> {
	// 	match self.count.load(Acquire) {
	// 		0 => Ok(()),
	// 		s => Err(s),
	// 	}
	// }

	#[inline(always)]
	pub fn try_wait(&self) -> bool { self.count.load(Ordering::Acquire) == 0 }

	#[inline(always)]
	pub fn reset(&self, count: u32) { self.count.store(count, Ordering::Release); }

	fn spin(&self) -> u32 {
		let mut spin = 100;
		loop {
			// We only use `load` (and not `swap` or `compare_exchange`)
			// while spinning, to be easier on the caches.
			let counter = self.count.load(Ordering::Relaxed);
			// We stop spinning when the counter reaches 0 or when we run out of spins.
			if counter == 0 || spin == 0 {
				return counter;
			}

			core::hint::spin_loop();
			spin -= 1;
		}
	}

	#[cold]
	fn done(&self) { futex_wake_all(&self.count); }
}
