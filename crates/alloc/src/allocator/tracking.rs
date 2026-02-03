use saga_core::{alloc::Layout, num::NonZero, ptr::NonNull};

use crate::{
	allocator::{AllocError, Arena},
	util::{AddOnlyCounter, ThreadSafeCounter},
};

#[cfg(any(feature = "std", test))]
use crate::allocator::MutexAllocator;

use super::Allocator;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Stats {
	pub current_allocs: usize,
	pub current_bytes_allocated: usize,

	pub total_allocs: usize,
	pub total_bytes_allocated: usize,

	pub total_deallocs: usize,
	pub total_bytes_deallocated: usize,

	pub total_reallocs: usize,
	pub total_bytes_reallocated: usize,
}

#[derive(Debug)]
pub struct TrackingAllocator<A> {
	stats: AtomicStats,
	alloc: A,
}

static_assertions::assert_impl_all!(TrackingAllocator<Arena>: Send);
static_assertions::assert_not_impl_all!(TrackingAllocator<Arena>: Sync);

#[cfg(any(feature = "std", test))]
static_assertions::assert_impl_all!(TrackingAllocator<MutexAllocator<Arena>>: Send, Sync);

// TODO: copy from https://github.com/Geal/tracing_allocator
impl<A> TrackingAllocator<A> {
	pub fn new(alloc: A) -> Self {
		Self {
			stats: AtomicStats::default(),
			alloc,
		}
	}

	#[inline]
	pub fn stats(&self) -> Stats {
		Stats {
			current_allocs: self.stats.current_allocs.get() as usize,
			current_bytes_allocated: self.stats.current_bytes_allocated.get() as usize,

			total_allocs: self.stats.total_allocs.get(),
			total_bytes_allocated: self.stats.total_bytes_allocated.get(),

			total_deallocs: self.stats.total_deallocs.get(),
			total_bytes_deallocated: self.stats.total_bytes_deallocated.get(),

			total_reallocs: self.stats.total_reallocs.get(),
			total_bytes_reallocated: self.stats.total_bytes_reallocated.get(),
		}
	}

	#[inline]
	fn add_alloc(&self, layout: Layout) {
		self.stats.current_allocs.increment();
		self.stats.current_bytes_allocated.add(layout.size() as isize);

		self.stats.total_allocs.increment();
		self.stats.total_bytes_allocated.add(layout.size());
	}

	#[inline]
	fn remove_alloc(&self, layout: Layout) {
		self.stats.current_allocs.decrement();
		self.stats.current_bytes_allocated.sub(layout.size() as isize);

		self.stats.total_deallocs.increment();
		self.stats.total_bytes_deallocated.add(layout.size());
	}

	#[inline]
	fn add_realloc(&self, old_layout: Layout, new_layout: Layout) {
		self.stats.total_reallocs.increment();
		self.stats
			.total_bytes_reallocated
			.add(match new_layout.size() >= old_layout.size() {
				true => new_layout.size() - old_layout.size(),
				false => old_layout.size() - new_layout.size(),
			});
	}

	#[inline]
	fn add_resize(&self, new_size: NonZero<usize>) {
		self.stats.total_resizes.increment();
		self.stats.total_bytes_resized.add(new_size.get());
	}
}

unsafe impl<A: Sync> Sync for TrackingAllocator<A> {}

unsafe impl<A: Allocator> Allocator for TrackingAllocator<A> {
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.add_alloc(layout);
		self.alloc.allocate(layout)
	}

	#[inline]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.add_alloc(layout);
		self.alloc.allocate_zeroed(layout)
	}

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		self.remove_alloc(layout);
		unsafe { self.alloc.deallocate(ptr, layout) }
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		self.add_realloc(old_layout, new_layout);
		unsafe { self.alloc.reallocate(ptr, old_layout, new_layout) }
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		self.add_realloc(old_layout, new_layout);
		unsafe { self.alloc.reallocate_zeroed(ptr, old_layout, new_layout) }
	}

	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		self.add_resize(new_size);
		unsafe { self.alloc.resize(ptr, layout, new_size) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		self.add_resize(new_size);
		unsafe { self.alloc.resize_zeroed(ptr, layout, new_size) }
	}
}

#[derive(Debug, Default)]
struct AtomicStats {
	current_allocs: ThreadSafeCounter,
	current_bytes_allocated: ThreadSafeCounter,

	total_allocs: AddOnlyCounter,
	total_bytes_allocated: AddOnlyCounter,

	total_deallocs: AddOnlyCounter,
	total_bytes_deallocated: AddOnlyCounter,

	total_reallocs: AddOnlyCounter,
	total_bytes_reallocated: AddOnlyCounter,

	total_resizes: AddOnlyCounter,
	total_bytes_resized: AddOnlyCounter,
}

#[cfg(test)]
mod test {
	#![allow(unused_imports)]

	use std::sync::{Condvar, Mutex};

	use alloc::sync::Arc;

	use crate::test_utils::println_unbuffered;
	use saga_sync::latch::Latch;

	use super::*;

	#[test]
	fn test_thread_safe_counter() {
		let thread_count = std::thread::available_parallelism().unwrap().get();
		if cfg!(miri) && thread_count < 2 {
			panic!("Test requires at least 2 threads use `MIRIFLAGS=-Zmiri-num-cpus=[n]`");
		}

		println_unbuffered!("Thread count: {}", thread_count);

		let second_count = {
			let mut count = thread_count as isize;
			for i in 0..thread_count {
				if i % 2 == 0 {
					count -= 1;
				} else {
					count += 2;
				}
			}
			count
		};

		let threads_latch = Latch::new(thread_count as u32);
		let condvar = Condvar::new();
		let barrier_mutex = Mutex::new(0);

		let barrier = std::sync::Barrier::new(thread_count + 1);

		let counter = ThreadSafeCounter::new(0);
		std::thread::scope(|s| {
			for i in 0..thread_count {
				s.spawn({
					let threads_latch = &threads_latch;
					let counter = &counter;
					let condvar = &condvar;
					let barrier_mutex = &barrier_mutex;
					let barrier = &barrier;

					move || {
						let _g = Test::new(counter);
						threads_latch.count_down();

						// barrier.wait();
						{
							let _g = condvar
								.wait_while(barrier_mutex.lock().unwrap(), |&mut count| count < 1)
								.unwrap();
						}

						match i % 2 {
							0 => counter.sub(1),
							_ => counter.add(2),
						}
						threads_latch.count_down();

						barrier.wait();
						// {
						// 	let _g = condvar
						// 		.wait_while(barrier_mutex.lock().unwrap(), |&mut count| count < 2)
						// 		.unwrap();
						// }
					}
				});
			}

			println_unbuffered!("[Main]: sleeping");
			threads_latch.wait();
			println_unbuffered!("[Main]: woke up");

			let count = counter.get();
			println_unbuffered!("Counter: {}", count);
			assert_eq!(count, thread_count as isize);

			*barrier_mutex.lock().unwrap() += 1;
			threads_latch.reset(thread_count as u32);
			condvar.notify_all();
			// assert!(barrier.wait().is_leader());

			println_unbuffered!("[Main]: sleeping");
			threads_latch.wait();
			println_unbuffered!("[Main]: woke up");

			let count = counter.get();
			assert_eq!(count, second_count);

			*barrier_mutex.lock().unwrap() += 1;
			condvar.notify_all();
			assert!(barrier.wait().is_leader());
		});

		assert_eq!(counter.get(), (thread_count / 2) as isize);
	}

	#[test]
	fn test_add_only_counter() {
		let counter = AddOnlyCounter::new(0);

		assert_eq!(counter.get(), 0);

		counter.increment();
		assert_eq!(counter.get(), 1);

		counter.add(5);
		assert_eq!(counter.get(), 6);
	}

	struct Test<'a>(&'a ThreadSafeCounter);

	impl<'a> Test<'a> {
		pub fn new(counter: &'a ThreadSafeCounter) -> Self {
			counter.increment();
			Self(counter)
		}
	}

	impl Drop for Test<'_> {
		fn drop(&mut self) { self.0.decrement(); }
	}
}
